//! Confluence permission-based screen access host (Windows only).
//!
//! When the user explicitly connects this device with their Somniel account, this module watches Supabase for Confluence screen
//! requests from friends who already hold access permissions
//! (app_confluence.screen_requests, created by the viewer's Access button).
//! For each request it captures the desktop with the on-demand FFmpeg
//! (DXGI ddagrab, gdigrab fallback) plus system audio (WASAPI loopback,
//! Opus), runs a WebRTC host peer, publishes the offer onto the request and
//! streams until the viewer disconnects or the request is cancelled.
//!
//! The host user never clicks anything per session: explicit device connection
//! and the friend's standing Confluence privileges are the consent.
//! No website can invoke this module; it is controlled only from the
//! trusted browser chrome (Settings -> Confluence screen access). The
//! Supabase refresh token is stored in Windows Credential Manager via
//! device_secrets, never in app JSON or localStorage.
use std::sync::Mutex;
use serde_json::{json,Value};
use tauri::{AppHandle,Manager,Emitter};

const SUPABASE_URL:&str="https://tbrqqjrzknhdnwcpkqro.supabase.co";
const ANON_KEY:&str="sb_publishable_BlALANbrrBPf_0IHiuL7HQ_55P6XiTS";
const SECRET_KIND:&str="screenaccess";
const LINK_KIND:&str="screenaccesslink";
const RELAY_KIND:&str="screenaccessrelay";

// Credentials are supplied only by the local device owner; no public relay
// passwords, cloud secrets, or guest-supplied endpoints are accepted.
fn parse_relay(value:&Value)->Result<(Vec<String>,String,String),String>{
    let raw=value.get("urls").and_then(Value::as_str).ok_or("Enter TURN server URLs")?;
    let urls:Vec<String>=raw.lines().map(str::trim).filter(|s|!s.is_empty()).map(str::to_owned).collect();
    if urls.is_empty()||urls.len()>4||urls.iter().any(|s|{
        let endpoint=s.strip_prefix("turn:").or_else(||s.strip_prefix("turns:"));
        endpoint.map(|e|e.is_empty()||e.len()>240||e.contains('@')||e.contains('/')||e.contains('#')||e.chars().any(char::is_whitespace)).unwrap_or(true)
    }){return Err("Enter 1–4 TURN or TURNS URLs, one per line, without embedded credentials".into());}
    let username=value.get("username").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=256).ok_or("Enter a TURN username")?.to_owned();
    let credential=value.get("credential").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=512).ok_or("Enter a TURN credential")?.to_owned();
    Ok((urls,username,credential))
}
fn relay_config()->Result<Option<(Vec<String>,String,String)>,String>{
    let Some(raw)=super::device_secrets::read(RELAY_KIND)? else{return Ok(None)};
    let value=serde_json::from_str::<Value>(&raw).map_err(|_|"Stored TURN configuration is invalid".to_owned())?;
    parse_relay(&value).map(Some)
}

#[derive(Default)]
struct Inner {
    enabled:bool,
    generation:u64,
    auth_generation:u64,
    link_pending:bool,
    account_id:String,
    ready:bool,
    email:String,
    status:String,
    hosting:bool,
    viewer:String,
    access_token:String,
    access_expires_at:u64,
}
#[derive(Default)]
pub struct ScreenAccessState(Mutex<Inner>,Mutex<()>);

fn now_secs()->u64{
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d|d.as_secs()).unwrap_or(0)
}
fn config_path(app:&AppHandle)->Result<std::path::PathBuf,String>{
    Ok(app.path().app_data_dir().map_err(|e|e.to_string())?
        .join("screen-access.v1.json"))
}
fn load_config(app:&AppHandle){
    let Ok(path)=config_path(app) else{return};
    let Ok(bytes)=std::fs::read(path) else{return};
    let Ok(value)=serde_json::from_slice::<Value>(&bytes) else{return};
    let state=app.state::<ScreenAccessState>();
    let locked=state.0.lock();
    if let Ok(mut inner)=locked{
        inner.account_id=value.get("accountId").and_then(Value::as_str).unwrap_or("").to_string();
        inner.enabled=stored_consent(&value)&&signed_in();
        inner.ready=false;
        inner.email=value.get("email").and_then(Value::as_str).unwrap_or("").to_string();
        if inner.status.is_empty(){inner.status="Ready".into();}
    }
}
fn stored_consent(value:&Value)->bool{
    value.get("consentVersion").and_then(Value::as_u64)==Some(3)&&value.get("enabled").and_then(Value::as_bool)==Some(true)&&value.get("accountId").and_then(Value::as_str).map(|s|!s.is_empty()).unwrap_or(false)
}
fn save_config(app:&AppHandle)->Result<(),String>{
    let state=app.state::<ScreenAccessState>();
    let inner=state.0.lock().map_err(|e|e.to_string())?;
    let (enabled,email,account_id)=(inner.enabled,inner.email.clone(),inner.account_id.clone());
    let path=config_path(app)?;
    if let Some(parent)=path.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;}
    let temporary=path.with_extension("tmp");
    std::fs::write(&temporary,serde_json::to_vec(&json!({"enabled":enabled,"email":email,"accountId":account_id,"consentVersion":3})).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    std::fs::rename(&temporary,&path).map_err(|e|e.to_string())
}
fn local_authorized(app:&AppHandle,generation:u64)->bool{
    let state=app.state::<ScreenAccessState>();
    let ok=state.0.lock().map(|s|s.enabled&&s.generation==generation&&!s.account_id.is_empty()).unwrap_or(false);
    ok
}
// The order supplied by signaling must not let malformed or revoked requests
// prevent another already-authorized friend from connecting.
fn pending_requests(rows:&Value)->impl Iterator<Item=(&str,&str,&str)> {
    rows.as_array().into_iter().flatten().filter_map(|r|{
        if r.get("incoming").and_then(Value::as_bool)!=Some(true)||r.get("has_offer").and_then(Value::as_bool)!=Some(false){return None;}
        let id=r.get("id").and_then(Value::as_str).filter(|s|!s.is_empty())?;
        let contact=r.get("contact_id").and_then(Value::as_str).filter(|s|!s.is_empty())?;
        let name=r.get("requester_name").and_then(Value::as_str).unwrap_or("A friend");
        Some((id,contact,name))
    })
}
fn has_grant(rows:&Value,contact:&str)->bool{
    rows.as_array().map(|rows|rows.iter().any(|r|r.get("id").and_then(Value::as_str)==Some(contact)&&r.get("state").and_then(Value::as_str)==Some("accepted")&&r.get("screen_access").and_then(Value::as_bool)==Some(true))).unwrap_or(false)
}
fn authorized_request(app:&AppHandle,generation:u64,id:&str,contact:&str)->Result<Value,String>{
    if !local_authorized(app,generation){return Err("Local hosting is disabled".into());}
    let contacts=read_rpc(app,generation,"confluence_contacts_v3",json!({}))?;
    if !has_grant(&contacts,contact){return Err("Access privilege revoked".into());}
    let rows=read_rpc(app,generation,"confluence_screen_request_read",json!({"p_id":id}))?;
    if !local_authorized(app,generation){return Err("Local hosting is disabled".into());}
    rows.as_array().and_then(|a|a.first().cloned()).ok_or("Connection ended or authorization expired".into())
}
fn signed_in()->bool{
    matches!(super::device_secrets::read(LINK_KIND),Ok(Some(_)))||matches!(super::device_secrets::read(SECRET_KIND),Ok(Some(_)))
}
fn snapshot(app:&AppHandle)->Value{
    let state=app.state::<ScreenAccessState>();
    let inner=state.0.lock().ok();
    let (enabled,email,status,hosting,viewer,ready)=match &inner{
        Some(g)=>(g.enabled,g.email.clone(),
            if g.status.is_empty(){"Ready".to_string()}else{g.status.clone()},
            g.hosting,g.viewer.clone(),g.ready),
        None=>(false,String::new(),"Unavailable".into(),false,String::new(),false),
    };
    json!({"enabled":enabled,"signedIn":signed_in(),"email":email,
        "status":status,"hosting":hosting,"viewer":viewer,"ready":ready,"linkPending":inner.as_ref().is_some_and(|g|g.link_pending),"relayConfigured":matches!(relay_config(),Ok(Some(_))),"supported":cfg!(windows)})
}
fn set_status(app:&AppHandle,status:&str,hosting:bool,viewer:&str){
    {
        let state=app.state::<ScreenAccessState>();
        let locked=state.0.lock();
        if let Ok(mut inner)=locked{
            inner.status=status.to_string();
            inner.hosting=hosting;
            inner.viewer=viewer.to_string();
        }
    }
    let _=app.emit_to("chrome","minternet:screen-access",snapshot(app));
}

fn session_status(app:&AppHandle,generation:u64,status:&str,hosting:bool,viewer:&str){
    {let state=app.state::<ScreenAccessState>();let Ok(mut inner)=state.0.lock() else{return};
     if inner.generation!=generation||!inner.enabled{return;}
     inner.status=status.to_string();inner.hosting=hosting;inner.viewer=viewer.to_string();}
    let _=app.emit_to("chrome","minternet:screen-access",snapshot(app));
}
fn update_ready(app:&AppHandle,generation:u64,ready:bool,message:&str){
    {let state=app.state::<ScreenAccessState>();let Ok(mut inner)=state.0.lock() else{return};
     if inner.generation!=generation||!inner.enabled{return;}
     inner.ready=ready;if !inner.hosting{inner.status=message.to_string();}}
    let _=app.emit_to("chrome","minternet:screen-access",snapshot(app));
}
fn auth_token_request(grant:&str,body:Value)->Result<Value,String>{
    let url=format!("{SUPABASE_URL}/auth/v1/token?grant_type={grant}");
    let response=ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(5)).build().post(&url)
        .set("apikey",ANON_KEY)
        .set("Content-Type","application/json")
        .send_json(body)
        .map_err(|e|match e{
            ureq::Error::Status(code,resp)=>{
                let text=resp.into_string().unwrap_or_default();
                format!("Sign-in failed ({code}): {}",text.chars().take(200).collect::<String>())
            },
            other=>format!("Sign-in failed: {other}"),
        })?;
    response.into_json::<Value>().map_err(|e|e.to_string())
}
fn token_account(payload:&Value)->Result<&str,String>{
    let user=payload.get("user").ok_or("Authentication response missing account")?;
    if user.get("is_anonymous").and_then(Value::as_bool)==Some(true){return Err("Anonymous hosting is not supported".into());}
    user.get("id").and_then(Value::as_str).filter(|s|!s.is_empty()).ok_or("Authentication response missing account identity".into())
}
fn store_tokens(app:&AppHandle,payload:&Value,auth_generation:u64,new_login:bool)->Result<String,String>{
    let id=token_account(payload)?;
    let refresh=payload.get("refresh_token").and_then(Value::as_str).ok_or("Authentication response missing refresh token")?;
    let access=payload.get("access_token").and_then(Value::as_str).filter(|s|!s.is_empty()).ok_or("Authentication response missing access token")?;
    let expires_in=payload.get("expires_in").and_then(Value::as_u64).unwrap_or(3600);
    let state=app.state::<ScreenAccessState>();
    let mut inner=state.0.lock().map_err(|e|e.to_string())?;
    if inner.auth_generation!=auth_generation{return Err("Authentication superseded by a local account change".into());}
    if !new_login&&!inner.account_id.is_empty()&&inner.account_id!=id{
        inner.enabled=false;inner.ready=false;inner.hosting=false;inner.viewer.clear();inner.generation=inner.generation.wrapping_add(1);
        return Err("Stored consent belongs to another account".into());
    }
    // Hold the same state lock used by sign-out while replacing credentials.
    super::device_secrets::write(SECRET_KIND,refresh)?;
    inner.account_id=id.to_string();
    inner.access_token=access.to_string();
    inner.access_expires_at=now_secs()+expires_in.saturating_sub(60);
    Ok(inner.access_token.clone())
}
fn access_token(app:&AppHandle)->Result<String,String>{
    // Supabase rotates refresh tokens. Never let two local callers exchange
    // the same refresh token concurrently.
    let state=app.state::<ScreenAccessState>();
    let _refresh_guard=state.1.lock().map_err(|_|"Host authentication lock unavailable".to_owned())?;
    let generation={
        let state=app.state::<ScreenAccessState>();
        let inner=state.0.lock().map_err(|e|e.to_string())?;
        if !inner.access_token.is_empty()&&inner.access_expires_at>now_secs(){return Ok(inner.access_token.clone());}
        inner.auth_generation
    };
    let refresh=super::device_secrets::read(SECRET_KIND)?.ok_or("Not signed in")?;
    let payload=auth_token_request("refresh_token",json!({"refresh_token":refresh}))?;
    store_tokens(app,&payload,generation,false)
}

// Refresh once on explicit authentication rejection, never on denied grants
// or ambiguous write/network failures. Only retry an idempotent read.
fn rejected_token(name:&str,error:&str)->bool{
    error.starts_with(&format!("{name} failed (401):"))
}
fn read_rpc(app:&AppHandle,generation:u64,name:&str,args:Value)->Result<Value,String>{
    if !local_authorized(app,generation){return Err("Local hosting disabled".into());}
    if let Some(secret)=super::device_secrets::read(LINK_KIND)?{return link_rpc(&secret,name,args);}
    let token=access_token(app)?;
    match rpc(&token,name,args.clone()){
        Err(error) if rejected_token(name,&error)=>{
            {
                let state=app.state::<ScreenAccessState>();
                let mut inner=state.0.lock().map_err(|e|e.to_string())?;
                if !inner.enabled||inner.generation!=generation{return Err("Local hosting disabled".into());}
                // Do not invalidate a newer token installed by another caller.
                if inner.access_token==token{inner.access_token.clear();inner.access_expires_at=0;}
            }
            let fresh=access_token(app)?;
            if !local_authorized(app,generation){return Err("Local hosting disabled".into());}
            rpc(&fresh,name,args)
        },
        result=>result,
    }
}
fn rpc(access:&str,name:&str,args:Value)->Result<Value,String>{
    let url=format!("{SUPABASE_URL}/rest/v1/rpc/{name}");
    let response=ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(5)).build().post(&url)
        .set("apikey",ANON_KEY)
        .set("Authorization",&format!("Bearer {access}"))
        .set("Content-Type","application/json")
        .send_json(args)
        .map_err(|e|match e{
            ureq::Error::Status(code,resp)=>{
                let text=resp.into_string().unwrap_or_default();
                format!("{name} failed ({code}): {}",text.chars().take(200).collect::<String>())
            },
            other=>format!("{name} failed: {other}"),
        })?;
    response.into_json::<Value>().map_err(|e|e.to_string())
}

fn link_rpc(secret:&str,action:&str,args:Value)->Result<Value,String>{
    let url=format!("{SUPABASE_URL}/rest/v1/rpc/confluence_native_host");
    let response=ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(5)).build().post(&url)
        .set("apikey",ANON_KEY).set("Content-Type","application/json")
        .send_json(json!({"p_secret":secret,"p_action":action,"p_args":args}))
        .map_err(|e|match e{ureq::Error::Status(code,_)=>format!("Host link rejected ({code})"),_=>"Host link network unavailable".to_owned()})?;
    response.into_json::<Value>().map_err(|_|"Invalid host link response".into())
}
fn host_rpc(app:&AppHandle,generation:u64,name:&str,args:Value)->Result<Value,String>{
    if !local_authorized(app,generation){return Err("Local hosting disabled".into());}
    if let Some(secret)=super::device_secrets::read(LINK_KIND)?{return link_rpc(&secret,name,args);}
    rpc(&access_token(app)?,name,args)
}
#[cfg(windows)]
pub fn connect_web(app:&AppHandle)->Result<Value,String>{
    use rand::{rngs::OsRng,RngCore};
    use sha2::{Digest,Sha256};
    if signed_in(){
        if let Ok(state)=action(app,"screen-access-set-enabled",&json!({"enabled":true,"consentVersion":3})){return Ok(state);}
    }
    let generation={
        let state=app.state::<ScreenAccessState>();let mut inner=state.0.lock().map_err(|e|e.to_string())?;
        if inner.link_pending{return Err("A web connection is already pending.".into());}
        inner.enabled=false;inner.ready=false;inner.hosting=false;inner.viewer.clear();inner.generation=inner.generation.wrapping_add(1);
        inner.auth_generation=inner.auth_generation.wrapping_add(1);inner.link_pending=true;inner.account_id.clear();inner.email.clear();inner.access_token.clear();inner.access_expires_at=0;
        super::device_secrets::remove(SECRET_KIND)?;super::device_secrets::remove(LINK_KIND)?;
        inner.auth_generation
    };
    save_config(app)?;
    let mut bytes=[0u8;32];OsRng.fill_bytes(&mut bytes);
    let secret:String=bytes.iter().map(|b|format!("{b:02x}")).collect();
    let challenge:String=Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect();
    set_status(app,"Checking your Confluence sign-in…",false,"");
    let task=app.clone();
    std::thread::spawn(move||{
        let pending=||task.state::<ScreenAccessState>().0.lock().map(|s|s.auth_generation==generation&&s.link_pending).unwrap_or(false);
        let probe=task.clone();let code=challenge.clone();
        let _=task.run_on_main_thread(move||super::confluence_host_probe(&probe,&code,generation));
        let started=std::time::Instant::now();let mut opened=false;
        while pending()&&started.elapsed()<std::time::Duration::from_secs(300){
            if let Ok(payload)=link_rpc(&secret,"claim",json!({})){
                if let Ok(owner)=token_account(&payload){
                    // The web page only saw the hash. The private native
                    // credential never enters the page, JS bridge, or URL.
                    if link_rpc(&secret,"resume",json!({}))==Ok(Value::Bool(true)){
                        let result=(||->Result<(),String>{
                            let state=task.state::<ScreenAccessState>();let mut inner=state.0.lock().map_err(|e|e.to_string())?;
                            if inner.auth_generation!=generation||!inner.link_pending{return Err("Connection cancelled".into());}
                            super::device_secrets::write(LINK_KIND,&secret)?;
                            inner.account_id=owner.to_owned();inner.link_pending=false;inner.enabled=true;inner.ready=false;inner.generation=inner.generation.wrapping_add(1);
                            Ok(())
                        })();
                        if result.is_ok(){
                            if save_config(&task).is_ok(){set_status(&task,"Checking host connectivity…",false,"");}
                            else{let _=action(&task,"screen-access-sign-out",&Value::Null);}
                            let close=task.clone();let _=task.run_on_main_thread(move||super::close_confluence_host_probe(&close,generation));return;
                        }
                        let _=link_rpc(&secret,"disconnect",json!({}));break;
                    }
                }
            }
            if !opened&&started.elapsed()>=std::time::Duration::from_secs(7)&&pending(){
                opened=true;let open=task.clone();let code=challenge.clone();
                let _=task.run_on_main_thread(move||{super::close_confluence_host_probe(&open,generation);super::confluence_host_login(&open,&code,generation);});
                set_status(&task,"Waiting for Confluence sign-in…",false,"");
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        let close=task.clone();let _=task.run_on_main_thread(move||super::close_confluence_host_probe(&close,generation));
        let _=link_rpc(&secret,"disconnect",json!({}));
        if pending(){if let Ok(mut inner)=task.state::<ScreenAccessState>().0.lock(){if inner.auth_generation==generation{inner.link_pending=false;}}set_status(&task,"Connection cancelled or expired.",false,"");}
    });
    Ok(snapshot(app))
}
#[cfg(not(windows))]
pub fn connect_web(_app:&AppHandle)->Result<Value,String>{Err("Native screen hosting requires Windows.".into())}
pub fn web_link_pending(app:&AppHandle,generation:u64)->bool{
    app.state::<ScreenAccessState>().0.lock().map(|s|s.link_pending&&s.auth_generation==generation).unwrap_or(false)
}
pub fn action(app:&AppHandle,name:&str,value:&Value)->Result<Value,String>{
    match name{
        "screen-access-get"=>Ok(snapshot(app)),
        "screen-access-relay-save"=>{
            if !cfg!(windows){return Err("TURN configuration requires the Windows native host".into());}
            let (urls,username,credential)=parse_relay(value)?;
            let record=json!({"urls":urls.join("\n"),"username":username,"credential":credential}).to_string();
            if record.len()>1024{return Err("TURN configuration is too large for local credential storage".into());}
            super::device_secrets::write(RELAY_KIND,&record)?;
            Ok(snapshot(app))
        },
        "screen-access-relay-clear"=>{
            super::device_secrets::remove(RELAY_KIND)?;
            Ok(snapshot(app))
        },
        "screen-access-sign-in"=>{
            if !cfg!(windows)||value.get("consentVersion").and_then(Value::as_u64)!=Some(3){
                return Err("Explicit local device authorization is required.".into());
            }
            let email=value.get("email").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let password=value.get("password").and_then(Value::as_str).unwrap_or("");
            if email.is_empty()||password.is_empty(){
                return Err("Enter the email and password for the Somniel account.".into());
            }
            let generation={
                let state=app.state::<ScreenAccessState>();
                let mut inner=state.0.lock().map_err(|e|e.to_string())?;
                inner.enabled=false;inner.ready=false;inner.hosting=false;inner.viewer.clear();
                inner.generation=inner.generation.wrapping_add(1);
                inner.auth_generation=inner.auth_generation.wrapping_add(1);
                inner.access_token.clear();inner.access_expires_at=0;inner.account_id.clear();inner.email.clear();
                super::device_secrets::remove(SECRET_KIND)?;
                super::device_secrets::remove(LINK_KIND)?;
                inner.link_pending=false;
                inner.auth_generation
            };
            save_config(app)?;
            let payload=auth_token_request("password",json!({"email":email,"password":password}))?;
            store_tokens(app,&payload,generation,true)?;
            {
                let state=app.state::<ScreenAccessState>();
                let mut inner=state.0.lock().map_err(|e|e.to_string())?;
                if inner.auth_generation!=generation{return Err("Sign-in was cancelled".into());}
                inner.enabled=true;
                inner.generation=inner.generation.wrapping_add(1);
                inner.email=email;
            }
            if let Err(e)=save_config(app){
                if let Ok(mut inner)=app.state::<ScreenAccessState>().0.lock(){
                    inner.enabled=false;inner.ready=false;
                    inner.generation=inner.generation.wrapping_add(1);
                }
                let _=config_path(app).and_then(|p|std::fs::remove_file(p).map_err(|e|e.to_string()));
                return Err(e);
            }
            set_status(app,"Checking host connectivity…",false,"");
            Ok(snapshot(app))
        },
        "screen-access-sign-out"=>{
            let link=super::device_secrets::read(LINK_KIND)?;
            {
                let state=app.state::<ScreenAccessState>();
                let mut inner=state.0.lock().map_err(|e|e.to_string())?;
                inner.enabled=false;
                inner.generation=inner.generation.wrapping_add(1);
                inner.auth_generation=inner.auth_generation.wrapping_add(1);
                inner.ready=false;inner.hosting=false;inner.viewer.clear();
                inner.account_id.clear();
                inner.email.clear();
                inner.access_token.clear();
                inner.access_expires_at=0;
                super::device_secrets::remove(SECRET_KIND)?;
                super::device_secrets::remove(LINK_KIND)?;inner.link_pending=false;
            }
            if let Some(secret)=link{let _=link_rpc(&secret,"disconnect",json!({}));}
            save_config(app)?;
            set_status(app,"Signed out.",false,"");
            Ok(snapshot(app))
        },
        "screen-access-set-enabled"=>{
            let enabled=value.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            if enabled&&(!cfg!(windows)||!signed_in()||value.get("consentVersion").and_then(Value::as_u64)!=Some(3)){return Err("Explicit local persistent-host consent and sign-in required.".into());}
            let link=super::device_secrets::read(LINK_KIND)?;
            if enabled{if let Some(ref secret)=link{if link_rpc(secret,"resume",json!({}))?!=Value::Bool(true){return Err("Host link unavailable".into());}}else{access_token(app)?;}}
            {
                let state=app.state::<ScreenAccessState>();
                let mut inner=state.0.lock().map_err(|e|e.to_string())?;
                if enabled&&inner.account_id.is_empty(){return Err("Sign in before enabling hosting".into());}
                inner.enabled=enabled;
                if !enabled&&inner.link_pending{inner.auth_generation=inner.auth_generation.wrapping_add(1);inner.link_pending=false;}
                inner.ready=false;inner.hosting=false;inner.viewer.clear();
                inner.generation=inner.generation.wrapping_add(1);
            }
            if let Err(e)=save_config(app){
                let state=app.state::<ScreenAccessState>();
                if let Ok(mut inner)=state.0.lock(){inner.enabled=false;inner.ready=false;inner.generation=inner.generation.wrapping_add(1);}
                // A failed consent write must not revive the previous enabled config.
                let _=config_path(app).and_then(|path|std::fs::remove_file(path).map_err(|e|e.to_string()));
                return Err(e);
            }
            if !enabled{if let Some(secret)=link{let _=link_rpc(&secret,"pause",json!({}));}}
            set_status(app,if enabled{"Checking host connectivity…"}else{"Offline · sharing stopped."},false,"");
            Ok(snapshot(app))
        },
        _=>Err("Unsupported screen access command".into()),
    }
}

pub fn start(app:AppHandle){
    load_config(&app);
    #[cfg(windows)]
    {
        std::thread::Builder::new().name("screen-access".into())
            .spawn(move||poll_loop(app)).ok();
    }
}

#[cfg(windows)]
#[derive(Clone)]
struct OwnedHost {
    owner:String,
    id:String,
    secret:String,
    certificate:webrtc::peer_connection::certificate::RTCCertificate,
}
#[cfg(windows)]
impl OwnedHost {
    fn load_or_register(app:&AppHandle,generation:u64)->Result<Self,String>{
        use rand::{RngCore,rngs::OsRng};
        use webrtc::peer_connection::certificate::RTCCertificate;
        let owner=app.state::<ScreenAccessState>().0.lock().map_err(|_|"Host state unavailable")?.account_id.clone();
        if owner.is_empty()||!local_authorized(app,generation){return Err("Local hosting disabled".into());}
        let mut record=super::device_secrets::read("screenaccessdevice")?
            .and_then(|s|serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
        let certificate=if record.get("owner").and_then(Value::as_str)==Some(owner.as_str()){
            let pem=super::device_secrets::read("screenaccessdevicecert")?.ok_or("Device certificate unavailable")?;
            RTCCertificate::from_pem(&pem).map_err(|_|"Stored device certificate unavailable".to_owned())?
        }else{
            let key=rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|e|e.to_string())?;
            let cert=RTCCertificate::from_key_pair(key).map_err(|e|e.to_string())?;
            let mut secret=[0u8;32];OsRng.fill_bytes(&mut secret);
            let secret:String=secret.iter().map(|b|format!("{b:02x}")).collect();
            record=json!({"owner":owner,"id":"","secret":secret});
            if !local_authorized(app,generation){return Err("Local hosting disabled".into());}
            super::device_secrets::write("screenaccessdevicecert",&cert.serialize_pem())?;
            super::device_secrets::write("screenaccessdevice",&record.to_string())?;
            cert
        };
        let fingerprint=certificate.get_fingerprints().into_iter().find(|f|f.algorithm=="sha-256")
            .map(|f|f.value.replace(':',"").to_lowercase()).ok_or("Missing device fingerprint")?;
        let secret=record.get("secret").and_then(Value::as_str).filter(|s|s.len()==64).ok_or("Device credential unavailable")?.to_owned();
        let mut id=record.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        if id.is_empty(){
            let name=std::env::var("COMPUTERNAME").unwrap_or_else(|_|"Windows PC".into());
            let name:String=format!("Minternet · {name}").chars().take(120).collect();
            let result=read_rpc(app,generation,"confluence_owned_device",json!({"p_action":"register","p_name":name,"p_fingerprint":fingerprint,"p_secret":secret}))?;
            id=result.as_str().filter(|s|!s.is_empty()).ok_or("Device registration failed")?.to_owned();
            if !local_authorized(app,generation){return Err("Local hosting disabled".into());}
            record["id"]=json!(id);
            super::device_secrets::write("screenaccessdevice",&record.to_string())?;
        }
        Ok(Self{owner,id,secret,certificate})
    }
    fn call(&self,app:&AppHandle,generation:u64,action:&str,mut args:Value)->Result<Value,String>{
        let owner=app.state::<ScreenAccessState>().0.lock().map_err(|_|"Host state unavailable")?.account_id.clone();
        if owner!=self.owner||!local_authorized(app,generation){return Err("Device hosting disabled".into());}
        args["p_action"]=json!(action);args["p_device"]=json!(self.id);args["p_secret"]=json!(self.secret);
        // Only reads and idempotent heartbeats go through the authentication retry.
        if matches!(action,"read"|"pending"|"online"|"renew"){read_rpc(app,generation,"confluence_owned_device",args)}
        else{host_rpc(app,generation,"confluence_owned_device",args)}
    }
}
#[cfg(windows)]
fn session_authorized(app:&AppHandle,generation:u64,id:&str,contact:&str,owned:Option<&OwnedHost>)->Result<Value,String>{
    if let Some(device)=owned{
        device.call(app,generation,"online",json!({}))?;
        let row=device.call(app,generation,"read",json!({"p_request":id}))?;
        if row.is_null()||!local_authorized(app,generation){return Err("Device access ended or revoked".into());}
        Ok(row)
    }else{authorized_request(app,generation,id,contact)}
}
#[cfg(windows)]
fn poll_loop(app:AppHandle){
    // A failed capture attempt must not monopolize the queue of approved friends.
    let mut retry_after=std::collections::HashMap::<String,std::time::Instant>::new();
    let mut owned:Option<OwnedHost>=None;
    let mut owned_generation=u64::MAX;
    let mut next_registration=std::time::Instant::now();
    loop{
        std::thread::sleep(std::time::Duration::from_secs(2));
        retry_after.retain(|_,until|*until>std::time::Instant::now());
        let (enabled,hosting,generation)={
            let state=app.state::<ScreenAccessState>();
            let locked=state.0.lock();
            match locked{Ok(g)=>(g.enabled,g.hosting,g.generation),Err(_)=>continue}
        };
        if owned_generation!=generation{owned=None;owned_generation=generation;next_registration=std::time::Instant::now();}
        if !enabled||hosting{continue;}
        if !signed_in(){update_ready(&app,generation,false,"Host offline: local credentials unavailable.");continue;}
        if owned.is_none()&&std::time::Instant::now()>=next_registration{
            match OwnedHost::load_or_register(&app,generation){Ok(device)=>owned=Some(device),Err(error)=>update_ready(&app,generation,false,&format!("Device registration unavailable: {error}"))}
            next_registration=std::time::Instant::now()+std::time::Duration::from_secs(20);
        }
        let mut own_online=false;
        if let Some(device)=owned.as_ref(){
            if device.call(&app,generation,"online",json!({})).is_ok(){
                own_online=true;update_ready(&app,generation,true,"Online · your devices and approved friends can connect.");
                if let Ok(rows)=device.call(&app,generation,"pending",json!({})){
                    if let Some(row)=rows.as_array().and_then(|a|a.iter().find(|r|r.get("id").and_then(Value::as_str).is_some_and(|id|!retry_after.contains_key(id)))){
                        if let Some(id)=row.get("id").and_then(Value::as_str){
                            let name=row.get("name").and_then(Value::as_str).unwrap_or("Your device");
                            if session_authorized(&app,generation,id,"",Some(device)).is_ok(){
                                tauri::async_runtime::block_on(session::run(app.clone(),id.to_owned(),name.to_owned(),String::new(),generation,Some(device.clone()),None));
                                retry_after.insert(id.to_owned(),std::time::Instant::now()+std::time::Duration::from_secs(8));
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let Ok(rows)=read_rpc(&app,generation,"confluence_browser_request_list",json!({})) else{
            update_ready(&app,generation,false,"Host offline: authentication or signaling unavailable; retrying.");
            std::thread::sleep(std::time::Duration::from_secs(4));
            continue;
        };
        if !local_authorized(&app,generation){continue;}
        // Check standing grants once per queue scan, then revalidate the actual
        // selected request before starting capture. No request grants access.
        let Ok(contacts)=read_rpc(&app,generation,"confluence_contacts_v3",json!({})) else{
            update_ready(&app,generation,false,"Host offline: privileges could not be verified.");continue;
        };
        if !local_authorized(&app,generation){continue;}
        update_ready(&app,generation,true,if own_online{"Online · your devices and approved friends can connect."}else{"Online for approved friends · own-device registration unavailable."});
        for (id,contact,name) in pending_requests(&rows){
            if !local_authorized(&app,generation){break;}
            if retry_after.contains_key(id)||!has_grant(&contacts,contact){continue;}
            let Ok(row)=authorized_request(&app,generation,id,contact) else{continue;};
            if row.get("offer")!=Some(&Value::Null)||row.get("answer")!=Some(&Value::Null){continue;}
            tauri::async_runtime::block_on(session::run(app.clone(),id.to_owned(),name.to_owned(),contact.to_owned(),generation,None,owned.clone()));
            retry_after.insert(id.to_owned(),std::time::Instant::now()+std::time::Duration::from_secs(8));
            break;
        }
    }
}

#[cfg(windows)]
mod session{
    use super::*;
    use tauri::{AppHandle,Manager};
    use std::io::Read;
    use std::process::{Child,Command,Stdio};
    use std::sync::atomic::{AtomicBool,Ordering};
    use std::sync::Arc;
    use bytes::Bytes;
    use webrtc::api::interceptor_registry::register_default_interceptors;
    use webrtc::api::media_engine::MediaEngine;
    use webrtc::api::APIBuilder;
    use webrtc::ice_transport::ice_server::RTCIceServer;
    use webrtc::interceptor::registry::Registry;
    use webrtc::media::Sample;
    use webrtc::peer_connection::configuration::RTCConfiguration;
    use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
    use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
    use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
    use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
    use webrtc::track::track_local::TrackLocal;

    fn ffmpeg_path(app:&AppHandle)->Result<std::ffi::OsString,String>{
        let cache=app.path().app_data_dir().map_err(|e|e.to_string())?
            .join("codec-engine");
        super::super::minternet_ensure_ffmpeg(&cache)
    }
    fn spawn_quiet(ffmpeg:&std::ffi::OsStr,args:&[&str])->std::io::Result<Child>{
        let mut cmd=Command::new(ffmpeg);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.spawn()
    }
    // Split an Annex B byte stream into access units (one video frame each).
    // Emitted units are normalized to 4-byte start codes.
    fn annexb_frames(mut read:impl Read+Send+'static,
        tx:tokio::sync::mpsc::Sender<Vec<u8>>){
        std::thread::spawn(move||{
            let mut buffer:Vec<u8>=Vec::with_capacity(1<<18);
            let mut chunk=[0u8;64*1024];
            let mut au:Vec<u8>=Vec::new();
            let mut has_vcl=false;
            let mut handle_nal=|payload:&[u8],
                au:&mut Vec<u8>,has_vcl:&mut bool|->bool{
                let kind=payload.first().map(|b|b&0x1f).unwrap_or(0);
                if kind==1||kind==5{
                    if *has_vcl&&!au.is_empty(){
                        if tx.blocking_send(std::mem::take(au)).is_err(){return false;}
                    }
                    *has_vcl=true;
                }else if *has_vcl&&!au.is_empty(){
                    if tx.blocking_send(std::mem::take(au)).is_err(){return false;}
                    *has_vcl=false;
                }
                au.extend_from_slice(&[0,0,0,1]);
                au.extend_from_slice(payload);
                true
            };
            loop{
                match read.read(&mut chunk){
                    Ok(0)|Err(_)=>break,
                    Ok(n)=>{
                        buffer.extend_from_slice(&chunk[..n]);
                        loop{
                            // Buffer must start with a start code; find the next one.
                            let Some((code_len,_))=start_code_at(&buffer,0) else{
                                // Resync: drop bytes until a start code appears.
                                match find_start(&buffer,1){
                                    Some(pos)=>{buffer.drain(..pos);continue;},
                                    None=>{buffer.clear();break;},
                                }
                            };
                            let Some(next)=find_start(&buffer,code_len) else{break};
                            let payload:Vec<u8>=buffer[code_len..next].to_vec();
                            buffer.drain(..next);
                            if !handle_nal(&payload,&mut au,&mut has_vcl){return;}
                        }
                    }
                }
            }
            if !au.is_empty(){let _=tx.blocking_send(au);}
        });
    }
    fn start_code_at(buffer:&[u8],at:usize)->Option<(usize,usize)>{
        if buffer.len()>=at+4&&buffer[at]==0&&buffer[at+1]==0&&
            buffer[at+2]==0&&buffer[at+3]==1{return Some((4,at));}
        if buffer.len()>=at+3&&buffer[at]==0&&buffer[at+1]==0&&
            buffer[at+2]==1{return Some((3,at));}
        None
    }
    fn find_start(buffer:&[u8],from:usize)->Option<usize>{
        if buffer.len()<3||from>=buffer.len(){return None;}
        (from..buffer.len()).find(|&i|start_code_at(buffer,i).is_some())
    }
    // ogg::PacketReader requires Read + Seek, but a live FFmpeg pipe is not
    // seekable. This adapter caches bytes as they are read so the reader's
    // short relative seeks (used when it over-reads a page header) can be
    // served from the cache; forward seeks read ahead through the pipe.
    struct SeekablePipe<T:Read>{
        inner:T,buf:Vec<u8>,pos:usize,eof:bool,
    }
    impl<T:Read> Read for SeekablePipe<T>{
        fn read(&mut self,mut out:&mut [u8])->std::io::Result<usize>{
            if self.pos<self.buf.len(){
                let n=(self.buf.len()-self.pos).min(out.len());
                out[..n].copy_from_slice(&self.buf[self.pos..self.pos+n]);
                self.pos+=n;
                return Ok(n);
            }
            if self.eof{return Ok(0);}
            let n=self.inner.read(&mut out)?;
            if n==0{self.eof=true;}else{
                self.buf.extend_from_slice(&out[..n]);
                self.pos+=n;
            }
            Ok(n)
        }
    }
    impl<T:Read> std::io::Seek for SeekablePipe<T>{
        fn seek(&mut self,seek_from:std::io::SeekFrom)->std::io::Result<u64>{
            let target:i64=match seek_from{
                std::io::SeekFrom::Start(n)=>n as i64,
                std::io::SeekFrom::Current(n)=>self.pos as i64+n,
                std::io::SeekFrom::End(n)=>{
                    if !self.eof{return Err(std::io::Error::new(
                        std::io::ErrorKind::Unsupported,
                        "cannot seek from end of a live pipe"));}
                    self.buf.len() as i64+n
                },
            };
            if target<0{return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,"seek before start"));}
            let target=target as usize;
            while target>self.buf.len()&&!self.eof{
                let mut chunk=[0u8;8192];
                match self.inner.read(&mut chunk){
                    Ok(0)=>{self.eof=true;},
                    Ok(n)=>{self.buf.extend_from_slice(&chunk[..n]);},
                    Err(e)=>return Err(e),
                }
            }
            self.pos=target.min(self.buf.len());
            Ok(self.pos as u64)
        }
    }
    fn opus_packets(read:impl Read+Send+'static,
        tx:tokio::sync::mpsc::Sender<Vec<u8>>){
        std::thread::spawn(move||{
            let seekable=SeekablePipe{inner:read,buf:Vec::new(),pos:0,eof:false};
            let mut reader=ogg::PacketReader::new(seekable);
            while let Ok(Some(packet))=reader.read_packet(){
                if packet.data.starts_with(b"OpusHead")||
                   packet.data.starts_with(b"OpusTags"){continue;}
                if tx.blocking_send(packet.data).is_err(){return;}
            }
        });
    }
    struct Capture{child:Child}
    impl Drop for Capture{fn drop(&mut self){let _=self.child.kill();let _=self.child.wait();}}

    pub async fn run(app:AppHandle,request_id:String,requester:String,contact:String,generation:u64,owned:Option<OwnedHost>,presence:Option<OwnedHost>){
        let viewer=requester.clone();
        if !local_authorized(&app,generation){return;}
        session_status(&app,generation,&format!("Starting capture for {viewer}…"),true,&viewer);
        // A friend session must not make the registered PC appear offline.
        let heartbeat=presence.map(|device|{let task=app.clone();let alive=Arc::new(AtomicBool::new(true));let check=alive.clone();std::thread::spawn(move||{while check.load(Ordering::Acquire)&&local_authorized(&task,generation){let _=device.call(&task,generation,"online",json!({}));std::thread::sleep(std::time::Duration::from_secs(5));}});alive});
        let result=run_inner(&app,&request_id,&viewer,&contact,generation,owned.as_ref()).await;
        if let Some(alive)=heartbeat{alive.store(false,Ordering::Release);}
        if local_authorized(&app,generation){
            if let Err(error)=result{session_status(&app,generation,&format!("Screen access session failed: {error}"),false,"");}
            else{session_status(&app,generation,"Session ended. Online for approved friends.",false,"");}
        }
    }
    async fn run_inner(app:&AppHandle,request_id:&str,viewer:&str,contact:&str,generation:u64,owned:Option<&OwnedHost>)->Result<(),String>{
        let request=session_authorized(app,generation,request_id,contact,owned)?;
        if request.get("offer")!=Some(&Value::Null)||request.get("answer")!=Some(&Value::Null){return Err("Request already handled by a host".into());}
        let ffmpeg=ffmpeg_path(app)?;
        // Video capture: DXGI (ddagrab) first, GDI (gdigrab) fallback.
        let (_placeholder_tx,mut video_rx)=tokio::sync::mpsc::channel::<Vec<u8>>(1);
        let mut video:Option<Capture>=None;
        let mut first_frame:Option<Vec<u8>>=None;
        for attempt in ["ddagrab","gdigrab"]{
            if !local_authorized(app,generation){return Err("Local hosting disabled".into());}
            let args:Vec<&str>=if attempt=="ddagrab"{
                vec!["-hide_banner","-loglevel","error","-f","lavfi",
                    "-i","ddagrab=output_idx=0:framerate=30",
                    "-vf","hwdownload,format=bgra,scale='min(1920,iw)':-2,format=yuv420p",
                    "-c:v","libx264","-preset","ultrafast","-tune","zerolatency",
                    "-g","30","-f","h264","pipe:1"]
            }else{
                vec!["-hide_banner","-loglevel","error","-f","gdigrab",
                    "-framerate","30","-i","desktop",
                    "-vf","scale='min(1920,iw)':-2,format=yuv420p",
                    "-c:v","libx264","-preset","ultrafast","-tune","zerolatency",
                    "-g","30","-f","h264","pipe:1"]
            };
            let Ok(mut child)=spawn_quiet(&ffmpeg,&args) else{continue};
            let Some(stdout)=child.stdout.take() else{continue};
            let (tx,mut rx)=tokio::sync::mpsc::channel::<Vec<u8>>(90);
            annexb_frames(stdout,tx);
            let got=tokio::time::timeout(
                std::time::Duration::from_millis(3500),rx.recv()).await;
            match got{
                Ok(Some(frame))=>{
                    first_frame=Some(frame);
                    video=Some(Capture{child});
                    video_rx=rx;
                    break;
                },
                _=>{let _=child.kill();let _=child.wait();}
            }
        }
        let _video=video.ok_or("Screen capture could not start on this PC")?;
        // System audio: WASAPI loopback -> Opus. Video continues without it
        // if the device is unavailable; the status line says so.
        let (audio_tx,audio_rx)=tokio::sync::mpsc::channel::<Vec<u8>>(250);
        let mut audio_capture:Option<Capture>=None;
        let mut first_packet:Option<Vec<u8>>=None;
        let mut audio_rx=Some(audio_rx);
        if let Ok(mut child)=spawn_quiet(&ffmpeg,&["-hide_banner","-loglevel","error",
            "-f","wasapi","-loopback","1","-i","default",
            "-ac","2","-ar","48000","-c:a","libopus","-b:a","64k",
            "-f","ogg","pipe:1"]){
            if let Some(stdout)=child.stdout.take(){
                opus_packets(stdout,audio_tx);
                let probe=tokio::time::timeout(
                    std::time::Duration::from_millis(1500),
                    audio_rx.as_mut().unwrap().recv()).await;
                if let Ok(Some(packet))=probe{
                    first_packet=Some(packet);
                    audio_capture=Some(Capture{child});
                }else{
                    let _=child.kill();let _=child.wait();
                    audio_rx=None;
                }
            }
        }
        let audio_live=audio_capture.is_some();
        if !audio_live{
            session_status(app,generation,"Sharing video; system audio unavailable on this PC.",
                true,viewer);
        }
        // WebRTC host peer.
        let mut media=MediaEngine::default();
        media.register_default_codecs().map_err(|e|e.to_string())?;
        let registry=register_default_interceptors(Registry::new(),&mut media)
            .map_err(|e|e.to_string())?;
        let api=APIBuilder::new().with_media_engine(media)
            .with_interceptor_registry(registry).build();
        let mut ice_servers=vec![RTCIceServer{
            urls:vec!["stun:stun.cloudflare.com:3478".to_owned(),
                "stun:stun.l.google.com:19302".to_owned()],
            ..Default::default()}];
        if let Some((urls,username,credential))=relay_config()?{
            ice_servers.push(RTCIceServer{urls,username,credential});
        }
        // ICE chooses a working route: direct where possible, relay where needed.
        let config=RTCConfiguration{ice_servers,certificates:owned.map(|d|vec![d.certificate.clone()]).unwrap_or_default(),..Default::default()};
        let peer=api.new_peer_connection(config).await.map_err(|e|e.to_string())?;
        let result:Result<(),String>=async{
        let video_track=Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability{mime_type:"video/H264".to_owned(),..Default::default()},
            "video".to_owned(),"confluence".to_owned()));
        peer.add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal+Send+Sync>)
            .await.map_err(|e|e.to_string())?;
        let audio_track=if audio_live{
            let track=Arc::new(TrackLocalStaticSample::new(
                RTCRtpCodecCapability{mime_type:"audio/opus".to_owned(),..Default::default()},
                "audio".to_owned(),"confluence".to_owned()));
            peer.add_track(Arc::clone(&track) as Arc<dyn TrackLocal+Send+Sync>)
                .await.map_err(|e|e.to_string())?;
            Some(track)
        }else{None};
        let ended=Arc::new(AtomicBool::new(false));
        let ended_cb=Arc::clone(&ended);
        let connected=Arc::new(AtomicBool::new(false));
        let connected_cb=Arc::clone(&connected);
        let disconnect_since=Arc::new(Mutex::new(None::<std::time::Instant>));
        let disconnect_cb=Arc::clone(&disconnect_since);
        peer.on_peer_connection_state_change(Box::new(move|s|{
            connected_cb.store(s==RTCPeerConnectionState::Connected,Ordering::Relaxed);
            if matches!(s,RTCPeerConnectionState::Failed|RTCPeerConnectionState::Closed){
                ended_cb.store(true,Ordering::Relaxed);
            }
            if let Ok(mut since)=disconnect_cb.lock(){
                if s==RTCPeerConnectionState::Disconnected{if since.is_none(){*since=Some(std::time::Instant::now());}}
                else if s==RTCPeerConnectionState::Connected{*since=None;}
            }
            Box::pin(async{})
        }));
        let offer=peer.create_offer(None).await.map_err(|e|e.to_string())?;
        peer.set_local_description(offer).await.map_err(|e|e.to_string())?;
        let mut gather_rx=peer.gathering_complete_promise().await;
        let _=tokio::time::timeout(std::time::Duration::from_secs(10),
            gather_rx.recv()).await;
        let local=peer.local_description().await.ok_or("No local description")?;
        session_authorized(app,generation,request_id,contact,owned)?;
        let app2=app.clone();let rid=request_id.to_string();let device=owned.cloned();
        let posted=tokio::task::spawn_blocking(move||{
            if let Some(device)=device{device.call(&app2,generation,"offer",json!({"p_request":rid,"p_sdp":local.sdp}))}
            else{host_rpc(&app2,generation,"confluence_browser_request_offer",json!({"p_id":rid,"p_offer":local.sdp}))}
        }).await.map_err(|e|e.to_string())??;
        if posted!=Value::Bool(true){
            return Err("The screen request expired before sharing started".into());
        }
        session_status(app,generation,&format!("{viewer} is connecting…"),true,viewer);
        // Wait for the viewer's answer.
        let mut answered=false;
        for _ in 0..80{
            if ended.load(Ordering::Relaxed){break;}
            let app2=app.clone();let rid=request_id.to_string();let cid=contact.to_string();
            let device=owned.cloned();
            let row=tokio::task::spawn_blocking(move||session_authorized(&app2,generation,&rid,&cid,device.as_ref())).await.map_err(|e|e.to_string())??;
            if let Some(answer)=row.get("answer").and_then(Value::as_str){
                peer.set_remote_description(
                    RTCSessionDescription::answer(answer.to_string())
                        .map_err(|e|e.to_string())?)
                    .await.map_err(|e|e.to_string())?;
                answered=true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        }
        if !answered{return Err("The viewer did not answer in time".into());}
        session_authorized(app,generation,request_id,contact,owned)?;
        session_status(app,generation,&format!("{viewer} is viewing this screen."),true,viewer);
        if !local_authorized(app,generation){return Err("Local hosting stopped".into());}
        if let Some(frame)=first_frame.take(){
            let _=video_track.write_sample(&Sample{
                data:Bytes::from(frame),
                duration:std::time::Duration::from_millis(33),
                ..Default::default()}).await;
        }
        if let (Some(track),Some(packet))=(audio_track.clone(),first_packet.take()){
            let _=track.write_sample(&Sample{
                data:Bytes::from(packet),
                duration:std::time::Duration::from_millis(20),
                ..Default::default()}).await;
        }
        let mut audio_rx=audio_rx;
        // Only an established, continuously authorized peer renews its lease.
        // No fixed total session duration; a failed initial handshake still times out.
        let handshake_deadline=std::time::Instant::now()+std::time::Duration::from_secs(35);
        let mut ever_connected=false;
        let mut next_renewal=std::time::Instant::now();
        let mut check=tokio::time::interval(std::time::Duration::from_secs(2));
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while !ended.load(Ordering::Relaxed)&&local_authorized(app,generation){
            tokio::select!{
                frame=video_rx.recv()=>{
                    match frame{
                        Some(data)=>{
                            if !local_authorized(app,generation){break;}
                            if video_track.write_sample(&Sample{
                                data:Bytes::from(data),
                                duration:std::time::Duration::from_millis(33),
                                ..Default::default()}).await.is_err(){break;}
                        },
                        None=>break,
                    }
                },
                packet=async{
                    match &mut audio_rx{
                        Some(rx)=>rx.recv().await,
                        None=>std::future::pending().await,
                    }
                }=>{
                    if packet.is_none(){audio_rx=None;continue;}
                    if !local_authorized(app,generation){break;}
                    if let (Some(data),Some(track))=(packet,&audio_track){
                        if track.write_sample(&Sample{
                            data:Bytes::from(data),
                            duration:std::time::Duration::from_millis(20),
                            ..Default::default()}).await.is_err(){break;}
                    }
                },
                _=check.tick()=>{
                    // Independent interval cannot be starved by continuous video frames.
                    let app2=app.clone();let rid=request_id.to_string();let cid=contact.to_string();
                    let device=owned.cloned();
                    if !matches!(tokio::task::spawn_blocking(move||session_authorized(&app2,generation,&rid,&cid,device.as_ref())).await,Ok(Ok(_))){break;}
                    if connected.load(Ordering::Relaxed){
                        ever_connected=true;
                        if std::time::Instant::now()>=next_renewal{
                            let app2=app.clone();let rid=request_id.to_string();let device=owned.cloned();
                            let renewed=tokio::task::spawn_blocking(move||{
                                if !local_authorized(&app2,generation){return Err("Local hosting disabled".to_owned());}
                                if let Some(device)=device{device.call(&app2,generation,"renew",json!({"p_request":rid}))}
                                else{host_rpc(&app2,generation,"confluence_browser_session_renew",json!({"p_id":rid}))}
                            }).await;
                            if !matches!(renewed,Ok(Ok(Value::Bool(true)))){return Err("Session renewal or authorization failed".into());}
                            next_renewal=std::time::Instant::now()+std::time::Duration::from_secs(60);
                        }
                    }else if !ever_connected&&std::time::Instant::now()>=handshake_deadline{return Err("Viewer connection handshake timed out".into());}
                    // A brief network interruption is not a deliberate host stop.
                    // Keep the existing peer alive for a bounded grace period,
                    // while continuing to verify permissions on every tick.
                    let outage=disconnect_since.lock().map(|s|s.map(|t|t.elapsed())).unwrap_or(Some(std::time::Duration::from_secs(8)));
                    if outage.map(|d|d>=std::time::Duration::from_secs(8)).unwrap_or(false){break;}
                    if outage.is_some(){session_status(app,generation,"Network interrupted · waiting for recovery.",true,viewer);}
                    else{session_status(app,generation,&format!("{viewer} is viewing this screen."),true,viewer);}
                },
            }
        }
        Ok(())
        }.await;
        let _=peer.close().await;
        result
    }
}

#[cfg(test)]
mod permission_tests {
 use super::*;
 #[test] fn saved_consent_is_account_bound_and_explicit(){assert!(!stored_consent(&json!({"enabled":true,"consentVersion":2})));assert!(!stored_consent(&json!({"enabled":true,"consentVersion":3})));assert!(!stored_consent(&json!({"enabled":false,"consentVersion":3,"accountId":"a"})));assert!(stored_consent(&json!({"enabled":true,"consentVersion":3,"accountId":"a"})));}
 #[test] fn authentication_requires_real_account(){assert!(token_account(&json!({"user":{"id":"a"}})).is_ok());assert!(token_account(&json!({"user":{"id":"a","is_anonymous":true}})).is_err());assert!(token_account(&json!({})).is_err());}
 #[test] fn pending_requests_skip_invalid_outgoing_and_already_offered(){
  let rows=json!([{"incoming":true,"has_offer":false,"id":"bad"},{"incoming":false,"has_offer":false,"id":"out","contact_id":"x"},{"incoming":true,"has_offer":true,"id":"offered","contact_id":"x"},{"incoming":true,"has_offer":false,"id":"revoked","contact_id":"r"},{"incoming":true,"has_offer":false,"id":"valid","contact_id":"v","requester_name":"Friend"}]);
  let contacts=json!([{"id":"r","state":"accepted","screen_access":false},{"id":"v","state":"accepted","screen_access":true}]);
  assert_eq!(pending_requests(&rows).filter(|(_,contact,_)|has_grant(&contacts,contact)).collect::<Vec<_>>(),vec![("valid","v","Friend")]);
 }
 #[test] fn turn_config_validates_credentials_and_rejects_non_turn_urls(){
  let good=json!({"urls":"turn:relay.example.test:3478?transport=udp\nturns:relay.example.test:443?transport=tcp","username":"example","credential":"test-only"});
  assert_eq!(parse_relay(&good).unwrap().0.len(),2);
  for bad in ["https://relay.example.test","stun:relay.example.test","turn:","turn:user@relay.example.test","turn:relay.example.test/path"]{
   assert!(parse_relay(&json!({"urls":bad,"username":"u","credential":"p"})).is_err());
  }
  assert!(parse_relay(&json!({"urls":"turn:relay.example.test","username":"u","credential":""})).is_err());
 }
 #[test] fn only_explicit_authentication_rejection_triggers_refresh(){
  let name="confluence_browser_request_list";
  assert!(rejected_token(name,"confluence_browser_request_list failed (401): expired JWT"));
  assert!(!rejected_token(name,"confluence_browser_request_list failed (403): permission denied"));
  assert!(!rejected_token(name,"confluence_browser_request_list failed: connection timed out"));
  assert!(!rejected_token(name,"other_rpc failed (401): unauthorized"));
 }
 #[cfg(windows)]
 #[test] fn native_device_certificate_pem_preserves_sha256_fingerprint(){
  use webrtc::peer_connection::certificate::RTCCertificate;
  let cert=RTCCertificate::from_key_pair(rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap()).unwrap();
  let pem=cert.serialize_pem();
  assert!(pem.len()<=1024,"certificate must fit Windows Credential Manager");
  let restored=RTCCertificate::from_pem(&pem).unwrap();
  assert_eq!(cert.get_fingerprints()[0].value,restored.get_fingerprints()[0].value);
 }
 #[test] fn only_exact_accepted_screen_grant(){let rows=json!([{"id":"a","state":"accepted","screen_access":true},{"id":"b","state":"accepted","screen_access":false},{"id":"c","state":"pending","screen_access":true}]);assert!(has_grant(&rows,"a"));assert!(!has_grant(&rows,"b"));assert!(!has_grant(&rows,"c"));assert!(!has_grant(&rows,"d"));}
}
