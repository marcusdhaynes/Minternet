// A bounded on-device, user-selected media preview. No file, URL forwarding,
// shared browser profile access, native video capture or network ICE transport.
use super::{Browser,LocalMediaSelection,LocalMediaPath,stream_frames};
use serde_json::{json,Value};
use std::{sync::{Mutex,mpsc},time::Duration,io::Write};
use tauri::{AppHandle,Manager,Emitter,Webview};
use rand::{rngs::OsRng,RngCore};
use base64::Engine as _;
const CAPTURE:&str=include_str!("stream_media_capture.js");
const MAX_REPLY:usize=3*1024*1024;
const MAX_CHUNKS:usize=4;
const MAX_CHUNK:usize=700_000;
#[derive(Clone)]
struct FrameSource {handle:stream_frames::FrameRef,url:String}
#[derive(Clone)]
struct Source {id:u32,label:String,url:String,key:String,frame:Option<FrameSource>}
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
    Ok(Source{id,label,url:url.to_string(),key:String::new(),frame:None})
}
fn checked_view(app:&AppHandle,s:&Source)->Result<Webview,String>{
    let now=selected_source(app,s.id)?;
    if now.label!=s.label||now.url!=s.url{return Err("The source tab changed.".into());}
    let view=app.get_webview(&s.label).ok_or("The source tab closed.")?;
    if view.url().map_err(|e|e.to_string())?.as_str()!=s.url{return Err("The source tab navigated.".into());}
    Ok(view)
}
fn script(s:&Source,operation:&str,control:Option<&Value>)->String{
    let (url,embedded)=s.frame.as_ref().map(|f|(f.url.as_str(),true)).unwrap_or((s.url.as_str(),false));
    format!("({CAPTURE})({},{},{},{embedded},{})",json!(operation),json!(s.key),json!(url),json!(control))
}
fn frame_probe_script(key:&str)->String{
    format!("({CAPTURE})({}, {},null,true)",json!("probe"),json!(key))
}
fn visible_area(v:&Value)->u64{
    if v.get("playing").and_then(Value::as_bool)!=Some(true){return 0;}
    v.get("area").and_then(Value::as_u64).filter(|a|*a>0&&*a<=16384u64*16384).unwrap_or(0)
}
fn frame_choice(rx:mpsc::Receiver<stream_frames::Reply>,deadline:std::time::Instant)->Option<(stream_frames::FrameRef,u64)>{
    let mut best=None;
    while let Ok((handle,raw))=rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())){
        if raw.len()<1024{
            if let Ok(v)=parse(&raw){
                let area=visible_area(&v);
                if area>0&&best.as_ref().is_none_or(|(_,old)|area>*old){best=Some((handle,area));}
            }
        }
        if std::time::Instant::now()>=deadline{break;}
    }
    best
}
fn parse(raw:&str)->Result<Value,String>{
    if raw.len()>MAX_REPLY{return Err("Live preview batch exceeded its buffer limit.".into());}
    let v:Value=serde_json::from_str(raw).map_err(|_|"Invalid preview response")?;
    if let Some(inner)=v.as_str(){serde_json::from_str(inner).map_err(|_|"Invalid preview response".into())}else{Ok(v)}
}
fn request(app:&AppHandle,s:&Source,operation:&str,control:Option<&Value>)->Result<Value,String>{
    let view=match checked_view(app,s){Ok(v)=>v,Err(e)=>{if is_smoke(s){smoke_stage("native-source-view-check-failed");}return Err(e);}};
    let reply=if let Some(f)=&s.frame{
        stream_frames::execute(&view,f.handle,script(s,operation,control)).recv_timeout(Duration::from_millis(1500)).map(|(_,raw)|raw)
    }else{
        let (tx,rx)=mpsc::sync_channel(1);
        view.eval_with_callback(&script(s,operation,control),move|value|{
            if value.len()<=MAX_REPLY{let _=tx.send(value.to_string());}
        }).map_err(|e|e.to_string())?;
        rx.recv_timeout(Duration::from_millis(1500))
    };
    let raw=match reply{Ok(v)=>v,Err(_)=>{
        if is_smoke(s){smoke_stage("native-source-eval-timeout");}return Err("Source video did not respond.".into());
    }};
    let data=match parse(&raw){Ok(v)=>v,Err(e)=>{if is_smoke(s){smoke_stage("native-source-invalid-json");}return Err(e);}};
    if let Some(error)=data.get("error").and_then(Value::as_str){
        if is_smoke(s){
            let cause=if error.contains("capture"){"capture-denied"}else if error.contains("codec"){"codec-unavailable"}
                else if error.contains("ended"){"source-ended"}else if error.contains("lease"){"lease-expired"}
                else if error.contains("behind")||error.contains("keep up"){"buffer-overflow"}else{"source-rejected"};
            smoke_stage(&format!("native-{operation}-error:{cause}"));
        }
        return Err(error.chars().take(240).collect());
    }
    checked_view(app,s)?;
    Ok(data)
}
fn stop_source(app:&AppHandle,s:&Source){
    if let Ok(view)=checked_view(app,s){
        let js=script(s,"stop",None);
        // Test-only verification; ordinary capture never writes a file.
        let smoke=is_smoke(s)&&std::env::temp_dir().join(format!("minternet-stream-{}.ok",std::process::id())).exists();
        if let Some(f)=&s.frame {
            let rx=stream_frames::execute(&view,f.handle,js);
            if smoke{smoke_stage("native-frame-cleanup-requested");std::thread::spawn(move||{
                if let Ok((_,raw))=rx.recv_timeout(Duration::from_secs(3)){cleanup_proof(&raw);}
            });}
        }else if smoke{
            smoke_stage("native-cleanup-requested");let _=view.eval_with_callback(&js,move|raw|cleanup_proof(&raw));
        }else{let _=view.eval(&js);}
    }
}
fn cleanup_proof(raw:&str){
    let result=if raw.len()<1024{parse(raw).ok()}else{None};
    let tracks=result.as_ref().and_then(|v|v.get("tracksStopped")).and_then(Value::as_bool)==Some(true);
    let playing=result.as_ref().and_then(|v|v.get("sourcePlaying")).and_then(Value::as_bool)==Some(true);
    smoke_stage(&format!("native-cleanup-callback tracks={tracks} source-playing={playing}"));
    if tracks&&playing{
        let marker=std::env::temp_dir().join(format!("minternet-stream-{}.stopped",std::process::id()));
        let _=std::fs::write(marker,"Captured tracks stopped; original source video still playing");
    }
}
// Hosted synthetic qualification only. No normal browser session can
// generate diagnostic files, and the log records fixed stages/counters only.
pub(super) fn smoke_enabled()->bool{
    std::env::args().any(|a|a=="--minternet-stream-smoke")&&
    std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()==Some("github-hosted")&&
    std::env::var("MINTERNET_STREAM_SMOKE_URL").ok().and_then(|v|tauri::Url::parse(&v).ok())
        .is_some_and(|u|u.scheme()=="http"&&u.host_str()==Some("127.0.0.1")&&u.port().is_some()&&u.path()=="/")
}
pub(super) fn smoke_stage(stage:&str){
    if !smoke_enabled(){return;}
    let safe=stage.chars().filter(|c|c.is_ascii_alphanumeric()||matches!(c,'-'|'_'|' '|':'|'='|'.')).take(160).collect::<String>();
    let path=std::env::temp_dir().join(format!("minternet-stream-{}.stages",std::process::id()));
    if std::fs::metadata(&path).is_ok_and(|m|m.len()>=32_768){return;}
    if let Ok(mut file)=std::fs::OpenOptions::new().create(true).append(true).open(path){
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_millis()).unwrap_or(0);
        let _=writeln!(file,"{stamp} {safe}");
    }
}
fn is_smoke(s:&Source)->bool{
    smoke_enabled()&&std::env::var("MINTERNET_STREAM_SMOKE_URL").ok().as_deref()==Some(s.url.as_str())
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
pub(super) fn smoke_embedded(app:&AppHandle)->bool{
    app.state::<StreamState>().session.lock().ok().and_then(|s|s.as_ref().map(|s|s.frame.is_some())).unwrap_or(false)
}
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
        let frames=stream_frames::probe(&view,frame_probe_script(""));
        let (tx,rx)=mpsc::sync_channel(1);
        let _=view.eval_with_callback(&script(&s,"probe",None),move|value|{
            if value.len()<1024{let _=tx.send(value.to_string());}
        });
        probes.push((s,title,rx,frames));
    }
    let until=std::time::Instant::now()+Duration::from_millis(1300);
    let mut result=Vec::new();
    for (s,title,rx,frames) in probes{
        let raw=rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).ok();
        let area=raw.as_ref().and_then(|x|parse(x).ok()).as_ref().map(visible_area).unwrap_or(0);
        let playing=area>0;
        if is_smoke(&s){smoke_stage(&format!("native-source-probe replied={} playing={playing}",raw.is_some()));}
        let embedded=frame_choice(frames,until).is_some_and(|(_,frame_area)|frame_area>area);
        if (playing||embedded)&&checked_view(app,&s).is_ok(){
            result.push(json!({"id":s.id,"title":title,"embedded":embedded}));
        }
    }
    Ok(json!({"ok":true,"tabs":result}))
}
pub(super) fn start(app:&AppHandle,id:u32)->Result<Value,String>{
    let state=app.state::<StreamState>();
    let _transition=state.transition.lock().map_err(|e|e.to_string())?;
    let mut source=selected_source(app,id)?;
    if is_smoke(&source){smoke_stage("native-source-start");}
    let mut random=[0u8;24];OsRng.fill_bytes(&mut random);
    source.key=base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random);
    stop(app,None);
    // Probe only the selected normal tab. Compare actual visible area of the
    // top-level player and eligible embedded players; a small incidental video
    // cannot preempt a larger embedded player. Ties prefer the top document.
    let view=checked_view(app,&source)?;
    let frames=stream_frames::probe(&view,frame_probe_script(""));
    let deadline=std::time::Instant::now()+Duration::from_millis(1300);
    let top_area=request(app,&source,"probe",None).ok().as_ref().map(visible_area).unwrap_or(0);
    let best=frame_choice(frames,deadline);
    if let Some((handle,_))=best.filter(|(_,area)|*area>top_area){
        let grant=stream_frames::execute(&view,handle,frame_probe_script(&source.key)).recv_timeout(Duration::from_millis(1500))
            .map_err(|_|"Embedded video frame did not respond.")?;
        let grant=parse(&grant.1)?;
        if grant.get("playing").and_then(Value::as_bool)!=Some(true){return Err("Embedded video is no longer playing.".into());}
        let url=grant.get("url").and_then(Value::as_str).filter(|u|u.len()<=8192).ok_or("Embedded video document changed.")?;
        let parsed=tauri::Url::parse(url).map_err(|_|"Invalid embedded video document")?;
        if !matches!(parsed.scheme(),"http"|"https"){return Err("Unsupported embedded video document.".into());}
        source.frame=Some(FrameSource{handle,url:url.to_owned()});
        if is_smoke(&source){smoke_stage("native-embedded-frame-selected");}
    }else if top_area==0{return Err("No supported playing video found in this tab or its embedded frames.".into());}
    let data=match request(app,&source,"start",None){Ok(data)=>data,Err(e)=>{stop_source(app,&source);return Err(e);}};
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
    if smoke{smoke_stage("native-source-encoding-started");}
    let selection=json!({"stream":true,"key":key,"mime":mime,"width":width,"height":height,"name":"Live Stream","streamSmoke":smoke});
    *state.session.lock().map_err(|e|e.to_string())?=Some(source);
    *app.state::<LocalMediaPath>().0.lock().map_err(|e|e.to_string())?=None;
    *app.state::<LocalMediaSelection>().0.lock().map_err(|e|e.to_string())?=Some(selection.clone());
    let player=match super::floating_media_player(app){Ok(p)=>p,Err(e)=>{if smoke{smoke_stage("native-player-create-failed");}stop(app,None);return Err(e);}};
    if smoke{smoke_stage("native-player-created");}
    if !state.session.lock().map_err(|e|e.to_string())?.as_ref().is_some_and(|s|s.key==key){
        return Err("The live preview was closed.".into());
    }
    let _=app.emit_to("minternet-media-player","minternet:media-selected",selection);
    if let Err(e)=player.show(){stop(app,Some(&key));return Err(e.to_string());}
    let _=player.set_focus();
    if smoke{smoke_stage("native-player-shown");}
    Ok(json!({"ok":true}))
}
fn validate_batch(data:Value)->Result<Value,String>{
    let chunks=data.get("chunks").and_then(Value::as_array).filter(|c|c.len()<=MAX_CHUNKS)
        .ok_or("Invalid live preview batch")?;
    if !chunks.iter().all(|c|c.as_str().is_some_and(|s|s.len()<=MAX_CHUNK&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'+'|b'/'|b'=')))){
        return Err("Invalid live preview bytes".into());
    }
    Ok(json!({"chunks":chunks,"paused":data.get("paused").and_then(Value::as_bool).unwrap_or(false),
        "state":media_state(&data),"controlError":data.get("controlError").and_then(Value::as_str).map(|s|s.chars().take(120).collect::<String>())}))
}
// Whitelist fields and ranges. Do not relay a source URL or arbitrary reply.
fn media_state(data:&Value)->Value{
    let state=&data["state"];
    let number=|key:&str,max:f64|state.get(key).and_then(Value::as_f64).filter(|v|v.is_finite()&&*v>=0.0&&*v<=max);
    let duration=number("duration",1e9);
    let start=number("seekStart",1e9);
    let end=number("seekEnd",1e9);
    let (start,end)=match (duration,start,end){(Some(d),Some(a),Some(b)) if a<b&&b<=d=>(Some(a),Some(b)),_=>(None,None)};
    json!({"paused":state.get("paused").and_then(Value::as_bool).unwrap_or(true),
        "muted":state.get("muted").and_then(Value::as_bool).unwrap_or(true),
        "volume":number("volume",1.0).unwrap_or(1.0),"currentTime":number("currentTime",1e9).unwrap_or(0.0),
        "duration":duration,"seekStart":start,"seekEnd":end})
}
fn checked_control(value:&Value)->Result<Value,String>{
    let action=value.get("action").and_then(Value::as_str).ok_or("Missing source media control")?;
    let val=value.get("value").unwrap_or(&Value::Null);
    match action{
        "play"|"pause" if val.is_null()=>Ok(json!({"action":action})),
        "mute" if val.is_boolean()=>Ok(json!({"action":action,"value":val})),
        "volume"|"seek" if val.as_f64().is_some_and(|n|n.is_finite()&&n>=0.0&&n<=if action=="volume"{1.0}else{1e9})=>Ok(json!({"action":action,"value":val})),
        _=>Err("Unsupported source media control".into())
    }
}
pub(super) fn control(app:&AppHandle,key:&str,value:&Value)->Result<Value,String>{
    let command=checked_control(value)?;
    let state=app.state::<StreamState>();
    // Serialize against selection replacement. The source session, frame
    // epoch and exact URL must still match; never operate on an active tab.
    let _transition=state.transition.lock().map_err(|e|e.to_string())?;
    let source=state.session.lock().map_err(|e|e.to_string())?.clone()
        .filter(|s|s.key==key).ok_or("This live preview has stopped.")?;
    let data=request(app,&source,"control",Some(&command))?;
    Ok(json!({"ok":data.get("ok").and_then(Value::as_bool)==Some(true),"state":media_state(&data),
        "reason":data.get("reason").and_then(Value::as_str).map(|s|s.chars().take(120).collect::<String>())}))
}
pub(super) fn poll(app:&AppHandle,key:&str)->Result<Value,String>{
    let source=app.state::<StreamState>().session.lock().map_err(|e|e.to_string())?.clone()
        .filter(|s|s.key==key).ok_or("This live preview has stopped.")?;
    let result=request(app,&source,"poll",None).and_then(validate_batch);
    if is_smoke(&source){
        if let Ok(ref batch)=result{
            let count=batch.get("chunks").and_then(Value::as_array).map_or(0,Vec::len);
            if count>0{smoke_stage(&format!("native-batch chunks={count}"));}
        }else{smoke_stage("native-poll-failed");}
    }
    if result.is_err(){stop(app,Some(key));}
    result
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn validates_fixed_source_control_and_filters_state(){
   assert!(checked_control(&json!({"action":"pause"})).is_ok());
   assert!(checked_control(&json!({"action":"volume","value":0.4})).is_ok());
   assert!(checked_control(&json!({"action":"volume","value":2})).is_err());
   assert!(checked_control(&json!({"action":"seek","value":-1})).is_err());
   assert!(checked_control(&json!({"action":"eval","value":"alert(1)"})).is_err());
   let safe=media_state(&json!({"state":{"duration":20,"seekStart":5,"seekEnd":10,"url":"private"}}));
   assert_eq!(safe["seekStart"],5.0);assert!(safe.get("url").is_none());
   assert!(media_state(&json!({"state":{"duration":20,"seekStart":5,"seekEnd":30}}))["seekEnd"].is_null());
 }
 #[test]fn chooses_largest_visible_embedded_frame_without_accepting_invalid_bounds(){
   let (tx,rx)=mpsc::channel();
   let a=stream_frames::FrameRef{id:1,generation:0};let b=stream_frames::FrameRef{id:2,generation:0};let c=stream_frames::FrameRef{id:3,generation:0};
   tx.send((a,json!({"playing":true,"area":20}).to_string())).unwrap();
   tx.send((b,json!({"playing":true,"area":640*360}).to_string())).unwrap();
   tx.send((c,json!({"playing":true,"area":u64::MAX}).to_string())).unwrap();
   drop(tx);assert_eq!(frame_choice(rx,std::time::Instant::now()+Duration::from_millis(100)),Some((b,640*360)));
   assert_eq!(visible_area(&json!({"playing":false,"area":100})),0);
 }
 #[test]fn bounds_and_format(){
   assert!(validate_batch(json!({"chunks":["YWJj"]})).is_ok());
   assert!(validate_batch(json!({"chunks":["https://not-data?"]})).is_err());
   assert!(validate_batch(json!({"chunks":["A".repeat(MAX_CHUNK+1)]})).is_err());
   assert!(validate_batch(json!({"chunks":["","","","",""]})).is_err());
   assert!(parse(&"A".repeat(MAX_REPLY+1)).is_err());
 }
}
