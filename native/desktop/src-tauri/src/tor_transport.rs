//! Tor transport for isolated native desktop tabs.
//! This is a Tor-routed WebView, *not* Tor Browser's fingerprinting protection.
//! Arti does remote DNS; we never resolve destination hostnames via the OS.
use std::{collections::HashMap, path::PathBuf, sync::{Arc, Mutex, OnceLock}, time::Duration};
use rand::{rngs::OsRng, RngCore};
use tauri::Manager;
use arti_client::{BootstrapBehavior, DormantMode, TorClient, TorClientConfig, config::TorClientConfigBuilder};
use tor_rtcompat::PreferredRuntime;
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, task::JoinHandle};

type Client = TorClient<PreferredRuntime>;
struct TabProxy {
    port: u16,
    generation:String,
    task: JoinHandle<()>,
    shutdown: tokio::sync::watch::Sender<bool>,
}
static CLIENT: tokio::sync::OnceCell<Arc<Client>> = tokio::sync::OnceCell::const_new();
// Serializes reconnection so competing Tor navigation commands cannot replace
// a just-created SOCKS port and strand the already-configured WebView2.
static PREPARING: std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
struct Preparing;
impl Preparing {
    fn begin()->Self{PREPARING.fetch_add(1,std::sync::atomic::Ordering::Relaxed);Self}
}
impl Drop for Preparing {
    fn drop(&mut self){
        if PREPARING.fetch_sub(1,std::sync::atomic::Ordering::AcqRel)==1{sleep_if_idle();}
    }
}
static CLIENT_POWER_GATE: Mutex<()> = Mutex::new(());
static PREPARE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static PROXIES: OnceLock<Mutex<HashMap<u32,TabProxy>>> = OnceLock::new();
static SESSION_TAG: OnceLock<String> = OnceLock::new();
static PROFILE_GATE:Mutex<()>=Mutex::new(());
// Each Tor tab is locked to one canonical top-level hostname. This map
// outlives a failed SOCKS listener so reconnect cannot relax the boundary.
// No site hostnames are persisted or included in status/log output.
static SITES: OnceLock<Mutex<HashMap<u32,String>>> = OnceLock::new();
fn sites()->&'static Mutex<HashMap<u32,String>>{
    SITES.get_or_init(||Mutex::new(HashMap::new()))
}
struct PendingSite{target:tauri::Url,token:String,at:std::time::Instant}
static BLOCKED_SITES:OnceLock<Mutex<HashMap<u32,PendingSite>>>=OnceLock::new();
fn blocked_sites()->&'static Mutex<HashMap<u32,PendingSite>>{
    BLOCKED_SITES.get_or_init(||Mutex::new(HashMap::new()))
}
const PENDING_SITE_LEASE:Duration=Duration::from_secs(60);
// The renderer supplies no privileged command. Native navigation has already
// denied the destination. Keep at most one exact candidate per tab for a
// short lease; repeated redirects cannot replace the user's visible choice.
pub fn note_blocked_site(id:u32,target:&tauri::Url)->Option<(String,String)>{
    let host=site_key(target)?;
    if target.as_str().len()>16_384||!needs_fresh_site(id,target).ok()?{return None;}
    let mut state=blocked_sites().lock().ok()?;
    let now=std::time::Instant::now();
    state.retain(|_,pending|now.saturating_duration_since(pending.at)<PENDING_SITE_LEASE);
    if state.contains_key(&id){return None;}
    let mut bytes=[0u8;16];OsRng.fill_bytes(&mut bytes);
    let token=bytes.iter().map(|byte|format!("{byte:02x}")).collect::<String>();
    state.insert(id,PendingSite{target:target.clone(),token:token.clone(),at:now});
    Some((token,host))
}
pub fn take_blocked_site(id:u32,token:&str)->Result<tauri::Url,String>{
    if token.len()!=32||!token.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Invalid Tor navigation choice".into());}
    let pending={
        let mut state=blocked_sites().lock().map_err(|_|"Tor choice unavailable")?;
        let candidate=state.get(&id).ok_or("Tor navigation choice expired")?;
        if candidate.token!=token||candidate.at.elapsed()>=PENDING_SITE_LEASE{return Err("Tor navigation choice expired".into());}
        state.remove(&id).ok_or("Tor navigation choice expired")?
    };
    if !needs_fresh_site(id,&pending.target)?{return Err("Tor navigation choice is no longer valid".into());}
    Ok(pending.target)
}
fn site_key(url:&tauri::Url)->Option<String>{
    if !safe_top_level(url){return None;}
    url.host_str().map(str::to_ascii_lowercase)
}
// Only trusted native address-bar navigation can bind a previously blank tab.
// A page navigation or redirect may match this boundary, but never assign it.
pub fn bind_site(id:u32,url:&tauri::Url)->Result<(),String>{
    let key=site_key(url).ok_or("Tor blocks invalid and local destinations")?;
    let mut state=sites().lock().map_err(|_|"Tor site boundary unavailable")?;
    match state.get(&id){
        Some(current) if current==&key=>Ok(()),
        Some(_)=>Err("Use a fresh Tor tab for a different site".into()),
        None=>{state.insert(id,key);Ok(())}
    }
}
pub fn allows_site_navigation(id:u32,url:&tauri::Url)->bool{
    let Some(key)=site_key(url)else{return false;};
    sites().lock().map(|state|state.get(&id)==Some(&key)).unwrap_or(false)
}
pub fn needs_fresh_site(id:u32,url:&tauri::Url)->Result<bool,String>{
    let key=site_key(url).ok_or("Tor blocks invalid and local destinations")?;
    sites().lock().map(|state|state.get(&id).is_some_and(|s|s!=&key))
        .map_err(|_|"Tor site boundary unavailable".into())
}

fn session_tag()->&'static str{
    SESSION_TAG.get_or_init(||{
        let mut random=[0u8;16];
        OsRng.fill_bytes(&mut random);
        random.iter().map(|x|format!("{x:02x}")).collect()
    })
}

/// Separate browser-profile storage for every Tor tab AND application instance.
/// Ownership is recorded before giving any path to the native renderer.
fn profile_root(app:&tauri::AppHandle)->Result<PathBuf,String>{
    Ok(app.path().app_local_data_dir().map_err(|e|e.to_string())?.join("tor-ephemeral-profiles"))
}
fn profile_path(app:&tauri::AppHandle,id:u32)->Result<PathBuf,String>{
    let root=profile_root(app)?;
    Ok(super::tor_profile_cleanup::profile_path(&root,std::process::id(),session_tag(),id))
}
pub fn profile_dir(app:&tauri::AppHandle,id:u32)->Result<PathBuf,String>{
    let root=profile_root(app)?;
    let _gate=PROFILE_GATE.lock().map_err(|_|"Tor profile ownership unavailable")?;
    let tab=super::tor_profile_cleanup::ensure_profile(&root,std::process::id(),session_tag(),id)
        .map_err(|_|"Could not establish isolated Tor profile ownership")?;
    #[cfg(windows)]
    {
        let generation=proxies().lock().map_err(|_|"Tor proxy state unavailable")?
            .get(&id).filter(|p|!p.task.is_finished()).map(|p|p.generation.clone())
            .ok_or("Tor renderer profile requires a ready proxy")?;
        return super::tor_profile_cleanup::ensure_generation(&tab,&generation)
            .map_err(|_|"Could not establish isolated Tor proxy-generation profile".into());
    }
    #[cfg(not(windows))]
    {Ok(tab)}
}
pub fn cleanup_dead_profiles(app:&tauri::AppHandle){
    let Ok(root)=profile_root(app)else{return;};
    // PID reuse or an unqueryable process means retain. On Linux use
    // try_exists to distinguish inaccessible owner process state from death.
    let owner_alive=|pid:u32|{
        #[cfg(windows)]
        {super::session_lifecycle::is_running(pid)}
        #[cfg(target_os="linux")]
        {std::path::Path::new(&format!("/proc/{pid}")).try_exists().unwrap_or(true)}
    };
    let pid=std::process::id();
    // Potentially large, locked renderer caches must not block the browser's
    // first paint. Session paths are process-isolated, so this worker never
    // touches the new instance's profile.
    std::thread::spawn(move||{let _=super::tor_profile_cleanup::cleanup_dead(&root,pid,owner_alive);});
}
fn cleanup_profile(app:&tauri::AppHandle,id:u32){
    let Ok(root)=profile_root(app)else{return;};
    let pid=std::process::id();
    let tag=session_tag().to_owned();
    if !std::fs::symlink_metadata(super::tor_profile_cleanup::profile_path(&root,pid,&tag,id))
        .ok().is_some_and(|m|m.file_type().is_dir()){return;}
    // WebView2 may still be releasing profile files. The owner marker remains
    // even when deletion fails; no ordinary browser data is ever removed.
    std::thread::spawn(move||{
        for _ in 0..8{
            if super::tor_profile_cleanup::cleanup_tab(&root,pid,&tag,id).is_ok(){break;}
            std::thread::sleep(Duration::from_millis(350));
        }
    });
}

fn proxies() -> &'static Mutex<HashMap<u32,TabProxy>> {
    PROXIES.get_or_init(|| Mutex::new(HashMap::new()))
}

// Retain the same partially bootstrapped client across retries, but do
// not let background network/CPU work continue when no Tor tab is open.
fn sleep_if_idle(){
    let Some(client)=CLIENT.get() else{return};
    let Ok(_power)=CLIENT_POWER_GATE.lock() else{return};
    if PREPARING.load(std::sync::atomic::Ordering::Acquire)!=0{return;}
    if proxies().lock().map(|p|p.values().all(|v|v.task.is_finished())).unwrap_or(false){
        client.set_dormant(DormantMode::Soft);
    }
}

pub fn network_ready()->bool{
    CLIENT.get().is_some_and(|client|client.bootstrap_status().ready_for_traffic())
}

pub fn proxy_generation(id:u32)->Result<String,String>{
    proxies().lock().map_err(|_|"Tor proxy state unavailable")?
        .get(&id).filter(|p|!p.task.is_finished())
        .map(|p|p.generation.clone()).ok_or("Tor proxy generation unavailable".into())
}
pub fn proxy_url(id:u32)->Result<tauri::Url,String>{
    let state=proxies().lock().map_err(|e|e.to_string())?;
    let proxy=state.get(&id).filter(|proxy|!proxy.task.is_finished())
        .ok_or("Tor proxy not ready: navigation blocked")?;
    tauri::Url::parse(&format!("socks5://127.0.0.1:{}",proxy.port))
        .map_err(|e|e.to_string())
}

// For opt-in live security CI only: deliberately kill a SOCKS listener so
// the subsequent recovery can be tested against an actual Tor client.
pub async fn interrupt_listener_for_smoke(id:u32)->Result<(),String>{
    if std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()!=Some("github-hosted") || (!std::env::args().any(|arg|arg=="--minternet-tor-transport-smoke") && !super::tor_loss_probe::enabled()){
        return Err("Tor listener fault injection is restricted to CI smoke".into());
    }
    let proxy=proxies().lock().map_err(|e|e.to_string())?
        .remove(&id).ok_or("No Tor listener to interrupt")?;
    let _=proxy.shutdown.send(true);
    proxy.task.abort();
    // abort() schedules cancellation but does not synchronously drop a task's
    // listener. Join it before claiming the injected loss actually occurred.
    match tokio::time::timeout(Duration::from_secs(10),proxy.task).await{
        Ok(Ok(()))=>Ok(()),
        Ok(Err(error)) if error.is_cancelled()=>Ok(()),
        Ok(Err(_))=>Err("Interrupted Tor listener task failed".into()),
        Err(_)=>Err("Interrupted Tor listener task did not terminate".into()),
    }
}

// A failed renderer creation must not leave a replacement listener falsely
// marking a stale controller ready. Keep the site's identity and ownership.
pub fn stop_proxy_preserve_identity(id:u32){
    if let Ok(mut state)=proxies().lock(){
        if let Some(proxy)=state.remove(&id){
            let _=proxy.shutdown.send(true);
            proxy.task.abort();
        }
    }
    sleep_if_idle();
}

pub fn release(app:&tauri::AppHandle,id:u32){
    // Remove the binding only when this tab is actually closed/released.
    // Replacing a failed listener in prepare() never erases the binding.
    if let Ok(mut state)=sites().lock(){state.remove(&id);}
    if let Ok(mut state)=blocked_sites().lock(){state.remove(&id);}
    let mut removed=false;
    if let Ok(mut state)=proxies().lock(){
        if let Some(proxy)=state.remove(&id){
            let _=proxy.shutdown.send(true);
            proxy.task.abort();
            removed=true;
        }
    }
    if removed{cleanup_profile(app,id);}
    else if SESSION_TAG.get().is_some()&&profile_path(app,id).is_ok_and(|path|path.exists()){cleanup_profile(app,id);}
    sleep_if_idle();
}

pub fn status()->serde_json::Value{
    let count=proxies().lock().map(|p|p.values().filter(|v|!v.task.is_finished()).count()).unwrap_or(0);
    // Read live Arti status. A client that bootstrapped earlier may no longer
    // have usable directory/guard state after a network outage.
    let (ready,progress,blockage)=CLIENT.get().map(|client|{
        let status=client.bootstrap_status();
        (status.ready_for_traffic(),(status.as_frac()*100.0).round() as u32,
            status.blocked().map(|b|b.kind().to_string()))
    }).unwrap_or((false,0,None));
    serde_json::json!({"embedded":true,"bootstrapped":ready,
        "bootstrapProgressPercent":progress.min(100),
        "bootstrapBlockage":blockage,
        "activeTabs":count,
        "connectionState":if PREPARING.load(std::sync::atomic::Ordering::Relaxed)>0 {"connecting"} else if ready && count>0 {"connected"} else if ready {"ready"} else if CLIENT.get().is_some() {"disconnected"} else {"not-started"},
        "browserHardening":"partial",
        "warning":"Arti readiness is not proof of browser anonymity, DNS leak resistance or Tor Browser fingerprint protection."})
}

/// Only called from a trusted Tauri chrome command. Never open a browser
/// controller before the Tor network has completed bootstrapping.
pub async fn prepare(id:u32)->Result<(),String>{
    #[cfg(not(any(windows,target_os="linux")))]
    return Err("Native Tor tabs are not enabled on this platform".into());
    #[cfg(any(windows,target_os="linux"))]
    {
        let _status=Preparing::begin();
        let _prepare_guard=PREPARE_GATE.lock().await;
        let client=CLIENT.get_or_try_init(||async{
            // Never use a person's regular Arti state for a command-line
            // diagnostic. A unique temp directory is used only for smoke.
            let config=if std::env::args().any(|arg|arg=="--minternet-tor-transport-smoke"){
                let root=std::env::temp_dir().join(format!("minternet-tor-smoke-{}",session_tag()));
                TorClientConfigBuilder::from_directories(root.join("state"),root.join("cache"))
                    .build().map_err(|e|format!("Could not configure isolated Tor smoke: {e}"))?
            }else{TorClientConfig::default()};
            TorClient::builder().config(config)
                .bootstrap_behavior(BootstrapBehavior::Manual)
                .create_unbootstrapped_async().await
                .map_err(|e|format!("Tor client setup failed: {e}"))
        }).await?;
        // Publishing the client before the awaited bootstrap exposes actual
        // progress. Keep it for retries instead of discarding partial state.
        // Manual mode guarantees no listener or page traffic before readiness.
        {
            let _power=CLIENT_POWER_GATE.lock().map_err(|e|e.to_string())?;
            client.set_dormant(DormantMode::Normal);
        }
        if !client.bootstrap_status().ready_for_traffic(){
            let outcome=tokio::time::timeout(Duration::from_secs(150),client.bootstrap()).await;
            let status=client.bootstrap_status();
            let percent=((status.as_frac()*100.0).round() as u32).min(100);
            let blockage=status.blocked().map(|b|b.kind().to_string())
                .unwrap_or_else(||"No specific network blockage reported".into());
            match outcome{
                Err(_)=>return Err(format!("Tor bootstrap timed out (no direct browsing fallback); {percent}%: {blockage}")),
                Ok(Err(_))=>return Err(format!("Tor bootstrap failed; browsing remains blocked; {percent}%: {blockage}")),
                Ok(Ok(()))=>{}
            }
            // A successful bootstrap can precede publication of its readiness
            // status. Re-read the actual status, never use the stale snapshot
            // above or infer readiness from the bootstrap return value alone.
            if tokio::time::timeout(Duration::from_secs(5),async{
                while !client.bootstrap_status().ready_for_traffic(){
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }).await.is_err() || !client.bootstrap_status().ready_for_traffic(){
                return Err("Tor network is still not ready; browsing remains blocked".into());
            }
        }
        {
            let state=proxies().lock().map_err(|e|e.to_string())?;
            if state.get(&id).is_some_and(|p|!p.task.is_finished()){return Ok(());}
        }
        let isolated=client.isolated_client();
        // The OS chooses an unused ephemeral port. A unique SOCKS listener
        // plus Arti isolated_client prevents cross-tab circuit reuse.
        let listener=TcpListener::bind(("127.0.0.1",0)).await
            .map_err(|e|format!("Could not bind Tor loopback proxy: {e}"))?;
        let port=listener.local_addr().map_err(|e|e.to_string())?.port();
        // Closing a Tor tab shuts down both its listener and every accepted
        // connection. Never leave an orphan Tor stream running after closure.
        let (shutdown,mut listening)=tokio::sync::watch::channel(false);
        let task=tokio::spawn(async move{
            loop{
                tokio::select!{
                    changed=listening.changed()=>{
                        if changed.is_err() || *listening.borrow(){break;}
                    }
                    incoming=listener.accept()=>{
                        let Ok((socket,peer))=incoming else{
                            // A temporary accept error must not silently kill
                            // the proxy listener and orphan the Tor tab.
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        };
                        if !peer.ip().is_loopback(){continue;}
                        let client=isolated.clone();
                        let mut session_shutdown=listening.clone();
                        tokio::spawn(async move{
                            tokio::select!{
                                _=async{
                                    loop{
                                        if *session_shutdown.borrow(){break;}
                                        if session_shutdown.changed().await.is_err(){break;}
                                    }
                                }=>{},
                                _=serve(socket,client)=>{}
                            }
                        });
                    }
                }
            }
        });
        let mut state=proxies().lock().map_err(|e|e.to_string())?;
        if let Some(old)=state.insert(id,TabProxy{port,generation:format!("{:032x}",rand::random::<u128>()),task,shutdown}){
            let _=old.shutdown.send(true);
            old.task.abort();
        }
        Ok(())
    }
}

// SOCKS5: only CONNECT, only domain-name destinations, only no-auth.
// Crucially: reject IP-literal requests rather than performing a local
// getaddrinfo or silently bypassing the Tor network.
async fn deny_request(socket:&mut TcpStream,status:u8)->std::io::Result<()>{
    socket.write_all(&reply(status)).await?;
    socket.shutdown().await
}

// Consume a complete bounded SOCKS request before denying a known address
// type. Closing with unread address/port bytes resets the connection on
// Windows (WSAECONNRESET), which can discard the explicit denial frame.
async fn socks_handshake(socket:&mut TcpStream)->std::io::Result<Option<(String,u16)>>{
    let mut hello=[0u8;2];
    socket.read_exact(&mut hello).await?;
    if hello[0]!=5 || hello[1]==0 || hello[1]>16{return Ok(None);}
    let mut methods=vec![0u8;hello[1] as usize];
    socket.read_exact(&mut methods).await?;
    if !methods.contains(&0){socket.write_all(&[5,255]).await?;socket.shutdown().await?;return Ok(None);}
    socket.write_all(&[5,0]).await?;
    let mut header=[0u8;4];
    socket.read_exact(&mut header).await?;
    let host=match header[3]{
        1=>{let mut ip=[0u8;4];socket.read_exact(&mut ip).await?;Vec::new()},
        4=>{let mut ip=[0u8;16];socket.read_exact(&mut ip).await?;Vec::new()},
        3=>{
            let mut length=[0u8;1];
            socket.read_exact(&mut length).await?;
            let mut host=vec![0u8;length[0] as usize];
            socket.read_exact(&mut host).await?;
            host
        },
        _=>{deny_request(socket,8).await?;return Ok(None);}
    };
    let mut port=[0u8;2];
    socket.read_exact(&mut port).await?;
    if header[0]!=5 || header[1]!=1 || header[2]!=0 || header[3]!=3{
        deny_request(socket,if header[3]!=3{8}else{7}).await?;
        return Ok(None);
    }
    let domain=match String::from_utf8(host){
        Ok(value) if valid_destination(&value)=>value,
        _=>{deny_request(socket,8).await?;return Ok(None);}
    };
    let port=u16::from_be_bytes(port);
    if port==0{deny_request(socket,8).await?;return Ok(None);}
    Ok(Some((domain,port)))
}
async fn serve(mut socket:TcpStream,client:Arc<Client>)->std::io::Result<()>{
    // Limit incomplete handshakes; never keep an idle loopback connection
    // open indefinitely, and never resolve a destination during negotiation.
    let Some((domain,port))=tokio::time::timeout(Duration::from_secs(8),socks_handshake(&mut socket))
        .await.map_err(|_|std::io::Error::new(std::io::ErrorKind::TimedOut,"SOCKS handshake timed out"))?? else{return Ok(());};
    // Emit only protocol stages in the explicit CI smoke; never hostnames,
    // user addresses or exit IPs. Normal browsing does not log destinations.
    if std::env::args().any(|a|a=="--minternet-tor-transport-smoke"){
        eprintln!("TOR_DIAG: SOCKS remote-domain CONNECT received");
    }
    // No DNS APIs or fallback TCP sockets are used for the destination.
    match tokio::time::timeout(Duration::from_secs(135),client.connect((domain.as_str(),port))).await{
        Ok(Ok(mut upstream))=>{
            if std::env::args().any(|a|a=="--minternet-tor-transport-smoke"){
                eprintln!("TOR_DIAG: Arti upstream connected");
            }
            socket.write_all(&reply(0)).await?;
            let _=tokio::io::copy_bidirectional(&mut socket,&mut upstream).await;
        }
        Ok(Err(_))=>{
            if std::env::args().any(|a|a=="--minternet-tor-transport-smoke"){
                eprintln!("TOR_DIAG: Arti upstream refused/failed");
            }
            socket.write_all(&reply(5)).await?;
        }
        Err(_)=>{
            if std::env::args().any(|a|a=="--minternet-tor-transport-smoke"){
                eprintln!("TOR_DIAG: Arti circuit creation timed out");
            }
            socket.write_all(&reply(5)).await?;
        }
    }
    Ok(())
}
fn reply(status:u8)->[u8;10]{[5,status,0,1,0,0,0,0,0,0]}
/// Blocks direct/private-network navigation at the host boundary before a
/// renderer is permitted to attempt a WebView2 request.
pub fn safe_top_level(url:&tauri::Url)->bool{
    if !matches!(url.scheme(),"http"|"https")||url.host_str().is_none()||
       !url.username().is_empty()||url.password().is_some(){return false;}
    valid_destination(url.host_str().unwrap_or_default())
}

// Use one validator at both the renderer boundary and SOCKS entry point.
// Reject local/private names before Arti can disclose them to an exit, not
// merely before a top-level navigation. Reject single-label, numeric and
// malformed names including alternate IPv4 encodings (URL normalization).
fn valid_destination(s:&str)->bool{
    if s.is_empty()||s.len()>253||!s.is_ascii()||s.ends_with('.')||
        s.parse::<std::net::IpAddr>().is_ok(){return false;}
    let lower=s.to_ascii_lowercase();
    if !lower.contains('.')||[".localhost",".local",".lan",".internal",".home.arpa",
        ".localdomain",".intranet",".corp",".home",".test",".invalid"].iter().any(|end|lower.ends_with(end)){
        return false;
    }
    if lower.split('.').any(|label|label.is_empty()||label.len()>63||
        label.starts_with('-')||label.ends_with('-')||
        !label.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')){return false;}
    // A hostname ending in a numeric label can be parsed as non-canonical
    // IPv4 (e.g. decimal, hex, octal, or abbreviated address components).
    let tail=lower.rsplit('.').next().unwrap_or_default();
    if tail.bytes().all(|b|b.is_ascii_digit())||
        (tail.starts_with("0x")&&tail[2..].bytes().all(|b|b.is_ascii_hexdigit())){return false;}
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn site_binding_is_exact_and_cannot_be_replaced_by_navigation(){
        let id=4_294_966_998;
        let left=tauri::Url::parse("https://example.org/path").unwrap();
        let same=tauri::Url::parse("https://example.org/new").unwrap();
        let sibling=tauri::Url::parse("https://accounts.example.org/").unwrap();
        let different=tauri::Url::parse("https://example.net/").unwrap();
        let local=tauri::Url::parse("https://127.0.0.1/").unwrap();
        assert!(!allows_site_navigation(id,&left),"unbound renderer may not navigate");
        assert!(!needs_fresh_site(id,&left).unwrap());
        bind_site(id,&left).unwrap();
        assert!(allows_site_navigation(id,&same));
        assert!(!allows_site_navigation(id,&sibling));
        assert!(!allows_site_navigation(id,&different));
        assert!(needs_fresh_site(id,&different).unwrap());
        assert!(bind_site(id,&different).is_err());
        assert!(bind_site(id,&local).is_err());
        assert!(allows_site_navigation(id,&same));
        sites().lock().unwrap().remove(&id);
        assert!(!allows_site_navigation(id,&left));
    }
    #[test] fn blocked_site_choice_is_exact_one_use_and_cannot_be_replaced(){
        let id=4_294_966_997;
        let source=tauri::Url::parse("https://example.org/").unwrap();
        let target=tauri::Url::parse("https://different.example/path").unwrap();
        let other=tauri::Url::parse("https://another.example/").unwrap();
        bind_site(id,&source).unwrap();
        let (token,host)=note_blocked_site(id,&target).unwrap();
        assert_eq!(host,"different.example");
        assert!(note_blocked_site(id,&other).is_none());
        assert!(take_blocked_site(id,"00000000000000000000000000000000").is_err());
        assert_eq!(take_blocked_site(id,&token).unwrap(),target);
        assert!(take_blocked_site(id,&token).is_err());
        assert!(!allows_site_navigation(id,&other));
        sites().lock().unwrap().remove(&id);
    }
    #[test] fn proxy_never_available_until_created(){
        let id=4_294_967_000;
        assert!(proxy_url(id).is_err());
    }
    #[test] fn socks_connect_replies_are_well_formed(){
        assert_eq!(reply(0),[5,0,0,1,0,0,0,0,0,0]);
        assert_eq!(reply(7)[1],7);
    }
    #[tokio::test] async fn socks_denial_delivers_full_frame_on_real_loopback_tcp(){
        // Test complete pipelined IPv4, IPv6, invalid commands and numeric
        // textual domains without initializing Arti or making external calls.
        let mut ipv6=vec![5,1,0,4];ipv6.extend([0u8;15]);ipv6.push(1);ipv6.extend([0,80]);
        let mut cases=vec![
            (vec![5,1,0,1,127,0,0,1,0,80],8),
            (ipv6,8),
            (vec![5,2,0,3,3,b'a',b'.',b'b',0,80],7),
            (vec![5,1,0,3,9,b'1',b'2',b'7',b'.',b'0',b'.',b'0',b'.',b'1',0,80],8),
            (vec![5,1,0,3,0,0,80],8),
        ];
        for host in ["printer.local","router.home.arpa","intranet","0177.0.0.1","name..example"]{
            let mut request=vec![5,1,0,3,host.len() as u8];
            request.extend(host.as_bytes());request.extend([0,80]);cases.push((request,8));
        }
        for (request,status) in cases{
            tokio::time::timeout(Duration::from_secs(5),async{
                let listener=TcpListener::bind(("127.0.0.1",0)).await.unwrap();
                let address=listener.local_addr().unwrap();
                let server=tokio::spawn(async move{
                    let (mut socket,_)=listener.accept().await.unwrap();
                    assert!(socks_handshake(&mut socket).await.unwrap().is_none());
                });
                let mut peer=TcpStream::connect(address).await.unwrap();
                peer.write_all(&[5,1,0]).await.unwrap();
                let mut method=[0u8;2];peer.read_exact(&mut method).await.unwrap();
                assert_eq!(method,[5,0]);
                peer.write_all(&request).await.unwrap();
                let mut denied=[0u8;10];peer.read_exact(&mut denied).await.unwrap();
                assert_eq!(denied,reply(status));
                let mut after=[0u8;1];assert_eq!(peer.read(&mut after).await.unwrap(),0);
                server.await.unwrap();
            }).await.expect("bounded local SOCKS denial");
        }
    }
    #[test] fn reject_tor_local_or_numeric_top_level(){
        for input in ["https://localhost/","http://127.0.0.1:3000/","https://[::1]/",
            "https://printer.local/","https://router.home.arpa/","https://loopback/","https://localhost./","https://0x7f.0.0.1/","https://intranet/","https://a.localdomain/"]{
            assert!(!safe_top_level(&tauri::Url::parse(input).unwrap()),"{input}");
        }
        assert!(safe_top_level(&tauri::Url::parse("https://example.org/").unwrap()));
        assert!(safe_top_level(&tauri::Url::parse("http://service.onion/").unwrap()));
    }
    #[test] fn reject_local_or_malformed_destinations(){
        for host in ["localhost","secret.localhost","127.0.0.1","::1","", "example.org/other","host\nname",".invalid","invalid.","router.local","router.home.arpa","printer.lan","private.internal","node.localdomain","foo.intranet","foo.corp","foo.home","foo.invalid","foo.test","singlelabel","127.1","0x7f.0.0.1","0177.0.0.1","127.0.0.0x1","name..example","-bad.example","bad-.example","name:123.example"]{
            assert!(!valid_destination(host),"{host}");
        }
        for host in ["example.com","service.onion","xn--bcher-kva.example"]{
            assert!(valid_destination(host),"{host}");
        }
    }
}