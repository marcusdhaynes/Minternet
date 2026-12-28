//! Hosted CI fixture only. Invoked from the native authenticated-exit probe;
//! no renderer IPC action introduces a fault or accepts arbitrary destinations.
use std::sync::{OnceLock,atomic::{AtomicU8,AtomicU32,Ordering}};
use std::time::Duration;
use tauri::Manager;
static PHASE:AtomicU8=AtomicU8::new(0);
static TAB:AtomicU32=AtomicU32::new(0);
static OLD_GENERATION:OnceLock<String>=OnceLock::new();
pub fn enabled()->bool{
    std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()==Some("github-hosted") &&
        std::env::args().any(|a|a=="--minternet-tor-browser-smoke")
}
fn eval(app:&tauri::AppHandle,label:&str,script:String)->Result<String,String>{
    let handle=app.clone();let name=label.to_owned();
    let (send,receive)=std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move||{
        if let Some(view)=handle.get_webview(&name){
            let _=view.eval_with_callback(&script,move|raw|{let _=send.send(raw);});
        }
    }).map_err(|_|"Unable to schedule loss fixture renderer evaluation")?;
    receive.recv_timeout(Duration::from_secs(5)).map_err(|_|"Loss fixture renderer evaluation timed out".into())
}
fn authenticated_fetch(app:&tauri::AppHandle,label:&str,expect_online:bool,canary:Option<&std::net::TcpListener>)->Result<(),String>{
    let key=format!("__minternet_loss_fixture_{:032x}",rand::random::<u128>());
    let key_json=serde_json::to_string(&key).map_err(|_|"Fixture key serialization")?;
    let port=canary.map(|l|l.local_addr().map(|a|a.port())).transpose().map_err(|_|"Fixture address unavailable")?.unwrap_or(0);
    let script=r#"(()=>{
      if(location.origin!=='https://check.torproject.org'||location.pathname!=='/api/ip')return false;
      const key=__KEY__,port=__PORT__;
      window[key]=0;
      if(port){
        for(const host of ['127.0.0.1','localhost','127.1']){
          const root='https://'+host+':'+port+'/';
          const img=document.createElement('img');img.src=root+'loss-image';document.body.append(img);
          fetch(root+'loss-fetch',{mode:'no-cors',cache:'no-store'}).catch(()=>{});
          try{new WebSocket('wss://'+host+':'+port+'/loss-socket');}catch{}
        }
      }
      fetch('/api/ip?minternet_loss_fixture='+key,{cache:'no-store',credentials:'omit',redirect:'manual'})
        .then(async r=>{try{const j=await r.json();window[key]=r.ok&&j.IsTor===true?1:2;}catch{window[key]=2;}})
        .catch(e=>{window[key]=e?.name==='TypeError'?3:4;});
      return true;
    })()"#.replace("__KEY__",&key_json).replace("__PORT__",&port.to_string());
    if eval(app,label,script)?.trim()!="true"{return Err("Loss fixture did not start".into());}
    let mut verdict=0;
    for _ in 0..(if expect_online{100}else{40}){
        if let Some(l)=canary{
            match l.accept(){
                Ok(_)=>return Err("Disconnected Tor renderer reached synthetic local TCP canary".into()),
                Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{},
                Err(_)=>return Err("Loss fixture canary observation failed".into())
            }
        }
        if verdict==0{
            let raw=eval(app,label,format!("Number(window[{key_json}]||0)"))?;
            verdict=raw.trim().parse::<u8>().unwrap_or(4);
        }
        // Watch the canary for the entire bounded interval, even if fetch
        // rejects immediately. Timeout or a non-JSON response is not a pass.
        if expect_online&&verdict!=0{break;}
        std::thread::sleep(Duration::from_millis(250));
    }
    if let Some(l)=canary{
        match l.accept(){
            Ok(_)=>return Err("Disconnected Tor renderer reached synthetic local TCP canary".into()),
            Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{},
            Err(_)=>return Err("Loss fixture canary observation failed".into())
        }
    }
    if verdict!=(if expect_online{1}else{3}){return Err(format!("Unexpected Tor connection-loss fetch verdict {verdict}; timeout is not proof"));}
    Ok(())
}
// Return true only once reconnect has actually loaded a fresh IsTor=true
// JSON page, and an uncached authenticated fetch confirms it again.
pub fn proof(app:&tauri::AppHandle,label:&str,id:u32)->Result<bool,String>{
    if !enabled(){return Err("Hosted browser fixture required".into());}
    if PHASE.compare_exchange(0,1,Ordering::SeqCst,Ordering::SeqCst).is_ok(){
        TAB.store(id,Ordering::SeqCst);
        authenticated_fetch(app,label,true,None)?;
        let old=super::tor_transport::proxy_url(id)?;
        OLD_GENERATION.set(super::tor_transport::proxy_generation(id)?).map_err(|_|"Old Tor generation already recorded")?;
        let port=old.port().ok_or("Missing old SOCKS port")?;
        tauri::async_runtime::block_on(super::tor_transport::interrupt_listener_for_smoke(id))?;
        if super::tor_transport::proxy_url(id).is_ok(){return Err("Interrupted SOCKS listener still registered".into());}
        // Confirm old TCP listener is actually gone, not merely removed
        // from the app map. No connection to any person's service is made.
        let addr=std::net::SocketAddr::from(([127,0,0,1],port));
        let mut refused=false;
        let mut last_error=String::new();
        // Windows may report loopback refusal after a delay longer than
        // 100 ms. Wait for an explicit refusal, never count a timeout.
        for _ in 0..5{
            match std::net::TcpStream::connect_timeout(&addr,Duration::from_secs(3)){
                Err(e) if e.kind()==std::io::ErrorKind::ConnectionRefused=>{refused=true;break;},
                Ok(_)=>return Err("Old Tor port accepted TCP after listener task terminated".into()),
                Err(e)=>{last_error=format!("{:?} (OS {:?})",e.kind(),e.raw_os_error());}
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !refused{return Err(format!("Actual old Tor listener did not prove TCP refusal; last error: {last_error}"));}
        let canary=std::net::TcpListener::bind(("127.0.0.1",0)).map_err(|_|"Loss fixture canary bind failed")?;
        canary.set_nonblocking(true).map_err(|_|"Loss fixture canary setup failed")?;
        authenticated_fetch(app,label,false,Some(&canary))?;
        if super::tor_transport::proxy_url(id).is_ok(){return Err("Renderer silently recreated listener during outage".into());}
        PHASE.store(2,Ordering::SeqCst);
        // Call the existing trusted chrome recovery route. The page-world
        // has no IPC method to interrupt the listener or request repair.
        let failure=std::env::temp_dir().join(format!("minternet-tor-browser-{}.failed",std::process::id()));
        let handle=app.clone();
        app.run_on_main_thread(move||{
            if let Some(chrome)=handle.get_webview("chrome"){
                let script=format!("window.__TAURI__.core.invoke('browser_action',{{name:'tor-reconnect',value:{id}}}).catch(error=>window.__TAURI__.core.invoke('browser_action',{{name:'tor-browser-smoke-failure',value:'Native recovery failed: '+String(error).slice(0,140)}}))");
                if chrome.eval(&script).is_ok(){return;}
            }
            let _=std::fs::write(failure,"Native chrome recovery scheduling failed");
        }).map_err(|_|"Native chrome recovery scheduling failed")?;
        return Ok(false);
    }
    if PHASE.load(Ordering::SeqCst)==2 && super::tor_transport::proxy_url(id).is_ok() && PHASE.compare_exchange(2,3,Ordering::SeqCst,Ordering::SeqCst).is_ok(){
        if TAB.load(Ordering::SeqCst)!=id||super::tor_transport::proxy_url(id).is_err(){return Err("Recovery did not restore the original Tor tab".into());}
        if OLD_GENERATION.get()==Some(&super::tor_transport::proxy_generation(id)?){return Err("Recovery reused previous Tor proxy generation".into());}
        authenticated_fetch(app,label,true,None)?;
        return Ok(true);
    }
    Ok(false)
}
