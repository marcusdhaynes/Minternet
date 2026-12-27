//! Native, local popup protection. An extension is not required. The remote
//! document has no native commands; its one-use, per-WebView intent proof can
//! only request the ordinary bounded window route, never grant another API.
use rand::{rngs::OsRng,RngCore};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::VecDeque,path::PathBuf,sync::{Arc,Mutex},time::{Duration,Instant}};
use tauri::{AppHandle,Manager,Url};

#[derive(Clone,Copy,Debug,Default,Deserialize,Serialize,PartialEq,Eq)]
#[serde(rename_all="lowercase")]
pub enum Mode {
    #[default]
    Strong,
    Standard,
    Off,
}

#[derive(Clone,Deserialize,Serialize,Debug)]
#[serde(default,rename_all="camelCase")]
pub struct Policy {
    mode:Mode,
    allowed_hosts:Vec<String>,
    protect_video_controls:bool,
}
impl Default for Policy {
    fn default()->Self { Self{mode:Mode::Strong,allowed_hosts:vec![],protect_video_controls:true} }
}
impl Policy {
    fn mode_for(&self,opener:&str)->Mode {
        let host=Url::parse(opener).ok().and_then(|u| {
            if matches!(u.scheme(),"http"|"https"){u.host_str().map(str::to_owned)}else{None}
        });
        if host.is_some_and(|h|self.allowed_hosts.contains(&h)){Mode::Off}else{self.mode}
    }
    fn overlay_enabled(&self,opener:&str)->bool{
        self.protect_video_controls&&self.mode_for(opener)==Mode::Strong
    }
    fn validated(mut self)->Result<Self,String>{
        if self.allowed_hosts.len()>32{return Err("Use at most 32 exact website hosts.".into());}
        let mut hosts=vec![];
        for entry in self.allowed_hosts {
            let raw=entry.trim();
            if raw.is_empty(){continue;}
            if raw.len()>253||raw.chars().any(|c|matches!(c,'*'|'/'|'\\'|'?'|'#'|'@'|':'))||raw.chars().any(char::is_whitespace) {
                return Err("Enter exact website hosts, for example example.com (no paths or wildcards).".into());
            }
            let u=Url::parse(&format!("https://{raw}/")).map_err(|_|"Invalid website host")?;
            let host=u.host_str().ok_or("Invalid website host")?.to_ascii_lowercase();
            if !hosts.contains(&host){hosts.push(host);}
        }
        self.allowed_hosts=hosts;
        Ok(self)
    }
}

#[derive(Default)]
struct Saved { policy:Policy, blocked:u64 }
#[derive(Default)]
pub struct State(Mutex<Saved>);
fn file(app:&AppHandle)->Result<PathBuf,String>{
    Ok(app.path().app_data_dir().map_err(|e|e.to_string())?.join("popup-blocker.v1.json"))
}
pub fn load(app:&AppHandle){
    let policy=file(app).ok()
        .and_then(|path|{let bytes=std::fs::read(path).ok()?;if bytes.len()>16_384{return None;}serde_json::from_slice::<Policy>(&bytes).ok()})
        .and_then(|p|p.validated().ok()).unwrap_or_default();
    if let Ok(mut state)=app.state::<State>().0.lock(){state.policy=policy;}
}
pub fn policy(app:&AppHandle)->Policy{
    app.state::<State>().0.lock().map(|s|s.policy.clone()).unwrap_or_default()
}
pub fn settings(app:&AppHandle)->Result<Value,String>{
    let state=app.state::<State>();
    let s=state.0.lock().map_err(|e|e.to_string())?;
    Ok(json!({"policy":s.policy,"blocked":s.blocked,"nativeUserGesture":cfg!(windows)}))
}
pub fn set_settings(app:&AppHandle,raw:Value)->Result<Value,String>{
    let p=serde_json::from_value::<Policy>(raw).map_err(|_|"Invalid popup blocker settings")?.validated()?;
    let path=file(app)?;
    if let Some(parent)=path.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;}
    let temp=path.with_extension("tmp");
    let bytes=serde_json::to_vec(&p).map_err(|e|e.to_string())?;
    let state=app.state::<State>();
    {
        let mut s=state.0.lock().map_err(|e|e.to_string())?;
        std::fs::write(&temp,bytes).map_err(|e|e.to_string())?;
        if std::fs::rename(&temp,&path).is_err(){
            std::fs::copy(&temp,&path).map_err(|e|e.to_string())?;
            let _=std::fs::remove_file(&temp);
        }
        s.policy=p.clone();
    }
    // The native gate reads the saved preference on EVERY request. The optional
    // cosmetic video control guard is updated without reloading any live page.
    for (label,view) in app.webviews(){
        if !label.starts_with("tab-"){continue;}
        if let Ok(url)=view.url(){apply_overlay(&view,&p,url.as_str());}
    }
    settings(app)
}
pub fn note_blocked(app:&AppHandle,private:bool){
    // No destinations, source URLs, browsing history, or private activity are
    // recorded. The regular-session-only aggregate resets on restart.
    if !private {
        if let Ok(mut s)=app.state::<State>().0.lock(){s.blocked=s.blocked.saturating_add(1);}
    }
}
pub fn apply_overlay(view:&tauri::Webview,p:&Policy,opener:&str){
    let _=view.eval(&format!("window.__minternetPopupOverlayGuard?.({});",p.overlay_enabled(opener)));
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum IntentKind { Link,Auth,OpenControl }
impl IntentKind {
    fn parse(s:&str)->Option<Self>{match s{"link"=>Some(Self::Link),"auth"=>Some(Self::Auth),"open"=>Some(Self::OpenControl),_=>None}}
}
#[derive(Clone)]
struct Intent { target:String,kind:IntentKind,at:Instant }
#[derive(Clone)]
struct NativeEvent { target:String,initiated:bool,at:Instant }
pub struct Gate {
    nonce:String,
    intent:Option<Intent>,
    native_events:VecDeque<NativeEvent>,
    // Keep a small consumed-proof cache to prevent two immediate requests from
    // replaying the same evidence. Only the first approved intent is used.
    proofs:VecDeque<(String,Instant)>,
    install_warning_at:Option<Instant>,
}
pub type ViewGate=Arc<Mutex<Gate>>;
const LEASE:Duration=Duration::from_secs(2);
const NATIVE_LEASE:Duration=Duration::from_secs(2);
const MAX_TARGET:usize=16_384;
const SIGNAL_HOST:&str="minternet-popup-intent.invalid";
pub fn is_signal(url:&Url)->bool{url.host_str()==Some(SIGNAL_HOST)}
fn target_key(s:&str)->Option<String>{
    if s.len()>MAX_TARGET{return None;}
    let u=Url::parse(s).ok()?;
    if u.as_str()=="about:blank"{return Some(u.to_string());}
    if !matches!(u.scheme(),"http"|"https")||u.host_str().is_none()||
        !u.username().is_empty()||u.password().is_some()||is_signal(&u){return None;}
    Some(u.to_string())
}
// Bounded disposable-fixture diagnostics. Only known test destinations
// receive labels; never write real URLs, nonce/proof values or page data.
fn smoke_label(target:&str)->Option<&'static str>{
    let url=Url::parse(target).ok()?;
    match (url.scheme(),url.host_str(),url.path(),url.query()) {
        ("about",None,"blank",None)=>Some("auth-blank"),
        ("https",Some("minternet-blocked-probe.invalid"),"/automatic",None)=>Some("timer"),
        ("https",Some("minternet-blocked-probe.invalid"),"/media",None)=>Some("media"),
        ("https",Some("example.com"),"/",Some("minternet-popup-proof=1"))=>Some("link"),
        _=>None
    }
}
fn smoke_active()->bool{
    static ACTIVE:std::sync::OnceLock<bool>=std::sync::OnceLock::new();
    *ACTIVE.get_or_init(||std::env::args().any(|a|a=="--minternet-auth-popup-smoke"))
}
fn smoke_trace(label:&str,stage:&str){
    if !smoke_active(){return;}
    use std::io::Write;
    let path=std::env::temp_dir().join(format!("minternet-popup-{}-trace.log",std::process::id()));
    if std::fs::metadata(&path).ok().is_some_and(|m|m.len()>=3800){return;}
    if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open(path){
        let _=writeln!(f,"{label}: {stage}");
    }
}
fn smoke_target(target:&str,stage:&str){
    if smoke_active(){
        if let Some(label)=smoke_label(target){smoke_trace(label,stage);}
    }
}
impl Gate {
    fn new(nonce:String)->Self{Self{nonce,intent:None,native_events:VecDeque::new(),proofs:VecDeque::new(),install_warning_at:None}}
    fn record_native(&mut self,target:&str,initiated:bool,now:Instant){
        self.native_events.retain(|v|now.saturating_duration_since(v.at)<=NATIVE_LEASE);
        while self.native_events.len()>=32{self.native_events.pop_front();}
        if let Some(target)=target_key(target){self.native_events.push_back(NativeEvent{target,initiated,at:now});}
    }
    fn take_native(&mut self,target:&str,now:Instant)->Option<bool>{
        self.native_events.retain(|v|now.saturating_duration_since(v.at)<=NATIVE_LEASE);
        let target=target_key(target)?;
        let index=self.native_events.iter().position(|v|v.target==target)?;
        self.native_events.remove(index).map(|v|v.initiated)
    }
    fn receive(&mut self,nonce:&str,target:&str,kind:&str,proof:&str,now:Instant)->bool{
        if nonce!=self.nonce||proof.len()!=32||!proof.bytes().all(|b|b.is_ascii_hexdigit()){return false;}
        self.proofs.retain(|(_,at)|now.saturating_duration_since(*at)<=LEASE);
        if self.proofs.iter().any(|(p,_)|p==proof)||self.proofs.len()>=32{return false;}
        let Some(target)=target_key(target)else{return false;};
        let Some(kind)=IntentKind::parse(kind)else{return false;};
        self.proofs.push_back((proof.to_string(),now));
        self.intent=Some(Intent{target,kind,at:now});
        true
    }
    fn route(&mut self,p:&Policy,opener:&str,target:&Url,auth_candidate:bool,now:Instant)->bool{
        let Some(key)=target_key(target.as_str())else{return false;};
        let native=self.take_native(target.as_str(),now);
        if self.intent.as_ref().is_some_and(|i|now.saturating_duration_since(i.at)>LEASE){self.intent=None;}
        let intent=if self.intent.as_ref().is_some_and(|i|i.target==key){self.intent.take()}else{None};
        let intentional=intent.is_some_and(|intent|match intent.kind{
            IntentKind::Link=>target.as_str()!="about:blank",
            IntentKind::Auth=>auth_candidate,
            IntentKind::OpenControl=>target.as_str()!="about:blank"&&!auth_candidate,
        });
        let mode=p.mode_for(opener);
        let allowed=match mode {
            Mode::Off=>true,
            // Native WebView2 metadata is authoritative for accidental/no-
            // gesture popups. Explicit nonce-bound intent covers cross-platform
            // WebViews, keyboard links and OAuth bootstrap windows.
            Mode::Standard=>native==Some(true)||intentional,
            Mode::Strong=>intentional,
        };
        if smoke_active(){
            smoke_target(target.as_str(),&format!("route {mode:?}: native={native:?} intentional={intentional} auth={auth_candidate} allow={allowed}"));
        }
        allowed
    }
}
pub fn new_gate()->ViewGate{
    let mut bytes=[0u8;32];OsRng.fill_bytes(&mut bytes);
    let nonce=bytes.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
    Arc::new(Mutex::new(Gate::new(nonce)))
}
pub fn init_script(gate:&ViewGate)->String{
    let nonce=gate.lock().map(|g|g.nonce.clone()).unwrap_or_default();
    include_str!("../../../../ui/site-popup-blocker.js")
        .replace("__MINTERNET_POPUP_NONCE__",&nonce)
        .replace("__MINTERNET_POPUP_SMOKE_TRACE__",if smoke_active(){"enabled"}else{"disabled"})
}
// Only a fixed notification from the installed document guard is accepted.
pub fn receive_install_warning(gate:&ViewGate,url:&Url)->bool{
    if !is_signal(url)||url.scheme()!="https"||url.path()!="/browser-install-warning"||
        url.username()!=""||url.password().is_some()||url.port().is_some()||url.fragment().is_some()||
        url.as_str().len()>160{return false;}
    let mut fields=url.query_pairs();
    let Some((key,value))=fields.next()else{return false;};
    if key!="n"||fields.next().is_some(){return false;}
    let Ok(mut g)=gate.lock()else{return false;};
    if value.as_ref()!=g.nonce.as_str(){return false;}
    let now=Instant::now();
    if g.install_warning_at.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(5)){return false;}
    g.install_warning_at=Some(now);
    true
}
pub fn receive_signal(gate:&ViewGate,url:&Url){
    if !is_signal(url)||url.scheme()!="https"||url.path()!="/permit"||url.as_str().len()>MAX_TARGET*3{return;}
    let fields=url.query_pairs().collect::<std::collections::HashMap<_,_>>();
    if let (Some(nonce),Some(target),Some(kind),Some(proof))=(fields.get("n"),fields.get("t"),fields.get("k"),fields.get("p")){
        if let Ok(mut g)=gate.lock(){
            let now=Instant::now();let _=g.take_native(url.as_str(),now);
            let accepted=g.receive(nonce,target,kind,proof,now);
            smoke_target(target,if accepted{"reserved intent accepted"}else{"reserved intent rejected"});
        }
    }
}
pub fn clear(gate:&ViewGate){
    if let Ok(mut g)=gate.lock(){
        if let Some(intent)=g.intent.as_ref(){smoke_target(&intent.target,"intent cleared by navigation");}
        g.intent=None;g.native_events.clear();g.proofs.clear();
    }
}
pub fn allow(gate:&ViewGate,policy:&Policy,opener:&str,target:&Url,auth_candidate:bool)->bool{
    gate.lock().map(|mut g|g.route(policy,opener,target,auth_candidate,Instant::now())).unwrap_or(false)
}

// WebView2 wraps a posted string in JSON quotes in WebMessageAsJson.
// Wry's earlier IPC listener uses TryGetWebMessageAsString, so require that
// exact representation. The dedicated non-JSON prefix prevents the message
// being confused with a general Tauri command. Accept only the exact scheme
// and shape below, not unprefixed, recursive, object or command envelopes.
fn decode_web_message(body:&str)->Option<Value>{
    if body.len()>MAX_TARGET*3+2048{return None;}
    let wire=serde_json::from_str::<String>(body).ok()?;
    let (payload,intent)=if let Some(p)=wire.strip_prefix("minternet-popup-intent-v1:"){(p,true)}
        else if let Some(p)=wire.strip_prefix("minternet-popup-trace-v1:"){(p,false)}
        else{return None;};
    let value:Value=serde_json::from_str(payload).ok()?;
    let object=value.as_object()?;
    if intent{
        if object.len()!=5||value.get("minternetPopupIntent").and_then(Value::as_u64)!=Some(1)||
            !["n","t","k","p"].iter().all(|key|value.get(*key).and_then(Value::as_str).is_some()){return None;}
    }else if object.len()!=2||value.get("minternetPopupTrace").and_then(Value::as_u64)!=Some(1)||
        value.get("stage").and_then(Value::as_str).is_none(){return None;}
    Some(value)
}
#[cfg(windows)]
pub fn attach(view:&tauri::Webview,gate:ViewGate){
    use windows::core::{PWSTR,BOOL};
    use webview2_com::{NewWindowRequestedEventHandler,WebMessageReceivedEventHandler};
    // Wry's registered handler takes a deferral and dispatches its decision
    // after the COM callback. Capture the native IsUserInitiated value here,
    // with the exact URI, before that separate decision. Do not alter Handled
    // or perform browser actions in this read-only callback.
    let other=gate.clone();
    let _=view.with_webview(move|native|{
        let Ok(core)=(unsafe{native.controller().CoreWebView2()})else{return;};
        let new_window=NewWindowRequestedEventHandler::create(Box::new(move|_,args|{
            let Some(args)=args else{return Ok(());};
            let mut raw=PWSTR::null();let mut initiated=BOOL::default();
            if unsafe{args.Uri(&mut raw)}.is_err(){return Ok(());}
            let target=unsafe{raw.to_string().unwrap_or_default()};
            if !raw.is_null(){unsafe{windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));}}
            if !is_reserved_signal(&target)&&target.len()<=MAX_TARGET&&unsafe{args.IsUserInitiated(&mut initiated)}.is_ok(){
                smoke_target(&target,if initiated.as_bool(){"native user gesture"}else{"native no gesture"});
                if let Ok(mut g)=gate.lock(){g.record_native(&target,initiated.as_bool(),Instant::now());}
            }
            Ok(())
        }));
        let mut token=0i64;
        let attached=unsafe{core.add_NewWindowRequested(&new_window,&mut token)}.is_ok();
        smoke_trace("attach",if attached{"native event registered"}else{"native event registration failed"});
        let message=WebMessageReceivedEventHandler::create(Box::new(move|_,args|{
            let Some(args)=args else{return Ok(());};
            let mut raw=PWSTR::null();
            if unsafe{args.WebMessageAsJson(&mut raw)}.is_err(){return Ok(());}
            let body=unsafe{raw.to_string().unwrap_or_default()};
            if !raw.is_null(){unsafe{windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));}}
            let Some(value)=decode_web_message(&body)else{return Ok(());};
            if smoke_active()&&value.get("minternetPopupTrace").and_then(Value::as_u64)==Some(1){
                if let Some(stage)=value.get("stage").and_then(Value::as_str){
                    if matches!(stage,"trusted-capture"|"trusted-capture-not-focused"|"link-classified"|
                        "auth-classified"|"open-classified"|"wrapper-auth-with-gesture"|"wrapper-auth-no-gesture"|
                        "sent-string"|"string-send-error"){
                        smoke_trace("document",stage);
                    }
                }
                return Ok(());
            }
            if value.get("minternetPopupIntent").and_then(Value::as_u64)!=Some(1){return Ok(());}
            let (Some(n),Some(t),Some(k),Some(p))=(value["n"].as_str(),value["t"].as_str(),value["k"].as_str(),value["p"].as_str())else{return Ok(());};
            if let Ok(mut g)=other.lock(){
                let accepted=g.receive(n,t,k,p,Instant::now());
                smoke_target(t,if accepted{"web message intent accepted"}else{"web message intent rejected"});
            }
            Ok(())
        }));
        let mut message_token=0i64;
        let attached=unsafe{core.add_WebMessageReceived(&message,&mut message_token)}.is_ok();
        smoke_trace("attach",if attached{"web message registered"}else{"web message registration failed"});
    });
}
#[cfg(windows)]
fn is_reserved_signal(target:&str)->bool{Url::parse(target).ok().is_some_and(|u|is_signal(&u))}
#[cfg(not(windows))]
pub fn attach(_view:&tauri::Webview,_gate:ViewGate){}

#[cfg(test)]
mod tests {
    use super::*;
    fn url(s:&str)->Url{Url::parse(s).unwrap()}
    const NONCE:&str="n";
    const PROOF:&str="0123456789abcdef0123456789abcdef";
    #[test] fn wry_shared_event_decodes_only_versioned_exact_string(){
        let object=json!({"minternetPopupIntent":1,"t":"https://example.com/","n":"test","k":"link","p":"proof"});
        let envelope=|value:&Value|serde_json::to_string(&format!("minternet-popup-intent-v1:{value}")).unwrap();
        let wire=envelope(&object);
        assert_eq!(decode_web_message(&wire),Some(object.clone()));
        assert!(decode_web_message(&object.to_string()).is_none());
        assert!(decode_web_message(&serde_json::to_string(&object.to_string()).unwrap()).is_none());
        assert!(decode_web_message(&serde_json::to_string(&wire).unwrap()).is_none());
        let mut wrong=object.clone();wrong["n"]=json!(5);
        assert!(decode_web_message(&envelope(&wrong)).is_none());
        let mut command=object;command["cmd"]=json!("browser_action");
        assert!(decode_web_message(&envelope(&command)).is_none());
        assert!(decode_web_message("null").is_none());
    }
    #[test] fn install_warning_is_exact_and_rate_limited(){
        let gate=Arc::new(Mutex::new(Gate::new(NONCE.into())));
        let base="https://minternet-popup-intent.invalid/browser-install-warning";
        for target in [format!("{base}?n=wrong"),format!("{base}?n=n&text=spoof"),format!("{base}?n=n&n=n"),format!("{base}?n=n#fragment"),"https://elsewhere.example/browser-install-warning?n=n".into()] {
            assert!(!receive_install_warning(&gate,&url(&target)));
        }
        assert!(receive_install_warning(&gate,&url(&format!("{base}?n=n"))));
        assert!(!receive_install_warning(&gate,&url(&format!("{base}?n=n"))));
    }
    #[test] fn spontaneous_and_click_triggered_unrelated_popups_are_denied(){
        let p=Policy::default();let mut g=Gate::new(NONCE.into());let now=Instant::now();
        let advertised=url("https://ad.example/");
        assert!(!g.route(&p,"https://video.example/",&advertised,false,now));
        g.record_native(advertised.as_str(),true,now);
        assert!(!g.route(&p,"https://video.example/",&advertised,false,now));
        assert!(!g.receive("wrong",advertised.as_str(),"link",PROOF,now));
    }
    #[test] fn exact_link_once_oauth_bootstrap_and_wrong_destination(){
        let p=Policy::default();let mut g=Gate::new(NONCE.into());let now=Instant::now();
        let dest=url("https://somewhere.example/read");
        assert!(g.receive(NONCE,dest.as_str(),"link",PROOF,now));
        assert!(!g.route(&p,"https://news.example/",&url("https://unrelated.example/"),false,now));
        assert!(g.route(&p,"https://news.example/",&dest,false,now));
        assert!(!g.route(&p,"https://news.example/",&dest,false,now));
        assert!(!g.receive(NONCE,dest.as_str(),"link",PROOF,now));
        assert!(g.receive(NONCE,"about:blank","auth","0123456789abcdef0123456789abcdea",now));
        assert!(g.route(&p,"https://example.com/login",&url("about:blank"),true,now));
        assert!(!g.route(&p,"https://example.com/login",&url("about:blank"),true,now));
    }
    #[test] fn expired_proofs_and_exact_exceptions_are_safe(){
        let mut p=Policy::default();let mut g=Gate::new(NONCE.into());let now=Instant::now();
        let dest=url("https://somewhere.example/");
        assert!(g.receive(NONCE,dest.as_str(),"open",PROOF,now));
        assert!(!g.route(&p,"https://example.com/",&dest,false,now+Duration::from_secs(3)));
        p.allowed_hosts=vec!["example.com".into()];let p=p.validated().unwrap();
        assert!(g.route(&p,"https://example.com/",&dest,false,now));
        assert!(!g.route(&p,"https://example.com.evil.test/",&dest,false,now));
        assert!(!g.route(&p,"https://sub.example.com/",&dest,false,now));
        assert!(!g.route(&p,"https://example.com/",&url("javascript:alert(1)"),false,now));
    }
    #[test] fn standard_requires_native_activation_or_deliberate_intent(){
        let p=Policy{mode:Mode::Standard,..Default::default()};let mut g=Gate::new(NONCE.into());let now=Instant::now();
        let dest=url("https://somewhere.example/");
        g.record_native(dest.as_str(),false,now);
        assert!(!g.route(&p,"https://example.com/",&dest,false,now));
        g.record_native(dest.as_str(),true,now);
        assert!(g.route(&p,"https://example.com/",&dest,false,now));
        assert!(!g.route(&p,"https://example.com/",&dest,false,now));
        assert!(g.receive(NONCE,dest.as_str(),"link",PROOF,now));
        assert!(g.route(&p,"https://example.com/",&dest,false,now));
    }
}
