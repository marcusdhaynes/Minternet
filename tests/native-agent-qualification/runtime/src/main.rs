//! Standalone test harness importing the exact native control and gate code.
//! Never builds, runs or distributes the user's Minternet product executable.
#![cfg(windows)]
#[path="../../../../native/desktop/src-tauri/src/agent_control.rs"]
mod agent_control;
#[path="../../../../native/desktop/src-tauri/src/agent_gate.rs"]
mod agent_gate;
#[path="../../../../native/desktop/src-tauri/src/agent_device_protocol.rs"]
mod agent_device_protocol;
#[path="../../../../native/desktop/src-tauri/src/agent_device.rs"]
mod agent_device;
#[path="../../../../native/desktop/src-tauri/src/device_secrets.rs"]
mod device_secrets;
use serde_json::{json,Value};
use std::{sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};
use tauri::{AppHandle,Manager,WebviewUrl,LogicalPosition,LogicalSize,webview::{WebviewBuilder,PageLoadEvent},window::WindowBuilder};

const ORIGIN:&str="https://example.com/";
struct Tab {id:u32,private:bool,tor:bool,secret_id:Option<String>,loading:bool,checking_unload:bool,url:String,view:Option<String>}
struct Browser {tabs:Vec<Tab>,active_id:u32}
impl Browser {fn active(&self)->Option<&Tab>{self.tabs.iter().find(|t|t.id==self.active_id)}}
fn visible_split(_: &AppHandle)->Vec<u32>{vec![]}
fn agent_pointer_clear(_: &AppHandle)->bool{true}
fn browser()->Browser{
    Browser{active_id:1,tabs:(1..=2).map(|id|Tab{id,private:false,tor:false,secret_id:None,
        loading:true,checking_unload:false,url:ORIGIN.into(),view:Some(format!("tab-{id}"))}).collect()}
}
fn check(ok:bool,label:&str)->Result<(),String>{
    if !ok{return Err(format!("FAIL: {label}"));}
    println!("PASS: {label}");Ok(())
}
fn call(app:&AppHandle,name:&str,value:Value)->Result<Value,String>{agent_control::action(app,name,value)}
fn get(app:&AppHandle,label:&str,js:&str)->Result<Value,String>{
    let view=app.get_webview(label).ok_or("Fixture controller missing")?;
    let (tx,rx)=std::sync::mpsc::sync_channel(1);
    view.eval_with_callback(js,move|result|{let _=tx.send(result);}).map_err(|e|e.to_string())?;
    let found=rx.recv_timeout(Duration::from_secs(12)).map_err(|_|"Fixture response timed out")?;
    serde_json::from_str(&found).map_err(|_|"Fixture response invalid".into())
}
fn key(grant:Value)->Result<String,String>{grant.get("key").and_then(Value::as_str).map(str::to_owned).ok_or("Grant missing".into())}
fn inspect(app:&AppHandle,key:&str)->Result<Value,String>{call(app,"agent-control-execute",json!({"key":key,"operation":{"op":"inspect"}}))}
fn element(r:&Value,name:&str)->Result<i64,String>{
    r.get("elements").and_then(Value::as_array).into_iter().flatten()
      .find(|e|e.get("name").and_then(Value::as_str)==Some(name))
      .and_then(|e|e.get("id").and_then(Value::as_i64)).ok_or(format!("Missing fixture element: {name}"))
}
fn mutate(app:&AppHandle,key:&str,op:Value)->Result<Value,String>{
    let approval=call(app,"agent-control-approve",json!({"key":key,"operation":op}))?
        .get("approval").and_then(Value::as_str).ok_or("Approval missing")?.to_owned();
    call(app,"agent-control-execute",json!({"key":key,"operation":op,"approval":approval}))
}
fn qualify(app:&AppHandle,loaded:&[Arc<AtomicBool>;2],root:&std::path::Path)->Result<(),String>{
    let deadline=Instant::now()+Duration::from_secs(45);
    while !loaded.iter().all(|l|l.load(Ordering::Acquire)){
        if Instant::now()>=deadline{return Err("Public test origin did not load in both controllers".into());}
        std::thread::sleep(Duration::from_millis(100));
    }
    // Fixture-only injection: exactly the isolated test pages, never a user
    // profile or provider account. No production command can use this hook.
    let setup=r#"(()=>{
      if(location.href!=='https://example.com/')return false;
      document.body.replaceChildren();
      document.body.style.cssText='margin:12px;background:#fff;color:#000;font:18px Arial;min-height:2400px';
      const caption=document.createElement('label');caption.htmlFor='agent-lab-entry';caption.textContent='Ordinary fixture input';
      const input=document.createElement('input');input.id='agent-lab-entry';input.autocomplete='off';
      const passLabel=document.createElement('label');passLabel.htmlFor='agent-lab-password';passLabel.textContent='Password';
      const pass=document.createElement('input');pass.id='agent-lab-password';pass.type='password';pass.value='synthetic-not-a-secret';
      const action=document.createElement('button');action.id='agent-lab-action';action.textContent='Apply fixture';
      action.addEventListener('click',event=>{document.body.dataset.result=input.value;document.body.dataset.trusted=String(event.isTrusted)});
      document.body.append(caption,input,document.createElement('br'),passLabel,pass,document.createElement('br'),action);
      return true;
    })()"#;
    check(get(app,"tab-1",setup)?==json!(true),"first actual Tauri WebView2 rendered synthetic fixture")?;
    check(get(app,"tab-2",setup)?==json!(true),"second actual Tauri WebView2 rendered separate fixture")?;
    let read=key(call(app,"agent-control-grant",json!({"mode":"read"}))?)?;
    let r=inspect(app,&read)?;
    let input=element(&r,"Ordinary fixture input")?;
    check(!r.to_string().contains("synthetic-not-a-secret")&&!r.to_string().contains("Password"),"native AX projection omits password field and value")?;
    check(call(app,"agent-control-execute",json!({"key":read,"operation":{"op":"click","element":input}})).is_err(),"read-only grant denies mutation")?;
    let k=key(call(app,"agent-control-grant",json!({"mode":"interact"}))?)?;
    let r=inspect(app,&k)?;let input=element(&r,"Ordinary fixture input")?;
    check(mutate(app,&k,json!({"op":"type","element":input,"text":"LIGHTWEIGHT-NATIVE-OK"}))?==json!({"ok":true}),"actual native approved typing")?;
    let r=inspect(app,&k)?;let button=element(&r,"Apply fixture")?;
    check(mutate(app,&k,json!({"op":"click","element":button}))?==json!({"ok":true}),"actual native approved pointer click")?;
    check(get(app,"tab-1","[document.body.dataset.result,document.body.dataset.trusted]")?==json!(["LIGHTWEIGHT-NATIVE-OK","true"]),"real existing WebView2 renderer received trusted click")?;
    check(get(app,"tab-2","[document.getElementById('agent-lab-entry').value,document.body.dataset.result||'']")?==json!(["",""]),"unselected controller unaffected")?;
    check(call(app,"agent-control-execute",json!({"key":k,"operation":{"op":"scroll","deltaY":500}}))?==json!({"ok":true}),"actual native scroll dispatch")?;
    std::thread::sleep(Duration::from_millis(500));
    check(get(app,"tab-1","scrollY")?.as_f64().unwrap_or(0.0)>0.0,"real WebView2 page scrolled")?;
    // Re-inspect after interaction, approve a control, then change its
    // semantic label without navigation. The native gate must not click it.
    get(app,"tab-1","scrollTo(0,0);true")?;
    let r=inspect(app,&k)?;let button=element(&r,"Apply fixture")?;
    let op=json!({"op":"click","element":button});
    let approved=call(app,"agent-control-approve",json!({"key":k,"operation":op}))?
        .get("approval").and_then(Value::as_str).ok_or("Approval missing")?.to_owned();
    get(app,"tab-1","document.getElementById('agent-lab-action').textContent='Changed fixture';true")?;
    check(call(app,"agent-control-execute",json!({"key":k,"operation":op,"approval":approved})).is_err(),"semantic change invalidates exact approval")?;
    let k=key(call(app,"agent-control-grant",json!({"mode":"read"}))?)?;
    {let state=app.state::<Mutex<Browser>>();state.lock().map_err(|_|"Fixture state unavailable")?.active_id=2;}
    agent_control::revoke_if_stale(app);
    check(inspect(app,&k).is_err(),"native target switch revokes grant")?;
    {let state=app.state::<Mutex<Browser>>();let mut b=state.lock().map_err(|_|"Fixture state unavailable")?;b.tabs[1].private=true;}
    check(call(app,"agent-control-grant",json!({"mode":"read"})).is_err(),"private browser-state target cannot be granted")?;
    check(!root.join("profile/DevToolsActivePort").exists()&&!root.join("profile/EBWebView/DevToolsActivePort").exists(),"no external debugging endpoint created")?;
    if std::env::var_os("MINTERNET_AGENT_FIXTURE_FILE").is_some(){
        {let state=app.state::<Mutex<Browser>>();let mut b=state.lock().map_err(|_|"Fixture state unavailable")?;
            b.active_id=1;b.tabs[1].private=false;}
        check(get(app,"tab-1",setup)?==json!(true),"reset isolated fixture for relay verification")?;
        get(app,"tab-1","delete document.body.dataset.result;delete document.body.dataset.trusted;scrollTo(0,0);true")?;
        qualify_relay(app)?;
    }
    Ok(())
}
// Test-only TLS transport trusts just the ephemeral qualification CA. The
// real product builder still rejects loopback and accepts only its pinned
// approved HTTPS origin. This does not change system certificate trust.
#[derive(serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct FixtureConfig{origin:String,device_key:String,ca_der:String,ready:String,actions_done:String,first_stopped:String,rearm:String,second_ready:String,second_done:String}
fn wait_file(path:&str,deadline:Instant)->Result<(),String>{
    while !std::path::Path::new(path).is_file(){
        if Instant::now()>=deadline{return Err("Relay fixture timed out".into());}
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
fn stop_device(app:&AppHandle)->Result<(),String>{
    agent_device::action(app,"agent-device-stop",Value::Null)?;
    let stop_by=Instant::now()+Duration::from_secs(8);
    while agent_device::action(app,"agent-device-status",Value::Null)?.get("active").and_then(Value::as_bool)==Some(true){
        if Instant::now()>=stop_by{return Err("Native device stop did not complete".into());}
        std::thread::sleep(Duration::from_millis(80));
    }
    Ok(())
}
fn qualify_relay(app:&AppHandle)->Result<(),String>{
    let file=std::env::var("MINTERNET_AGENT_FIXTURE_FILE").map_err(|_|"Missing fixture file")?;
    let config:FixtureConfig=serde_json::from_slice(&std::fs::read(file).map_err(|_|"Fixture configuration unavailable")?).map_err(|_|"Invalid fixture configuration")?;
    let parsed:tauri::Url=config.origin.parse().map_err(|_|"Invalid fixture origin")?;
    if parsed.scheme()!="https"||parsed.host_str()!=Some("127.0.0.1")||parsed.port().is_none()||parsed.origin().ascii_serialization()!=config.origin{
        return Err("Fixture must be an isolated HTTPS loopback origin".into());
    }
    let mut roots=rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(std::fs::read(config.ca_der).map_err(|_|"Fixture CA unavailable")?)).map_err(|_|"Invalid fixture CA")?;
    let tls=rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().map_err(|_|"Invalid fixture TLS")?.with_root_certificates(roots).with_no_client_auth();
    let agent=ureq::AgentBuilder::new().redirects(0).timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(3)).timeout_write(Duration::from_secs(3)).tls_config(Arc::new(tls)).build();
    let token=zeroize::Zeroizing::new(config.device_key);
    let transport=agent_device::fixture_lease_transport(config.origin.clone(),zeroize::Zeroizing::new(token.as_str().to_owned()),agent.clone())?;
    agent_device::start_with_transport(app,"interact",transport)?;
    std::fs::write(&config.ready,"ready").map_err(|_|"Fixture marker unavailable")?;
    let deadline=Instant::now()+Duration::from_secs(75);
    let mut decisions=0;
    loop{
        if Instant::now()>=deadline{return Err("Relay owner approval timed out".into());}
        let status=agent_device::action(app,"agent-device-status",Value::Null)?;
        if let Some(p)=status.get("pending").filter(|p|p.is_object()){
            let nonce=p.get("nonce").and_then(Value::as_str).ok_or("Missing local nonce")?;
            let action=p.get("operation").and_then(Value::as_str).unwrap_or("");
            let label=p.get("label").and_then(Value::as_str).unwrap_or("");
            match decisions{
                0=>check(action=="type"&&label=="Ordinary fixture input"&&p.get("text")==Some(&json!("REMOTE-LIGHTWEIGHT-OK")),"exact remote text proposal displayed locally")?,
                1|2=>check(action=="click"&&label=="Apply fixture","exact remote click proposal displayed locally")?,
                _=>return Err("Unexpected additional approval request".into())
            }
            let approve=decisions<2;
            agent_device::action(app,"agent-device-decide",json!({"nonce":nonce,"approve":approve}))?;
            decisions+=1;
        }
        if decisions==3&&std::path::Path::new(&config.actions_done).is_file(){break;}
        if status.get("active").and_then(Value::as_bool)!=Some(true){return Err("Device disconnected during qualification".into());}
        std::thread::sleep(Duration::from_millis(80));
    }
    check(get(app,"tab-1","[document.body.dataset.result,document.body.dataset.trusted]")?==json!(["REMOTE-LIGHTWEIGHT-OK","true"]),"HTTPS relay produced approved real text and trusted click")?;
    check(get(app,"tab-1","scrollY")?.as_f64().unwrap_or(0.0)>0.0,"HTTPS relay scroll changed real page")?;
    check(get(app,"tab-2","[document.getElementById('agent-lab-entry').value,document.body.dataset.result||'']")?==json!(["",""]),"HTTPS relay never touched other controller")?;
    stop_device(app)?;
    std::fs::write(&config.first_stopped,"stopped").map_err(|_|"Fixture marker unavailable")?;
    wait_file(&config.rearm,Instant::now()+Duration::from_secs(20))?;
    let transport=agent_device::fixture_lease_transport(config.origin,token,agent)?;
    agent_device::start_with_transport(app,"read",transport)?;
    std::fs::write(&config.second_ready,"rearmed").map_err(|_|"Fixture marker unavailable")?;
    wait_file(&config.second_done,Instant::now()+Duration::from_secs(20))?;
    stop_device(app)?;
    check(true,"owner can re-arm without re-registering private connector; both local leases ended")?;
    Ok(())
}
fn main(){
    assert_eq!(std::env::var("RUNNER_ENVIRONMENT").ok().as_deref(),Some("github-hosted"),"Disposable GitHub hosted qualification only");
    let root=std::env::temp_dir().join(format!("minternet-agent-runtime-{}",std::process::id()));
    std::fs::create_dir_all(&root).expect("fixture directory");
    let loaded=[Arc::new(AtomicBool::new(false)),Arc::new(AtomicBool::new(false))];
    tauri::Builder::default().manage(Mutex::new(browser())).manage(agent_control::State::default()).manage(agent_device::State::default())
      .setup(move|app|{
        let window=WindowBuilder::new(app,"main").title("Disposable native controller test").inner_size(1100.0,650.0).build()?;
        for (i,ready) in loaded.iter().cloned().enumerate(){
            let id=(i+1) as u32;let on_load=app.handle().clone();let on_nav=app.handle().clone();
            let builder=WebviewBuilder::new(format!("tab-{id}"),WebviewUrl::External(ORIGIN.parse()?))
                .data_directory(root.join("profile"))
                .on_navigation(move|_|{agent_control::revoke_tab(&on_nav,id);true})
                .on_page_load(move|_,event|{
                    if matches!(event.event(),PageLoadEvent::Started){agent_control::revoke_tab(&on_load,id);}
                    if matches!(event.event(),PageLoadEvent::Finished)&&event.url().as_str()==ORIGIN{
                       if let Ok(mut b)=on_load.state::<Mutex<Browser>>().lock(){if let Some(t)=b.tabs.iter_mut().find(|t|t.id==id){t.loading=false;}}
                       ready.store(true,Ordering::Release);
                    }
                });
            window.add_child(builder,LogicalPosition::new(i as f64*550.0,0.0),LogicalSize::new(550.0,650.0))?;
        }
        let app2=app.handle().clone();let ready=loaded.clone();let root=root.clone();
        std::thread::spawn(move||match qualify(&app2,&ready,&root){
            Ok(())=>{println!("PASS: direct native Tauri controller agent fixture");app2.exit(0);}
            Err(e)=>{eprintln!("{e}");app2.exit(1);}
        });
        Ok(())
      }).run(tauri::generate_context!()).expect("Native runtime qualification host");
}
