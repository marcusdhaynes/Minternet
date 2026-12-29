//! Generic, locally authorized native extension companion broker.
//! No product-specific RPC, account, capture or signaling implementation.
use tauri::AppHandle;
#[cfg(not(windows))]
#[derive(Default)]
pub struct Companions;
#[cfg(windows)]
mod windows_host{
use super::*;
use tauri::{Manager,WebviewUrl,LogicalPosition,LogicalSize,webview::WebviewBuilder};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::HashMap,fs,io::{BufRead,BufReader,Read,Write},path::{Path,PathBuf},process::{Child,ChildStdin,Command,Stdio},sync::{Mutex,mpsc},time::{Duration,Instant}};
use std::os::windows::{io::AsRawHandle,process::CommandExt};
use windows::{core::PCWSTR,Win32::{Foundation::{HANDLE,CloseHandle},System::JobObjects::{
    CreateJobObjectW,SetInformationJobObject,AssignProcessToJobObject,JobObjectExtendedLimitInformation,JOBOBJECT_EXTENDED_LIMIT_INFORMATION,JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
}}};
#[derive(Default)]
pub struct Companions(Mutex<HashMap<String,Running>>,Mutex<HashMap<String,Instant>>);
#[derive(Clone)]
struct Descriptor{
    id:String,name:String,exe:PathBuf,sha:String,scope:tauri::Url,presence:String,link_event:String,workspace:bool
}
fn valid_id(id:&str)->bool{id.len()==24&&id.bytes().all(|b|b.is_ascii_hexdigit())}
fn event_name(s:&str)->bool{!s.is_empty()&&s.len()<=80&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b':')}
fn in_scope(url:&tauri::Url,scope:&tauri::Url)->bool{
    url.scheme()=="https"&&url.origin()==scope.origin()&&url.username().is_empty()&&url.password().is_none()&&url.path().starts_with(scope.path())
}
fn descriptor(app:&AppHandle,source:&str,id:&str)->Result<Descriptor,String>{
    if source!="minternet"||!valid_id(id){return Err("Native companions require an installed Minternet extension package".into());}
    let folder=format!("{source}-{id}");
    let ordinary=super::super::extensions::active_dir(app)?.join(&folder);
    let separate=super::super::extensions::workspace_active_dir(app)?.join(&folder);
    let workspace=separate.join("manifest.json").is_file();
    if workspace&&ordinary.join("manifest.json").is_file(){return Err("Ambiguous native extension identity".into());}
    let dir=if workspace{separate}else{ordinary};
    let root=dir.canonicalize().map_err(|_|"Enable the installed extension first")?;
    let manifest:Value=serde_json::from_slice(&fs::read(root.join("manifest.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    let spec=manifest.pointer("/minternet/nativeCompanion").ok_or("No native companion in this package")?;
    if workspace!=(spec.get("workspace").and_then(Value::as_bool)==Some(true)){return Err("Workspace descriptor is stored in the wrong extension directory".into());}
    let file=spec.get("file").and_then(Value::as_str).ok_or("Missing companion executable")?;
    let relative=Path::new(file);
    if !file.starts_with("native/")||file.contains('\\')||file.contains(':')||
       !relative.components().all(|p|matches!(p,std::path::Component::Normal(_)))||
       relative.extension().and_then(|s|s.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case("exe")){
        return Err("Invalid companion executable path".into());
    }
    let exe=root.join(relative).canonicalize().map_err(|_|"Companion executable missing; install the built package")?;
    if !exe.starts_with(&root)||!exe.is_file(){return Err("Companion executable outside its package".into());}
    let sha=spec.get("sha256").and_then(Value::as_str).filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or("Invalid companion checksum")?.to_ascii_lowercase();
    let scope=tauri::Url::parse(spec.get("webScope").and_then(Value::as_str).ok_or("Missing extension web scope")?).map_err(|_|"Invalid extension web scope")?;
    if scope.scheme()!="https"||scope.host_str().is_none()||!scope.username().is_empty()||scope.password().is_some()||scope.query().is_some()||scope.fragment().is_some()||!scope.path().ends_with('/'){
        return Err("Native extension web scope must be a secure origin and directory".into());
    }
    let presence=spec.get("presenceEvent").and_then(Value::as_str).filter(|s|event_name(s)).ok_or("Invalid extension presence event")?.to_owned();
    let link_event=spec.get("linkEvent").and_then(Value::as_str).filter(|s|event_name(s)).ok_or("Invalid extension link event")?.to_owned();
    let name=manifest.get("name").and_then(Value::as_str).unwrap_or("Native extension").chars().take(100).collect();
    Ok(Descriptor{id:id.to_owned(),name,exe,sha,scope,presence,link_event,workspace})
}
fn verify_file(d:&Descriptor)->Result<(),String>{
    let mut file=fs::File::open(&d.exe).map_err(|e|e.to_string())?;
    let size=file.metadata().map_err(|e|e.to_string())?.len();
    if size<100_000||size>32*1024*1024{return Err("Invalid native companion size".into());}
    let mut first=[0u8;2];file.read_exact(&mut first).map_err(|e|e.to_string())?;
    if &first!=b"MZ"{return Err("Companion is not a Windows executable".into());}
    let mut hash=Sha256::new();hash.update(first);
    let mut block=[0u8;65536];loop{let n=file.read(&mut block).map_err(|e|e.to_string())?;if n==0{break;}hash.update(&block[..n]);}
    if format!("{:x}",hash.finalize())!=d.sha{return Err("Native companion checksum mismatch; reinstall the package".into());}
    Ok(())
}
fn approval_file(app:&AppHandle,id:&str)->Result<PathBuf,String>{
    if !valid_id(id){return Err("Invalid extension ID".into());}
    Ok(app.path().app_data_dir().map_err(|e|e.to_string())?.join("extensions").join("companion-approvals").join(format!("{id}.json")))
}
fn approved(app:&AppHandle,d:&Descriptor)->bool{
    approval_file(app,&d.id).ok().and_then(|p|fs::read(p).ok()).and_then(|v|serde_json::from_slice::<Value>(&v).ok()).is_some_and(|v|v.get("sha256").and_then(Value::as_str)==Some(d.sha.as_str()))
}
// Consent is given by the deliberate Connect click in trusted local chrome,
 // which presents the native permission inline and binds it to the shown hash.
fn consent_matches(op:&str,confirmed_sha:Option<&str>,installed_sha:&str)->bool{
    op=="connect"&&confirmed_sha==Some(installed_sha)
}
fn authorize(app:&AppHandle,d:&Descriptor)->Result<(),String>{
    verify_file(d)?;
    let path=approval_file(app,&d.id)?;
    if let Some(dir)=path.parent(){fs::create_dir_all(dir).map_err(|e|e.to_string())?;}
    fs::write(path,serde_json::to_vec(&json!({"sha256":d.sha})).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    Ok(())
}
struct Running{
    child:Child,input:ChildStdin,output:mpsc::Receiver<Result<Value,String>>,job:isize,sha:String
}
impl Drop for Running{
    fn drop(&mut self){
        // Kill-on-close owns the complete native process tree, including
        // capture/codec children. Disabling an extension cannot leave it alive.
        if self.job!=0{let _=unsafe{CloseHandle(HANDLE(self.job as _))};self.job=0;}
        let _=self.child.kill();let _=self.child.wait();
    }
}
impl Running{
    fn spawn(d:&Descriptor)->Result<Self,String>{
        verify_file(d)?;
        let job=unsafe{CreateJobObjectW(None,PCWSTR::null())}.map_err(|e|e.to_string())?;
        let mut info=JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Err(e)=unsafe{SetInformationJobObject(job,JobObjectExtendedLimitInformation,&info as *const _ as _,std::mem::size_of_val(&info) as u32)}{
            let _=unsafe{CloseHandle(job)};return Err(e.to_string());
        }
        let spawn=Command::new(&d.exe).arg("--extension-host-v1")
            .current_dir(d.exe.parent().ok_or("Missing companion directory")?)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x08000000).spawn();
        let mut child=match spawn{Ok(c)=>c,Err(e)=>{let _=unsafe{CloseHandle(job)};return Err(e.to_string());}};
        if let Err(e)=unsafe{AssignProcessToJobObject(job,HANDLE(child.as_raw_handle() as _))}{
            let _=child.kill();let _=child.wait();let _=unsafe{CloseHandle(job)};return Err(format!("Could not safely supervise native companion: {e}"));
        }
        let input=child.stdin.take().unwrap();let stdout=child.stdout.take().unwrap();
        let (tx,output)=mpsc::channel();
        std::thread::spawn(move||{
            let mut reader=BufReader::new(stdout);
            loop{
                let mut line=String::new();
                match (&mut reader).take(65_537).read_line(&mut line){
                    Ok(0)|Err(_)=>break,
                    Ok(n) if n<=65_536=>{if tx.send(serde_json::from_str(&line).map_err(|_|"Invalid native companion response".into())).is_err(){break;}},
                    _=>break
                }
            }
        });
        let mut running=Self{child,input,output,job:job.0 as isize,sha:d.sha.clone()};
        // Only start the application service after the process is supervised.
        running.call("start")?;
        Ok(running)
    }
    fn call(&mut self,op:&str)->Result<Value,String>{
        writeln!(self.input,"{}",json!({"op":op})).and_then(|_|self.input.flush()).map_err(|_|"Native companion is offline".to_owned())?;
        let response=self.output.recv_timeout(Duration::from_secs(16)).map_err(|_|"Native companion did not respond".to_owned())??;
        if response.get("ok").and_then(Value::as_bool)!=Some(true){return Err(response.get("message").and_then(Value::as_str).unwrap_or("Native companion command failed").chars().take(240).collect());}
        Ok(response)
    }
}
fn dispatch_presence(app:&AppHandle,d:&Descriptor,available:bool){
    // The workspace launcher never communicates with any existing site tab.
    if d.workspace{return;}
    let script=format!("window.dispatchEvent(new CustomEvent({},{{detail:{{available:{available}}}}}))",json!(d.presence));
    let labels=app.state::<Mutex<super::super::Browser>>().lock().map(|b|
        b.tabs.iter().filter(|t|!t.private&&!t.tor&&t.secret_id.is_none()).filter_map(|t|t.view.clone()).collect::<Vec<_>>()).unwrap_or_default();
    for label in labels{if let Some(view)=app.get_webview(&label){if view.url().ok().as_ref().is_some_and(|u|in_scope(u,&d.scope)){let _=view.eval(&script);}}}
}
fn close_probe(app:&AppHandle,id:&str){
    if let Some(view)=app.get_webview(&format!("extension-probe-{id}")){let _=view.close();}
}
fn dispatch_web(app:&AppHandle,d:&Descriptor,web:&Value){
    if d.workspace{return;}
    let mode=web.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode=="close"{close_probe(app,&d.id);return;}
    if !matches!(mode,"probe"|"open"){return;}
    let Some(raw)=web.get("url").and_then(Value::as_str).filter(|s|s.len()<=2048)else{return};
    let Ok(url)=tauri::Url::parse(raw)else{return};
    if !in_scope(&url,&d.scope){return;}
    close_probe(app,&d.id);
    if mode=="open"{
        let id={let state=app.state::<Mutex<super::super::Browser>>();let Ok(mut b)=state.lock()else{return;};let Ok(id)=b.add(false)else{return;};id};
        let _=super::super::navigate_tab(app,id,Some(url),true);return;
    }
    if web.get("event").and_then(Value::as_str)==Some(d.link_event.as_str()){
        if let Some(detail)=web.get("detail").and_then(Value::as_str).filter(|v|v.len()<=128){
            let script=format!("window.dispatchEvent(new CustomEvent({},{{detail:{}}}))",json!(d.link_event),json!(detail));
            let labels=app.state::<Mutex<super::super::Browser>>().lock().map(|b|b.tabs.iter().filter(|t|!t.private&&!t.tor&&t.secret_id.is_none()).filter_map(|t|t.view.clone()).collect::<Vec<_>>()).unwrap_or_default();
            for label in labels{if let Some(view)=app.get_webview(&label){if view.url().ok().as_ref().is_some_and(|u|in_scope(u,&d.scope)){let _=view.eval(&script);}}}
        }
    }
    let Some(window)=app.get_window("main")else{return};
    let allowed=d.scope.clone();let exact=url.path().to_owned();
    let label=format!("extension-probe-{}",d.id);
    let builder=WebviewBuilder::new(label,WebviewUrl::External(url))
        .on_navigation(move|u|in_scope(u,&allowed)&&u.path()==exact)
        .disable_drag_drop_handler();
    let builder=if super::super::extensions::any_enabled(app){
        if let (Ok(directory),Ok(active))=(super::super::extensions::isolated_site_dir(app),super::super::extensions::active_dir(app)){
            builder.data_directory(directory).browser_extensions_enabled(true).extensions_path(active)
        }else{builder}
    }else{builder};
    if let Ok(view)=window.add_child(builder,LogicalPosition::new(-2.0,-2.0),LogicalSize::new(1.0,1.0)){let _=view.hide();}
}
pub fn action(app:&AppHandle,source:&str,id:&str,op:&str,confirmed_sha:Option<&str>)->Result<Value,String>{
    if !matches!(op,"status"|"connect"|"pause"|"disconnect"){return Err("Unsupported companion action".into());}
    let d=descriptor(app,source,id)?;
    // Stop the superseded executable before checking approval for the new
    // checksum. An unapproved update must never leave old code serving.
    let registry=app.state::<Companions>();
    {
        let mut hosts=registry.0.lock().map_err(|_|"Native extension registry unavailable")?;
        if hosts.get(id).is_some_and(|h|h.sha!=d.sha||!approved(app,&d)){
            hosts.remove(id);
            if let Ok(mut attempts)=registry.1.lock(){attempts.remove(id);}
        }
    }
    if !approved(app,&d){
        let owner=app.clone();let descriptor=d.clone();
        let _=app.run_on_main_thread(move||{dispatch_presence(&owner,&descriptor,false);close_probe(&owner,&descriptor.id);});
        if !consent_matches(op,confirmed_sha,&d.sha){
            if op=="connect"{return Err("Native extension package changed. Review its inline Connect control.".into());}
            return Ok(json!({"ok":true,"state":{"approved":false,"signedIn":false,"enabled":false,"supported":true},"scope":d.scope.as_str(),"packageSha":d.sha}));
        }
        authorize(app,&d)?;
    }
    let result={
        let mut hosts=registry.0.lock().map_err(|_|"Native extension registry unavailable")?;
        if hosts.get(id).is_some_and(|h|h.sha!=d.sha){hosts.remove(id);}
        if !hosts.contains_key(id){
            let mut attempts=registry.1.lock().map_err(|_|"Native extension retry registry unavailable")?;
            if op=="status"&&attempts.get(id).is_some_and(|t|t.elapsed()<Duration::from_secs(15)){return Err("Native companion is restarting; retry shortly".into());}
            attempts.insert(id.to_owned(),Instant::now());drop(attempts);
            hosts.insert(id.to_owned(),Running::spawn(&d)?);
        }
        let response=hosts.get_mut(id).ok_or("Native extension not running")?.call(op);
        if response.is_err(){
            hosts.remove(id);
            if matches!(op,"pause"|"disconnect"){
                if let Ok(path)=approval_file(app,id){let _=fs::remove_file(path);}
            }
        }
        response
    };
    let mut response=result?;
    if let Some(state)=response.get_mut("state").and_then(Value::as_object_mut){state.insert("approved".into(),Value::Bool(true));}
    let available=response.pointer("/state/signedIn").and_then(Value::as_bool)==Some(true);
    let web=response.get("web").cloned().unwrap_or(Value::Null);
    let owner=app.clone();let descriptor=d.clone();
    let _=app.run_on_main_thread(move||{dispatch_presence(&owner,&descriptor,available);dispatch_web(&owner,&descriptor,&web);});
    let object=response.as_object_mut().ok_or("Invalid native companion reply")?;
    object.insert("scope".into(),json!(d.scope.as_str()));
    object.insert("packageSha".into(),json!(d.sha));
    Ok(response)
}
pub fn stop(app:&AppHandle,source:&str,id:&str,revoke:bool){
    if let Ok(d)=descriptor(app,source,id){
        let task=app.clone();let descriptor=d.clone();
        let _=app.run_on_main_thread(move||{dispatch_presence(&task,&descriptor,false);close_probe(&task,&descriptor.id);});
    }
    if let Ok(mut hosts)=app.state::<Companions>().0.lock(){hosts.remove(id);}
    if revoke{if let Ok(path)=approval_file(app,id){let _=fs::remove_file(path);}}
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn one_click_consent_is_package_bound_twenty_passes(){
  for pass in 0..20{
   let installed=format!("{:064x}",pass+1);
   let stale=format!("{:064x}",pass+2);
   assert!(consent_matches("connect",Some(&installed),&installed));
   assert!(!consent_matches("connect",Some(&stale),&installed));
   assert!(!consent_matches("connect",None,&installed));
   for op in ["status","pause","disconnect"]{assert!(!consent_matches(op,Some(&installed),&installed));}
  }
 }
 #[test]fn scoped_web_navigation_cannot_escape_the_extension_directory(){
  let scope=tauri::Url::parse("https://example.test/app/").unwrap();
  for _ in 0..20{
   assert!(in_scope(&tauri::Url::parse("https://example.test/app/login#code").unwrap(),&scope));
   for bad in ["http://example.test/app/","https://example.test/other/","https://example.test.evil/app/","https://user@example.test/app/"]{
    assert!(!in_scope(&tauri::Url::parse(bad).unwrap(),&scope));
   }
   assert!(valid_id("0123456789abcdef01234567"));assert!(!valid_id("../native"));
  }
 }
}
}
#[cfg(windows)]
pub use windows_host::{Companions,action,stop};
#[cfg(not(windows))]
pub fn action(_app:&AppHandle,_source:&str,_id:&str,_op:&str,_confirmed_sha:Option<&str>)->Result<serde_json::Value,String>{Err("Native extension companions currently require Windows".into())}
#[cfg(not(windows))]
pub fn stop(_app:&AppHandle,_source:&str,_id:&str,_revoke:bool){}
