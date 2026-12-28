//! Disposable hosted-CI proof of actual Tor tab/site separation. No user data
//! or browser history is read; only a random synthetic first-party marker.
use super::{Browser,tor_transport};
use serde_json::{json,Value};
use std::sync::{Mutex,OnceLock};
use std::time::Duration;
use tauri::Manager;

const SOURCE:&str="https://example.com/?minternet-tor-isolation=1";
const TARGET:&str="https://example.org/?minternet-tor-boundary=1";
#[derive(Default)]
struct Probe {stage:u8,regular:u32,first:u32,second:u32,fresh:u32,typed:u32,reset:u32,tabs:usize}
static PROBE:OnceLock<Mutex<Probe>>=OnceLock::new();
static KEY:OnceLock<String>=OnceLock::new();
fn marker(ext:&str)->std::path::PathBuf{
    std::env::temp_dir().join(format!("minternet-tor-boundary-{}.{ext}",std::process::id()))
}
fn key()->&'static str{
    KEY.get_or_init(||format!("minternet_tor_fixture_{:032x}",rand::random::<u128>()))
}
fn proof()->&'static Mutex<Probe>{PROBE.get_or_init(||Mutex::new(Probe::default()))}
pub fn enabled()->bool{
    std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()==Some("github-hosted")&&
        std::env::args().any(|arg|arg=="--minternet-tor-boundary-smoke")
}
fn active_view(app:&tauri::AppHandle,tor:bool,address:&str)->Result<Option<(u32,tauri::Webview)>,String>{
    let (id,label)={
        let state=app.state::<Mutex<Browser>>();
        let b=state.lock().map_err(|_|"Probe tab state unavailable")?;
        let tab=b.active().ok_or("Probe active tab missing")?;
        if tab.tor!=tor||tab.private!=tor||tab.secret_id.is_some(){return Err("Probe tab privacy mismatch".into());}
        if tab.url!=address||tab.loading{return Ok(None);}
        let Some(label)=tab.view.clone()else{return Ok(None);};
        (tab.id,label)
    };
    let Some(view)=app.get_webview(&label)else{return Ok(None);};
    if view.url().ok().as_ref().map(|u|u.as_str())!=Some(address){return Ok(None);}
    Ok(Some((id,view)))
}
fn read_storage(view:&tauri::Webview,address:&str,expected:&str,write:&str,cleanup:bool)->Result<bool,String>{
    let script=r#"(()=>{
        if(location.href!==__ADDRESS__||document.readyState!=='complete')return 0;
        try{
            const key=__KEY__,expected=__EXPECTED__,write=__WRITE__;
            const readCookie=()=>document.cookie.split(';').map(s=>s.trim()).find(s=>s.startsWith(key+'='))?.slice(key.length+1)||'';
            const match=value=>(value??'')===expected;
            if(!match(localStorage.getItem(key))||!match(sessionStorage.getItem(key))||!match(readCookie()))return 2;
            if(write){
                localStorage.setItem(key,write);sessionStorage.setItem(key,write);
                document.cookie=key+'='+write+'; Path=/; Secure; SameSite=Strict';
                if(localStorage.getItem(key)!==write||sessionStorage.getItem(key)!==write||readCookie()!==write)return 3;
            }
            if(__CLEANUP__){
                localStorage.removeItem(key);sessionStorage.removeItem(key);
                document.cookie=key+'=; Path=/; Max-Age=0; Secure; SameSite=Strict';
                if(localStorage.getItem(key)||sessionStorage.getItem(key)||readCookie())return 4;
            }
            return 1;
        }catch{return 5;}
    })()"#.replace("__ADDRESS__",&serde_json::to_string(address).map_err(|_|"Fixture address serialization")?)
        .replace("__KEY__",&serde_json::to_string(key()).map_err(|_|"Fixture key serialization")?)
        .replace("__EXPECTED__",&serde_json::to_string(expected).map_err(|_|"Fixture expected serialization")?)
        .replace("__WRITE__",&serde_json::to_string(write).map_err(|_|"Fixture write serialization")?)
        .replace("__CLEANUP__",if cleanup{"true"}else{"false"});
    let (sender,receiver)=std::sync::mpsc::sync_channel(1);
    view.eval_with_callback(&script,move|raw|{let _=sender.send(raw.trim().parse::<u8>().unwrap_or(5));})
        .map_err(|_|"Fixture evaluation failed")?;
    match receiver.recv_timeout(Duration::from_secs(5)).map_err(|_|"Fixture evaluation timed out")?{
        0=>Ok(false),1=>Ok(true),2=>Err("Cross-profile synthetic storage leak or lost marker".into()),
        3=>Err("Synthetic storage write verification failed".into()),4=>Err("Synthetic cleanup failed".into()),
        _=>Err("Synthetic storage unavailable or invalid".into())
    }
}
fn distinct_ports(ids:&[u32])->Result<(),String>{
    let mut ports=std::collections::HashSet::new();
    for id in ids{
        let url=tor_transport::proxy_url(*id)?;
        if !ports.insert(url.port().ok_or("Missing SOCKS port")?){return Err("Tor tabs share a SOCKS listener".into());}
    }
    Ok(())
}
pub fn step(app:&tauri::AppHandle,mode:&str)->Result<Value,String>{
    if !enabled(){return Err("Hosted Tor boundary smoke only".into());}
    if mode=="failure"{
        let _=std::fs::write(marker("failed"),"Tor boundary fixture did not qualify");
        return Ok(json!({"ready":true}));
    }
    let mut p=proof().lock().map_err(|_|"Fixture state unavailable")?;
    let step=match mode{
        "regular-write"=>0,"first-write"=>1,"second-write"=>2,"first-read"=>3,
        "attempt-redirect"=>4,"blocked"=>5,"fresh-site"=>6,"address-bar-fresh"=>7,"reset"=>8,"regular-read"=>9,
        _=>return Err("Unknown Tor isolation fixture step".into())
    };
    if p.stage!=step{return Err("Unexpected Tor isolation fixture step".into());}
    let regular=matches!(mode,"regular-write"|"regular-read");
    let address=if mode=="fresh-site"{TARGET}else{SOURCE};
    let Some((id,view))=active_view(app,!regular,address)?else{return Ok(json!({"ready":false}));};
    let mut advance=true;
    match mode{
        "regular-write"=>{advance=read_storage(&view,address,"","regular",false)?;if advance{p.regular=id;}},
        "first-write"=>{advance=read_storage(&view,address,"","first",false)?;if advance{p.first=id;distinct_ports(&[id])?;}},
        "second-write"=>{advance=read_storage(&view,address,"","second",false)?;if advance{
            if id==p.first{return Err("Second Tor tab reused first ID".into());}
            distinct_ports(&[p.first,id])?;p.second=id;
        }},
        "first-read"=>{if id!=p.first{return Err("First Tor tab not retained".into());}
            advance=read_storage(&view,address,"first","",false)?;},
        "attempt-redirect"=>{
            if id!=p.first{return Err("Wrong Tor source for synthetic redirect".into());}
            p.tabs=app.state::<Mutex<Browser>>().lock().map_err(|_|"Fixture tab count unavailable")?.tabs.len();
            let target=tauri::Url::parse(TARGET).map_err(|_|"Fixture target invalid")?;
            if tor_transport::allows_site_navigation(id,&target){return Err("Cross-site Tor navigation was permitted".into());}
            let script=format!("location.assign({})",serde_json::to_string(TARGET).map_err(|_|"Fixture target serialization")?);
            view.eval(&script).map_err(|_|"Could not trigger synthetic redirect")?;
        },
        "blocked"=>{
            if id!=p.first{return Err("Cross-host redirect changed the active source tab".into());}
            let count=app.state::<Mutex<Browser>>().lock().map_err(|_|"Fixture tab count unavailable")?.tabs.len();
            if count!=p.tabs{return Err("A blocked redirect opened a tab without approval".into());}
            advance=read_storage(&view,address,"first","",false)?;
        },
        "fresh-site"=>{
            if id==p.first||id==p.second||id==p.regular{return Err("Approved destination reused an existing profile".into());}
            distinct_ports(&[p.first,p.second,id])?;
            advance=read_storage(&view,address,"","fresh",false)?;
            if advance{
                let count=app.state::<Mutex<Browser>>().lock().map_err(|_|"Fixture tab count unavailable")?.tabs.len();
                if count!=p.tabs+1{return Err("Expected one fresh isolated approved tab".into());}
                p.fresh=id;
            }
        },
        "address-bar-fresh"=>{
            if id==p.first||id==p.second||id==p.fresh||id==p.regular{return Err("Typed cross-site navigation reused a profile".into());}
            distinct_ports(&[p.first,p.second,p.fresh,id])?;
            advance=read_storage(&view,address,"","typed",false)?;
            if advance{
                let count=app.state::<Mutex<Browser>>().lock().map_err(|_|"Fixture tab count unavailable")?.tabs.len();
                if count!=p.tabs+2{return Err("Expected exactly one fresh tab for deliberate cross-site address entry".into());}
                p.typed=id;
            }
        },
        "reset"=>{
            if id==p.first||id==p.second||id==p.fresh||id==p.typed||id==p.regular{return Err("New Identity reused an old tab".into());}
            for previous in [p.first,p.second,p.fresh,p.typed]{
                if tor_transport::proxy_url(previous).is_ok(){return Err("New Identity retained an old Tor listener".into());}
            }
            advance=read_storage(&view,address,"","",false)?;if advance{p.reset=id;}
        },
        "regular-read"=>{
            if id!=p.regular{return Err("Ordinary browser identity was replaced".into());}
            advance=read_storage(&view,address,"regular","",true)?;
            if advance{
                let _=std::fs::write(marker("ok"),"PASS: real native Tor tabs isolated cookie/localStorage/sessionStorage; separate SOCKS listeners; cross-host redirect denied; explicit fresh-site and address-bar routes; new identity reset; ordinary profile unchanged");
            }
        },
        _=>return Err("Unknown fixture step".into())
    }
    if advance{p.stage+=1;}
    Ok(json!({"ready":advance,"tabId":id}))
}
