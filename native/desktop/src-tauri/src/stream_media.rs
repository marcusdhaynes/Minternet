// A bounded on-device, user-selected media preview. No file, URL forwarding,
// shared browser profile access, native video capture or network ICE transport.
use super::{Browser,LocalMediaSelection,LocalMediaPath};
use serde_json::{json,Value};
use std::{sync::{Mutex,mpsc},time::Duration};
use tauri::{AppHandle,Manager,Emitter,Webview};
use rand::{rngs::OsRng,RngCore};
use base64::Engine as _;
const CAPTURE:&str=include_str!("stream_media_capture.js");
const MAX_REPLY:usize=3*1024*1024;
const MAX_CHUNKS:usize=4;
const MAX_CHUNK:usize=700_000;
#[derive(Clone)]
struct Source {id:u32,label:String,url:String,key:String}
#[derive(Default)]
pub(super) struct StreamState {session:Mutex<Option<Source>>, pub(super) transition:Mutex<()>}
fn selected_source(app:&AppHandle,id:u32)->Result<Source,String>{
    let state=app.state::<Mutex<Browser>>();
    let browser=state.lock().map_err(|e|e.to_string())?;
    let t=browser.tabs.iter().find(|t|t.id==id&&!t.private&&!t.tor&&t.secret_id.is_none())
        .ok_or("Select a normal browser tab")?;
    let label=t.view.clone().ok_or("The tab is not currently loaded")?;
    let url=tauri::Url::parse(&t.url).map_err(|_|"Unsupported source tab address")?;
    if !matches!(url.scheme(),"http"|"https"){return Err("Only ordinary website tabs can be mirrored".into());}
    Ok(Source{id,label,url:url.to_string(),key:String::new()})
}
fn checked_view(app:&AppHandle,s:&Source)->Result<Webview,String>{
    let now=selected_source(app,s.id)?;
    if now.label!=s.label||now.url!=s.url{return Err("The source tab changed.".into());}
    let view=app.get_webview(&s.label).ok_or("The source tab closed.")?;
    if view.url().map_err(|e|e.to_string())?.as_str()!=s.url{return Err("The source tab navigated.".into());}
    Ok(view)
}
fn script(s:&Source,operation:&str)->String{
    format!("({CAPTURE})({},{},{})",json!(operation),json!(s.key),json!(s.url))
}
fn parse(raw:&str)->Result<Value,String>{
    if raw.len()>MAX_REPLY{return Err("Live preview batch exceeded its buffer limit.".into());}
    let v:Value=serde_json::from_str(raw).map_err(|_|"Invalid preview response")?;
    if let Some(inner)=v.as_str(){serde_json::from_str(inner).map_err(|_|"Invalid preview response".into())}else{Ok(v)}
}
fn request(app:&AppHandle,s:&Source,operation:&str)->Result<Value,String>{
    let view=checked_view(app,s)?;
    let (tx,rx)=mpsc::sync_channel(1);
    view.eval_with_callback(&script(s,operation),move|value|{
        if value.len()<=MAX_REPLY{let _=tx.send(value.to_string());}
    }).map_err(|e|e.to_string())?;
    let raw=rx.recv_timeout(Duration::from_millis(1500)).map_err(|_|"Source video did not respond.")?;
    let data=parse(&raw)?;
    if let Some(error)=data.get("error").and_then(Value::as_str){return Err(error.chars().take(240).collect());}
    checked_view(app,s)?;
    Ok(data)
}
fn stop_source(app:&AppHandle,s:&Source){
    if let Ok(view)=checked_view(app,s){
        let js=script(s,"stop");
        // Test-only verification; ordinary capture never writes a file.
        if is_smoke(s)&&std::env::temp_dir().join(format!("minternet-stream-{}.ok",std::process::id())).exists(){
            let _=view.eval_with_callback(&js,move|raw|{
                if raw.len()<1024&&parse(&raw).is_ok_and(|v|v.get("tracksStopped").and_then(Value::as_bool)==Some(true)
                    &&v.get("sourcePlaying").and_then(Value::as_bool)==Some(true)){
                    let marker=std::env::temp_dir().join(format!("minternet-stream-{}.stopped",std::process::id()));
                    let _=std::fs::write(marker,"Captured tracks stopped; original source video still playing");
                }
            });
        }else{let _=view.eval(&js);}
    }
}
fn is_smoke(s:&Source)->bool{
    std::env::args().any(|a|a=="--minternet-stream-smoke")&&
    std::env::var("MINTERNET_STREAM_SMOKE_URL").ok().as_deref()==Some(s.url.as_str())&&s.url.starts_with("http://127.0.0.1:")
}
pub(super) fn stop(app:&AppHandle,key:Option<&str>){
    let state=app.state::<StreamState>();
    let source=state.session.lock().ok().and_then(|mut state|{
        if key.is_none()||state.as_ref().is_some_and(|s|Some(s.key.as_str())==key){state.take()}else{None}
    });
    if let Some(source)=source{
        stop_source(app,&source);
        if let Ok(mut selected)=app.state::<LocalMediaSelection>().0.lock(){
            if selected.as_ref().and_then(|v|v.get("key")).and_then(Value::as_str)==Some(source.key.as_str()){
                *selected=None;
            }
        }
    }
}
// Qualification checks the actual native selected source and active tab at
// decoded-frame proof time, not just the fixture's previous DOM observation.
pub(super) fn smoke_background(app:&AppHandle)->bool{
    let source=app.state::<StreamState>().session.lock().ok().and_then(|s|s.clone());
    let Some(s)=source else{return false;};
    if !is_smoke(&s){return false;}
    let Ok(url)=tauri::Url::parse(&s.url) else{return false;};
    let Ok(blank)=url.join("/blank") else{return false;};
    let state=app.state::<Mutex<Browser>>();
    let Ok(browser)=state.lock() else{return false;};
    browser.active_id!=s.id&&
        browser.tabs.iter().any(|t|t.id==s.id&&t.view.as_deref()==Some(s.label.as_str())&&t.url==s.url)&&
        browser.tabs.iter().any(|t|t.id==browser.active_id&&t.view.is_some()&&t.url==blank.as_str())
}
pub(super) fn pins_tab(app:&AppHandle,id:u32)->bool{
    app.state::<StreamState>().session.lock().map(|s|s.as_ref().is_some_and(|s|s.id==id)).unwrap_or(false)
}
pub(super) fn list(app:&AppHandle)->Result<Value,String>{
    let ids={
        let state=app.state::<Mutex<Browser>>();
        let b=state.lock().map_err(|e|e.to_string())?;
        let mut tabs=b.tabs.iter().filter(|t|!t.private&&!t.tor&&t.secret_id.is_none()&&t.view.is_some())
            .map(|t|(t.id,t.title.chars().take(160).collect::<String>())).collect::<Vec<_>>();
        tabs.sort_by_key(|t|t.0!=b.active_id);tabs.truncate(64);tabs
    };
    // All probes are dispatched before waiting, so a suspended or busy page
    // cannot multiply the UI wait by the number of tabs.
    let mut probes=Vec::new();
    for (id,title) in ids{
        let Ok(s)=selected_source(app,id) else{continue;};
        let Ok(view)=checked_view(app,&s) else{continue;};
        let (tx,rx)=mpsc::sync_channel(1);
        if view.eval_with_callback(&script(&s,"probe"),move|value|{
            if value.len()<1024{let _=tx.send(value.to_string());}
        }).is_ok(){probes.push((s,title,rx));}
    }
    let until=std::time::Instant::now()+Duration::from_millis(1300);
    let mut result=Vec::new();
    for (s,title,rx) in probes{
        if rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).ok()
            .and_then(|x|parse(&x).ok()).and_then(|x|x.get("playing").and_then(Value::as_bool))==Some(true)
            && checked_view(app,&s).is_ok(){result.push(json!({"id":s.id,"title":title}));}
    }
    Ok(json!({"ok":true,"tabs":result}))
}
pub(super) fn start(app:&AppHandle,id:u32)->Result<Value,String>{
    let state=app.state::<StreamState>();
    let _transition=state.transition.lock().map_err(|e|e.to_string())?;
    let mut source=selected_source(app,id)?;
    let mut random=[0u8;24];OsRng.fill_bytes(&mut random);
    source.key=base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random);
    stop(app,None);
    let data=match request(app,&source,"start"){Ok(data)=>data,Err(e)=>{stop_source(app,&source);return Err(e);}};
    let metadata=(||{
        let mime=data.get("mime").and_then(Value::as_str).filter(|s|matches!(*s,"video/webm;codecs=vp8"|"video/webm;codecs=vp9"))
            .ok_or("The selected tab returned an unsupported preview format")?;
        let width=data.get("width").and_then(Value::as_u64).filter(|v|*v>0&&*v<=16384).ok_or("Invalid video width")?;
        let height=data.get("height").and_then(Value::as_u64).filter(|v|*v>0&&*v<=16384).ok_or("Invalid video height")?;
        Ok::<_,&str>((mime,width,height))
    })();
    let (mime,width,height)=match metadata{Ok(m)=>m,Err(e)=>{stop_source(app,&source);return Err(e.into());}};
    let key=source.key.clone();
    let smoke=is_smoke(&source);
    let selection=json!({"stream":true,"key":key,"mime":mime,"width":width,"height":height,"name":"Live Stream","streamSmoke":smoke});
    *state.session.lock().map_err(|e|e.to_string())?=Some(source);
    *app.state::<LocalMediaPath>().0.lock().map_err(|e|e.to_string())?=None;
    *app.state::<LocalMediaSelection>().0.lock().map_err(|e|e.to_string())?=Some(selection.clone());
    let player=match super::floating_media_player(app){Ok(p)=>p,Err(e)=>{stop(app,None);return Err(e);}};
    if !state.session.lock().map_err(|e|e.to_string())?.as_ref().is_some_and(|s|s.key==key){
        return Err("The live preview was closed.".into());
    }
    let _=app.emit_to("minternet-media-player","minternet:media-selected",selection);
    if let Err(e)=player.show(){stop(app,Some(&key));return Err(e.to_string());}
    let _=player.set_focus();
    Ok(json!({"ok":true}))
}
fn validate_batch(data:Value)->Result<Value,String>{
    let chunks=data.get("chunks").and_then(Value::as_array).filter(|c|c.len()<=MAX_CHUNKS)
        .ok_or("Invalid live preview batch")?;
    if !chunks.iter().all(|c|c.as_str().is_some_and(|s|s.len()<=MAX_CHUNK&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'+'|b'/'|b'=')))){
        return Err("Invalid live preview bytes".into());
    }
    Ok(json!({"chunks":chunks,"paused":data.get("paused").and_then(Value::as_bool).unwrap_or(false)}))
}
pub(super) fn poll(app:&AppHandle,key:&str)->Result<Value,String>{
    let source=app.state::<StreamState>().session.lock().map_err(|e|e.to_string())?.clone()
        .filter(|s|s.key==key).ok_or("This live preview has stopped.")?;
    let result=request(app,&source,"poll").and_then(validate_batch);
    if result.is_err(){stop(app,Some(key));}
    result
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn bounds_and_format(){
   assert!(validate_batch(json!({"chunks":["YWJj"]})).is_ok());
   assert!(validate_batch(json!({"chunks":["https://not-data?"]})).is_err());
   assert!(validate_batch(json!({"chunks":["A".repeat(MAX_CHUNK+1)]})).is_err());
   assert!(validate_batch(json!({"chunks":["","","","",""]})).is_err());
   assert!(parse(&"A".repeat(MAX_REPLY+1)).is_err());
 }
}
