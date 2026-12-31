//! Opt-in native outbound device client. No inbound socket, monitor of other
//! processes, remote eval, or endpoint selected by a webpage/provider. The
//! relay endpoint must be fixed by the approved build configuration.
use crate::{agent_control,agent_gate::Operation,agent_device_protocol::{valid_token,Decision,Job,Kind,Pending,Poll}};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{io::Read,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};
use tauri::{AppHandle,Emitter,Manager};
use zeroize::Zeroizing;
#[allow(unexpected_cfgs)]
#[cfg(feature="muse-enrollment-lab")]
#[path="muse_enrollment.rs"]
mod muse_enrollment;

#[derive(Default)]
pub struct State(Mutex<DeviceState>);
#[derive(Default)]
struct DeviceState {worker:Option<Arc<Worker>>,pending:Option<Pending>,saved:Option<bool>,notice:Option<String>,#[allow(unexpected_cfgs)] #[cfg(feature="muse-enrollment-lab")] enrollment:muse_enrollment::Enrollment}
struct Worker {stop:AtomicBool,online:AtomicBool}
#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Start {mode:String,device_key:Option<String>,#[serde(default)] remember:bool}
#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Decide {nonce:String,approve:bool}
struct Relay {
    origin:String,
    token:Zeroizing<String>,
    agent:ureq::Agent,
    lease:Mutex<Option<String>>,
}
impl Relay {
    fn new(token:Zeroizing<String>)->Result<Self,String>{
        if !valid_token(&token){return Err("Invalid device pairing key".into());}
        let origin=option_env!("MINTERNET_AGENT_RELAY_ORIGIN").ok_or("No approved private relay configured in this build")?;
        let parsed=tauri::Url::parse(origin).map_err(|_|"Invalid approved relay")?;
        if parsed.scheme()!="https"||parsed.origin().ascii_serialization()!=origin||
            !parsed.username().is_empty()||parsed.password().is_some()||parsed.query().is_some()||parsed.fragment().is_some(){
            return Err("Approved relay must be one exact HTTPS origin".into());
        }
        let host=parsed.host_str().ok_or("Invalid approved relay")?;
        if !crate::agent_gate::eligible_https(parsed.scheme(),host,false){return Err("Invalid approved relay origin".into());}
        let agent=ureq::AgentBuilder::new().redirects(0).timeout_connect(Duration::from_secs(2))
            .timeout_read(Duration::from_secs(3)).timeout_write(Duration::from_secs(3)).build();
        Ok(Self{origin:origin.into(),token,agent,lease:Mutex::new(None)})
    }
}
// The only production implementation is Relay::new, which fixes one
// approved HTTPS origin. The standalone qualification host can inject its
// own authenticated loopback TLS transport without adding a product command.
pub(crate) trait DeviceTransport:Send+Sync{
    fn arm(&self)->Result<(),String>{Ok(())}
    fn post(&self,path:&'static str,body:Value)->Result<Value,String>;
}
impl DeviceTransport for Relay{
    fn arm(&self)->Result<(),String>{
        let r=post_device_json(&self.agent,&self.origin,&self.token,"/v1/device/arm",json!({}))?;
        let lease=r.get("leaseId").and_then(Value::as_str).filter(|k|valid_token(k)).ok_or("Private relay did not provide a fresh lease")?.to_owned();
        *self.lease.lock().map_err(|_|"Private relay unavailable")?=Some(lease);
        Ok(())
    }
    fn post(&self,path:&'static str,mut body:Value)->Result<Value,String>{
        let lease=self.lease.lock().map_err(|_|"Private relay unavailable")?.clone().ok_or("No active device lease")?;
        let object=body.as_object_mut().ok_or("Invalid device request")?;
        if object.contains_key("leaseId"){return Err("Unexpected device lease".into());}
        object.insert("leaseId".into(),json!(lease));
        let result=post_device_json(&self.agent,&self.origin,&self.token,path,body);
        if path=="/v1/device/revoke"{if let Ok(mut state)=self.lease.lock(){*state=None;}}
        result
    }
}
// Only the standalone qualification crate defines this feature. Product
// builds cannot select it, and the trusted chrome has no route to it.
#[allow(unexpected_cfgs)]
#[cfg(feature="qualification-fixture")]
pub(crate) fn fixture_lease_transport(origin:String,token:Zeroizing<String>,agent:ureq::Agent)->Result<Box<dyn DeviceTransport>,String>{
    if std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()!=Some("github-hosted"){return Err("Hosted qualification only".into());}
    let parsed:tauri::Url=origin.parse().map_err(|_|"Invalid fixture origin")?;
    if parsed.scheme()!="https"||parsed.host_str()!=Some("127.0.0.1")||parsed.port().is_none()||parsed.origin().ascii_serialization()!=origin||!valid_token(&token){
        return Err("Invalid fixture transport".into());
    }
    Ok(Box::new(Relay{origin,token,agent,lease:Mutex::new(None)}))
}
pub(crate) fn post_device_json(agent:&ureq::Agent,origin:&str,token:&str,path:&'static str,body:Value)->Result<Value,String>{
    if !matches!(path,"/v1/device/arm"|"/v1/device/poll"|"/v1/device/result"|"/v1/device/outcome"|"/v1/device/revoke")||!valid_token(token){
        return Err("Invalid relay action".into());
    }
    let authorization=Zeroizing::new(format!("Bearer {token}"));
    let result=agent.post(&format!("{origin}{path}")).set("Authorization",authorization.as_str())
        .set("Content-Type","application/json").send_json(body).map_err(|_|"Private relay did not confirm request")?;
    let mut bytes=Vec::new();result.into_reader().take(64*1024+1).read_to_end(&mut bytes).map_err(|_|"Invalid private relay response")?;
    if bytes.len()>64*1024{return Err("Private relay response too large".into());}
    serde_json::from_slice(&bytes).map_err(|_|"Invalid private relay response".into())
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct SavedDevice {origin:String,device_key:String}
fn saved_key(origin:&str)->Result<Option<Zeroizing<String>>,String>{
    let Some(raw)=crate::device_secrets::read("agent-relay")? else{return Ok(None);};
    let raw=Zeroizing::new(raw);
    let saved:SavedDevice=serde_json::from_str(&raw).map_err(|_|"Stored private device key is invalid")?;
    let key=Zeroizing::new(saved.device_key);
    if saved.origin!=origin||!valid_token(&key){return Ok(None);}
    Ok(Some(key))
}
fn remember_key(origin:&str,key:&str)->Result<(),String>{
    let document=Zeroizing::new(json!({"origin":origin,"deviceKey":key}).to_string());
    crate::device_secrets::write("agent-relay",&document)
}
fn emit_status(app:&AppHandle){let _=app.emit_to("chrome","minternet:agent-device-state",json!({"changed":true}));}
fn live(app:&AppHandle,worker:&Worker,key:&str)->bool{
    !worker.stop.load(Ordering::Acquire)&&agent_control::validate_session(app,key).is_ok()
}
fn finish(app:&AppHandle,worker:&Arc<Worker>,relay:&dyn DeviceTransport){
    agent_control::revoke(app);
    let _=relay.post("/v1/device/revoke",json!({}));
    if let Ok(mut state)=app.state::<State>().0.lock(){
        if state.worker.as_ref().is_some_and(|active|Arc::ptr_eq(active,worker)){
            state.worker=None;state.pending=None;
        }
    }
    emit_status(app);
}
fn result(relay:&dyn DeviceTransport,id:&str,value:Result<Value,String>)->Result<(),String>{
    let body=match value{Ok(v)=>json!({"id":id,"ok":true,"result":v}),Err(_)=>json!({"id":id,"ok":false})};
    let response=relay.post("/v1/device/result",body)?;
    if response.get("ok").and_then(Value::as_bool)!=Some(true){return Err("Device result was not accepted".into());}
    Ok(())
}
fn run_job(app:&AppHandle,worker:&Arc<Worker>,key:&str,relay:&dyn DeviceTransport,job:Job)->Result<(),String>{
    if !live(app,worker,key)||!job.valid()||job.ttl_ms<1500{return Err("Invalid or expired device request".into());}
    match job.kind {
        Kind::Execute=>{
            // Only inspect and scroll pass Job::valid in this branch.
            let value=agent_control::action(app,"agent-control-execute",json!({"key":key,"operation":job.operation}));
            if !live(app,worker,key){return Err("Local grant revoked".into());}
            result(relay,&job.id,value)
        }
        Kind::OwnerApproval=>{
            let descriptor=agent_control::preview_approval(app,key,&job.operation);
            let id=job.id.clone();
            let Ok(descriptor)=descriptor else{return result(relay,&id,Ok(json!({"accepted":false})));};
            let pending=Pending::from_job(job,descriptor,Instant::now())?;
            let request_id=pending.request_id.clone();
            let nonce=pending.local_nonce.clone();
            {
                let state=app.state::<State>();let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
                if s.pending.is_some(){return Err("Another local approval is pending".into());}
                s.pending=Some(pending);
            }
            // Acknowledge the *request*, not the action. The remote service
            // cannot mint local approval and cannot confirm its own outcome.
            result(relay,&id,Ok(json!({"accepted":true})))?;
            emit_status(app);
            let outcome=loop{
                if !live(app,worker,key){break "revoked";}
                let ready={
                    let state=app.state::<State>();let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
                    match s.pending.as_ref(){
                        Some(p) if p.local_nonce==nonce=>if let Some(d)=p.outcome(Instant::now()){
                            s.pending.take().map(|p|(d,p))
                        }else{None},
                        _=>break "revoked",
                    }
                };
                let Some((decision,pending))=ready else{std::thread::sleep(Duration::from_millis(100));continue;};
                if decision==Decision::Deny{break "denied";}
                if pending.expires.saturating_duration_since(Instant::now())<Duration::from_secs(2){break "denied";}
                if !live(app,worker,key)||agent_control::preview_approval(app,key,&pending.operation).ok().as_ref()!=Some(&pending.descriptor){break "revoked";}
                let approved=agent_control::action(app,"agent-control-approve",json!({"key":key,"operation":pending.operation}));
                let Ok(approved)=approved else{break "failed";};
                let Some(approval)=approved.get("approval").and_then(Value::as_str)else{break "failed";};
                let executed=agent_control::action(app,"agent-control-execute",json!({"key":key,"operation":pending.operation,"approval":approval}));
                if executed.is_ok(){break "completed";}else{break "failed";}
            };
            if let Ok(mut s)=app.state::<State>().0.lock(){s.pending=None;}
            emit_status(app);
            let response=relay.post("/v1/device/outcome",json!({"requestId":request_id,"status":outcome}))?;
            if response.get("ok").and_then(Value::as_bool)!=Some(true){return Err("Device outcome was not accepted".into());}
            if outcome=="revoked"{return Err("Local grant revoked".into());}
            Ok(())
        }
    }
}
fn run(app:AppHandle,worker:Arc<Worker>,key:Zeroizing<String>,relay:Box<dyn DeviceTransport>,remember:Option<Zeroizing<String>>){
    if !live(&app,&worker,&key)||relay.arm().is_err(){finish(&app,&worker,relay.as_ref());return;}
    if let Some(device_key)=remember{
        // Serialize the optional credential write with Forget/Stop. A
        // delayed network response cannot resurrect a forgotten key.
        if let Ok(mut state)=app.state::<State>().0.lock(){
            if state.worker.as_ref().is_some_and(|w|Arc::ptr_eq(w,&worker))&&live(&app,&worker,&key){
                let saved=option_env!("MINTERNET_AGENT_RELAY_ORIGIN").is_some_and(|origin|remember_key(origin,&device_key).is_ok());
                state.saved=Some(saved);if !saved{state.notice=Some("Could not securely remember the device key".into());}
            }
        }
    }
    while live(&app,&worker,&key){
        let response=relay.post("/v1/device/poll",json!({}));
        let Ok(response)=response else{break;};
        let Ok(poll)=serde_json::from_value::<Poll>(response)else{break;};
        if !worker.online.swap(true,Ordering::AcqRel){emit_status(&app);}
        if let Some(job)=poll.request{
            if run_job(&app,&worker,&key,relay.as_ref(),job).is_err(){break;}
        }else{
            std::thread::sleep(Duration::from_millis(700));
        }
    }
    finish(&app,&worker,relay.as_ref());
}
// Internal native boundary, not an IPC command. The only product route
// constructs a fixed-origin Relay above; the fixture passes a pinned,
// disposable HTTPS testing transport.
pub(crate) fn start_with_transport(app:&AppHandle,mode:&str,relay:Box<dyn DeviceTransport>)->Result<(),String>{
    start_session(app,mode,relay,None)
}
fn start_session(app:&AppHandle,mode:&str,relay:Box<dyn DeviceTransport>,remember:Option<Zeroizing<String>>)->Result<(),String>{
    let state=app.state::<State>();
    let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
    if s.worker.is_some(){return Err("Previous device connection is still finishing".into());}
    let grant=agent_control::action(app,"agent-control-grant",json!({"mode":mode}))?;
    let key=Zeroizing::new(grant.get("key").and_then(Value::as_str).ok_or("Missing local grant")?.to_owned());
    let worker=Arc::new(Worker{stop:AtomicBool::new(false),online:AtomicBool::new(false)});
    s.worker=Some(worker.clone());s.pending=None;s.notice=None;drop(s);
    let app2=app.clone();std::thread::spawn(move||run(app2,worker,key,relay,remember));
    Ok(())
}
pub fn running(app:&AppHandle)->bool{app.state::<State>().0.lock().map(|s|s.worker.is_some()).unwrap_or(true)}
pub fn action(app:&AppHandle,name:&str,value:Value)->Result<Value,String>{
    let state=app.state::<State>();
    match name{
        "agent-device-status"=>{
            let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
            let configured=option_env!("MINTERNET_AGENT_RELAY_ORIGIN");
            #[allow(unexpected_cfgs)]
            let enrollment_available=cfg!(feature="muse-enrollment-lab");
            #[allow(unexpected_cfgs)]
            #[cfg(feature="muse-enrollment-lab")]
            let enrollment_available=enrollment_available&&muse_enrollment::available();
            if s.saved.is_none(){s.saved=Some(configured.is_some_and(|origin|saved_key(origin).ok().flatten().is_some()));}
            let pending=s.pending.as_ref().filter(|p|p.outcome(Instant::now()).is_none()).map(|p|{
                let text=match &p.operation{Operation::Type{text,..}=>Some(text.as_str()),_=>None};
                json!({"nonce":p.local_nonce,"role":p.descriptor.role,"label":p.descriptor.name,"operation":if text.is_some(){"type"}else{"click"},"text":text})
            });
            let scope=agent_control::current_target(app).ok().and_then(|t|tauri::Url::parse(&t.url).ok()).map(|u|u.origin().ascii_serialization());
            return Ok(json!({"scope":scope,"configured":configured.is_some(),"enrollmentAvailable":enrollment_available,"hasSavedKey":s.saved.unwrap_or(false),"notice":s.notice,"active":s.worker.is_some(),"connected":s.worker.as_ref().is_some_and(|w|w.online.load(Ordering::Acquire)),"pending":pending}));
        }
        #[allow(unexpected_cfgs)]
        #[cfg(feature="muse-enrollment-lab")]
        "agent-device-enroll-begin"|"agent-device-enroll-status"|"agent-device-enroll-copy"|"agent-device-enroll-disconnect"=>{
            if !muse_enrollment::available(){return Err("Muse setup unavailable".into());}
            if !value.is_null(){return Err("Invalid setup command".into());}
            let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
            if s.worker.is_some(){return Err("Stop sharing before changing Muse connection".into());}
            let r=match name{
                "agent-device-enroll-begin"=>s.enrollment.begin(),
                "agent-device-enroll-status"=>s.enrollment.status(),
                "agent-device-enroll-copy"=>s.enrollment.copy(app),
                _=>s.enrollment.disconnect(),
            };
            s.saved=None;drop(s);emit_status(app);return r;
        }
        "agent-device-start"=>{
            let start:Start=serde_json::from_value(value).map_err(|_|"Invalid device configuration")?;
            let origin=option_env!("MINTERNET_AGENT_RELAY_ORIGIN").ok_or("No approved private relay configured in this build")?;
            #[allow(unexpected_cfgs)]
            #[cfg(feature="muse-enrollment-lab")]
            if muse_enrollment::available(){
                if start.device_key.as_ref().is_some_and(|v|!v.is_empty()){return Err("Use the local Muse setup instead".into());}
                let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
                let status=s.enrollment.status()?;
                if status["state"].as_str()!=Some("paired"){return Err("Complete the Muse connection first".into());}
            }
            let supplied=start.device_key.filter(|v|!v.is_empty()).map(Zeroizing::new);
            let save=start.remember&&supplied.is_some();
            let key=match supplied{Some(k)=>k,None=>saved_key(origin)?.ok_or("No saved device key for this relay")?};
            let remember=save.then(||Zeroizing::new(key.as_str().to_owned()));
            let relay=Relay::new(key)?;
            start_session(app,&start.mode,Box::new(relay),remember)?;
            return Ok(json!({"ok":true}));
        }
        "agent-device-stop"=>{
            // Revoke native access immediately, even if the network request
            // has not returned. The worker later invalidates the relay.
            agent_control::revoke(app);
            let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
            if let Some(worker)=&s.worker{worker.stop.store(true,Ordering::Release);}
            s.pending=None;drop(s);emit_status(app);return Ok(json!({"ok":true}));
        }
        "agent-device-forget"=>{
            // Only this named credential; never touch vault/bookmark records.
            agent_control::revoke(app);
            let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
            if let Some(worker)=&s.worker{worker.stop.store(true,Ordering::Release);}
            s.pending=None;crate::device_secrets::remove("agent-relay")?;s.saved=Some(false);drop(s);emit_status(app);
            return Ok(json!({"ok":true}));
        }
        "agent-device-decide"=>{
            let decision:Decide=serde_json::from_value(value).map_err(|_|"Invalid approval decision")?;
            let mut s=state.0.lock().map_err(|_|"Device unavailable")?;
            let pending=s.pending.as_mut().ok_or("Approval request no longer active")?;
            pending.decide(&decision.nonce,if decision.approve{Decision::Approve}else{Decision::Deny},Instant::now())?;
            return Ok(json!({"ok":true}));
        }
        _=>Err("Unknown local device command".into()),
    }
}
