//! Explicit local tab association for Internet Sync. No remote native command
//! access, file extraction, DRM handling, or transmission to other viewers.
use super::{Browser,extensions,navigate_tab,display_active};
use std::{collections::HashMap,sync::Mutex};
use serde_json::{json,Value};
use tauri::{AppHandle,Manager};
#[derive(Clone)]
struct Link{source:u32,url:String}
#[derive(Default)]
pub struct WatchState(Mutex<HashMap<u32,Link>>);
fn room(u:&tauri::Url)->bool{u.scheme()=="https"&&matches!(u.host_str(),Some("marmaladeum.com"|"www.marmaladeum.com"))&&matches!(u.path(),"/"|"/index.html")&&u.username().is_empty()&&u.password().is_none()}
fn public(u:&tauri::Url)->bool{u.scheme()=="https"&&u.host_str().is_some()&&!room(u)&&u.username().is_empty()&&u.password().is_none()&&u.as_str().len()<=4096&&!u.query_pairs().any(|(k,_)|{let k=k.to_lowercase();["token","signature","credential","password","auth","key"].iter().any(|x|k.contains(*x))})}
pub fn start(app:&AppHandle)->Result<Value,String>{
    if !cfg!(windows){return Err("Native video association currently requires Windows WebView2".into());}
    let installed=extensions::list(app)?;
    if !installed["extensions"].as_array().is_some_and(|a|a.iter().any(|e|e["enabled"]==true&&e["marmaladeToolbar"]==true)){return Err("Enable the Marmaladeum extension first".into());}
    let (source,url,target,existing)={
        let state=app.state::<Mutex<Browser>>();
        let mut b=state.lock().map_err(|e|e.to_string())?;
        let t=b.active().ok_or("Select the original video tab")?;
        if t.private||t.tor||t.secret_id.is_some(){return Err("Watch Together is unavailable in private, Tor and Secret Tabs".into());}
        let u=tauri::Url::parse(&t.url).map_err(|_|"Invalid video page")?;
        if !public(&u){return Err("Choose a public HTTPS video page without private credentials".into());}
        let source=t.id;let url=u.to_string();
        let existing=b.tabs.iter().find(|t|!t.private&&!t.tor&&t.secret_id.is_none()&&tauri::Url::parse(&t.url).ok().is_some_and(|u|room(&u))&&t.view.is_some()).map(|t|t.id);
        let target=if let Some(id)=existing{b.active_id=id;id}else{b.add(false)?};
        (source,url,target,existing.is_some())
    };
    app.state::<WatchState>().0.lock().map_err(|e|e.to_string())?.insert(target,Link{source,url:url.clone()});
    if existing{display_active(app);if let Some(view)=app.get_webview(&format!("tab-{target}")){let payload=json!({"source":"minternet-marmalade","type":"selected","url":url}).to_string();let _=view.eval(&format!("window.postMessage({payload},location.origin)"));}}
    else{let target_url=tauri::Url::parse("https://marmaladeum.com/").map_err(|e|e.to_string())?;navigate_tab(app,target,Some(target_url),true)?;}
    Ok(json!({"ok":true}))
}
fn answer(app:&AppHandle,target:u32,payload:Value){
    if let Some(view)=app.get_webview(&format!("tab-{target}")){
        if view.url().ok().is_some_and(|u|room(&u)){
            let code=format!("window.postMessage({},location.origin)",payload);
            let _=view.eval(&code);
        }
    }
}
pub fn message(app:&AppHandle,target:u32,from:&str,m:Value){
    let Ok(sender)=tauri::Url::parse(from)else{return};if !room(&sender){return;}
    let ordinary=app.state::<Mutex<Browser>>().lock().ok().is_some_and(|b|b.tabs.iter().any(|t|t.id==target&&!t.private&&!t.tor&&t.secret_id.is_none()&&tauri::Url::parse(&t.url).ok().is_some_and(|u|room(&u))));
    if !ordinary{return;}
    let op=m["action"].as_str().unwrap_or("");
    let link=app.state::<WatchState>().0.lock().ok().and_then(|s|s.get(&target).cloned());
    let Some(link)=link else{return};
    if op=="discover"{let app=app.clone();std::thread::spawn(move||answer(&app,target,json!({"source":"minternet-marmalade","type":"selected","url":link.url})));return;}
    let Some(id)=m["id"].as_str().filter(|s|s.len()<=64).map(str::to_owned)else{return};
    if op=="detach"{if m["expectedUrl"].as_str()==Some(link.url.as_str()){if let Ok(mut s)=app.state::<WatchState>().0.lock(){s.remove(&target);}}return;}
    if !matches!(op,"read"|"play"|"pause"|"seek"|"rate"){return;}
    if m["expectedUrl"].as_str()!=Some(link.url.as_str()){return;}
    let time=m["time"].as_f64().unwrap_or(0.0);let rate=m["rate"].as_f64().unwrap_or(1.0);
    if !(0.0..=1e8).contains(&time)||!(0.25..=4.0).contains(&rate){return;}
    let request=json!({"action":op,"url":link.url,"time":time,"rate":rate});
    let app=app.clone();
    std::thread::spawn(move||{
        let response=(||->Result<Value,String>{
            let allowed=app.state::<Mutex<Browser>>().lock().ok().is_some_and(|b|b.tabs.iter().any(|t|t.id==link.source&&!t.private&&!t.tor&&t.secret_id.is_none()&&t.url==link.url));
            if !allowed{return Err("Original video tab changed or closed. Select Watch Together again.".into());}
            let view=app.get_webview(&format!("tab-{}",link.source)).ok_or("Original tab is unavailable")?;
            if view.url().map_err(|e|e.to_string())?.as_str()!=link.url{return Err("Original page changed; reconnect it.".into());}
            let script=include_str!("marmalade_watch_player.js").replace("__REQUEST__",&request.to_string());
            let(tx,rx)=std::sync::mpsc::sync_channel(1);
            view.eval_with_callback(&script,move|v|{let _=tx.send(v.to_string());}).map_err(|e|e.to_string())?;
            let raw=rx.recv_timeout(std::time::Duration::from_millis(1400)).map_err(|_|"Video player did not respond")?;
            let v:Value=serde_json::from_str(&raw).map_err(|_|"Invalid video response")?;
            let v=if let Some(s)=v.as_str(){serde_json::from_str(s).unwrap_or(Value::Null)}else{v};
            if v["error"].is_string(){return Err(v["error"].as_str().unwrap_or("").chars().take(180).collect());}
            if !v["time"].is_number()||!v["playing"].is_boolean(){return Err("No accessible HTML video in the selected tab".into());}
            Ok(v)
        })();
        let still_linked=app.state::<WatchState>().0.lock().ok().is_some_and(|s|s.get(&target).is_some_and(|v|v.source==link.source&&v.url==link.url));
        if still_linked{let payload=match response{Ok(v)=>json!({"source":"minternet-marmalade","id":id,"ok":true,"result":v}),Err(e)=>json!({"source":"minternet-marmalade","id":id,"ok":false,"error":e})};answer(&app,target,payload);}
    });
}
