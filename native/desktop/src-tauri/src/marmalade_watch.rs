//! Explicit local tab association for Internet Sync. No remote native command
//! access, file extraction, DRM handling, or transmission to other viewers.
use super::{Browser,extensions,navigate_tab,display_active,stream_frames};
use std::{collections::HashMap,sync::{Mutex,Arc,mpsc},time::{Duration,Instant}};
use serde_json::{json,Value};
use tauri::{AppHandle,Manager};
#[derive(Clone)]
enum MediaTarget{Top,Frame{handle:stream_frames::FrameRef,url:String}}
#[derive(Clone)]
struct Link{source:u32,url:String,session:String,acknowledged:bool,media:Arc<Mutex<Option<MediaTarget>>>,offer:Arc<Mutex<Option<String>>>}
#[derive(Default)]
pub struct WatchState(Mutex<HashMap<u32,Link>>);
fn room(u:&tauri::Url)->bool{u.scheme()=="https"&&matches!(u.host_str(),Some("marmaladeum.com"|"www.marmaladeum.com"))&&matches!(u.path(),"/"|"/index.html")&&u.username().is_empty()&&u.password().is_none()}
fn public(u:&tauri::Url)->bool{u.scheme()=="https"&&u.host_str().is_some()&&!room(u)&&u.username().is_empty()&&u.password().is_none()&&u.as_str().len()<=4096&&!u.query_pairs().any(|(k,_)|{let k=k.to_lowercase();["token","signature","credential","password","auth","key"].iter().any(|x|k.contains(*x))})}
// WebView2 serializes an object as JSON and a posted JSON string as a
// JSON string literal. Accept exactly these two wire representations.
fn decode_message(raw:&str)->Option<Value>{
    if raw.len()>40000{return None;}
    let value:Value=serde_json::from_str(raw).ok()?;
    let value=match value{
        Value::String(s)=>serde_json::from_str::<Value>(&s).ok()?,
        other=>other,
    };
    if !value.is_object()||value["minternetMarmalade"].as_u64()!=Some(1){return None;}
    Some(value)
}

// Register once per actual site WebView, not once per navigation. Without
// this receiver, every page acknowledgement and media answer is discarded.
#[cfg(windows)]
pub fn attach(app:&AppHandle,id:u32,view:&tauri::Webview){
    use windows::core::PWSTR;
    use webview2_com::WebMessageReceivedEventHandler;
    let owner=app.clone();
    let registered=view.with_webview(move|native|{
        let Ok(core)=(unsafe{native.controller().CoreWebView2()})else{
            eprintln!("Watch Together: WebView2 controller unavailable");return;
        };
        let handler=WebMessageReceivedEventHandler::create(Box::new(move|_sender,args|{
            let Some(args)=args else{return Ok(())};
            let mut raw=PWSTR::null();
            if unsafe{args.WebMessageAsJson(&mut raw)}.is_err(){return Ok(());}
            let body=unsafe{raw.to_string().unwrap_or_default()};
            if !raw.is_null(){unsafe{windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));}}
            let Some(value)=decode_message(&body)else{return Ok(())};
            let mut origin=PWSTR::null();
            if unsafe{args.Source(&mut origin)}.is_err(){return Ok(());}
            let from=unsafe{origin.to_string().unwrap_or_default()};
            if !origin.is_null(){unsafe{windows::Win32::System::Com::CoTaskMemFree(Some(origin.0.cast()));}}
            // Only the actual top-level document may use the native bridge.
            // Do not call back into WebView2 or lock Browser synchronously
            // from its COM event handler. The session and URL are validated
            // again by message() before any playback action is dispatched.
            let app=owner.clone();
            std::thread::spawn(move||{
                let top=app.get_webview(&format!("tab-{id}"))
                    .and_then(|v|v.url().ok()).map(|u|u.to_string());
                if top.as_deref()==Some(from.as_str()){
                    message(&app,id,&from,value);
                }
            });
            Ok(())
        }));
        let mut token=0i64;
        if let Err(e)=unsafe{core.add_WebMessageReceived(&handler,&mut token)}{
            eprintln!("Watch Together: native receiver registration failed: {e}");
        }
    });
    if let Err(e)=registered{eprintln!("Watch Together: could not attach receiver: {e}");}
}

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
    let session=format!("{:032x}",rand::random::<u128>());
    let link=Link{source,url:url.clone(),session:session.clone(),acknowledged:false,media:Arc::new(Mutex::new(None)),offer:Arc::new(Mutex::new(None))};
    let previous=app.state::<WatchState>().0.lock().map_err(|e|e.to_string())?.insert(target,link);
    if let Some(old)=previous{let _=dispatch_mirror(app,&old,"mirror-stop",None);}
    if existing{display_active(app);answer(app,target,json!({"source":"minternet-marmalade","type":"selected","url":url,"session":session,"protocol":2}));}
    else{let target_url=tauri::Url::parse("https://marmaladeum.com/").map_err(|e|e.to_string())?;navigate_tab(app,target,Some(target_url),true)?;}
    // Do not silently report success against a site that has not installed
    // the matching room runtime. This is a UI timeout, not a release gate.
    let handle=app.clone();std::thread::spawn(move||{
        for _ in 0..24 {
            let pending=handle.state::<WatchState>().0.lock().ok().and_then(|s|s.get(&target).filter(|l|l.session==session&&!l.acknowledged).cloned());
            let Some(link)=pending else{return};
            answer(&handle,target,json!({"source":"minternet-marmalade","type":"selected","url":link.url,"session":session,"protocol":2}));
            std::thread::sleep(std::time::Duration::from_millis(750));
        }
        let missing=handle.state::<WatchState>().0.lock().ok().is_some_and(|s|s.get(&target).is_some_and(|l|l.session==session&&!l.acknowledged));
        if missing{if let Some(chrome)=handle.get_webview("chrome"){let _=chrome.eval("window.minternetToast?.('The Marmaladeum room did not confirm its native connection. Verify both builds and reopen Watch Together.');");}}
    });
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
// Bound signaling to host candidates and audio/video only, not data channels
// or external STUN/TURN. Both tabs are explicitly associated by trusted chrome.
fn local_sdp(s:&str)->bool{
    s.len()<=16000 && s.lines().any(|l|l=="v=0") &&
    s.lines().any(|l|l.starts_with("m=video ")) &&
    !s.lines().any(|l|l.starts_with("m=application ")) &&
    s.lines().any(|l|l.starts_with("a=candidate:")) &&
    s.lines().filter(|l|l.starts_with("a=candidate:")).all(|l|l.contains(" typ host"))
}
// Resolve one explicit source tab to an ordinary document or an embedded
// player frame. Frame handles are bound to a native label and navigation
// generation; only fixed media operations are evaluated in that document.
fn source_view(app:&AppHandle,link:&Link)->Result<tauri::Webview,String>{
    let allowed=app.state::<Mutex<Browser>>().lock().ok().is_some_and(|b|b.tabs.iter().any(|t|t.id==link.source&&!t.private&&!t.tor&&t.secret_id.is_none()&&t.url==link.url));
    if !allowed{return Err("Original video tab changed or closed.".into());}
    let view=app.get_webview(&format!("tab-{}",link.source)).ok_or("Original video tab is unavailable")?;
    if view.url().map_err(|e|e.to_string())?.as_str()!=link.url{return Err("Original page changed.".into());}
    Ok(view)
}
fn parse_reply(raw:&str)->Result<Value,String>{
    if raw.len()>40000{return Err("Video response too large.".into());}
    let value:Value=serde_json::from_str(raw).map_err(|_|"Invalid video response")?;
    if let Some(s)=value.as_str(){serde_json::from_str(s).map_err(|_|"Invalid video response".into())}else{Ok(value)}
}
fn evaluate(view:&tauri::Webview,target:&MediaTarget,script:&str,timeout:Duration)->Result<Value,String>{
    let raw=match target{
        MediaTarget::Top=>{
            let(tx,rx)=mpsc::sync_channel(1);
            view.eval_with_callback(script,move|v|{if v.len()<=40000{let _=tx.send(v.to_string());}}).map_err(|e|e.to_string())?;
            rx.recv_timeout(timeout).map_err(|_|"Video player did not respond")?
        },
        MediaTarget::Frame{handle,..}=>stream_frames::execute(view,*handle,script.to_owned()).recv_timeout(timeout)
            .map_err(|_|"The embedded video frame changed or did not respond")?.1
    };
    parse_reply(&raw)
}
fn player_script(request:Value)->String{
    include_str!("marmalade_watch_player.js").replace("__REQUEST__",&request.to_string())
}
fn select_media(view:&tauri::Webview,link:&Link)->Result<MediaTarget,String>{
    // Hold only this per-link selection lease. Never hold the Browser or
    // WatchState mutex across native WebView callbacks.
    let mut selected=link.media.lock().map_err(|e|e.to_string())?;
    if let Some(target)=selected.as_ref(){return Ok(target.clone());}
    let frames=stream_frames::probe(view,player_script(json!({"action":"probe","embedded":true,"url":null})));
    let top=evaluate(view,&MediaTarget::Top,&player_script(json!({"action":"probe","url":link.url})),Duration::from_millis(700)).ok();
    let top_ready=top.as_ref().is_some_and(|v|v["ready"]==true);
    if top.as_ref().is_some_and(|v|v["playing"]==true){*selected=Some(MediaTarget::Top);return Ok(MediaTarget::Top);}
    let deadline=Instant::now()+Duration::from_millis(950);
    let mut best:Option<(MediaTarget,u64)>=None;
    while let Ok((handle,raw))=frames.recv_timeout(deadline.saturating_duration_since(Instant::now())){
        if let Ok(v)=parse_reply(&raw){
            if v["ready"]==true&&v["playing"]==true{
                if let (Some(url),Some(area))=(v["url"].as_str().filter(|u|u.len()<=8192),v["area"].as_u64().filter(|a|*a>0&&*a<=16384u64*16384)){
                    // Do not navigate to, expose, log or retrieve this URL.
                    // It is only a document binding for native frame dispatch.
                    let eligible=tauri::Url::parse(url).ok().is_some_and(|u|u.scheme()=="https"&&u.username().is_empty()&&u.password().is_none());
                    if eligible&&best.as_ref().is_none_or(|(_,current)|area>*current){best=Some((MediaTarget::Frame{handle,url:url.to_owned()},area));}
                }
            }
        }
        if Instant::now()>=deadline{break;}
    }
    let target=best.map(|(t,_)|t).or_else(||top_ready.then_some(MediaTarget::Top)).unwrap_or(MediaTarget::Top);
    // A failing probe is not a durable selection: retry once playback starts.
    if top_ready||matches!(&target,MediaTarget::Frame{..}){*selected=Some(target.clone());}
    Ok(target)
}
fn dispatch_mirror(app:&AppHandle,link:&Link,action:&str,sdp:Option<&str>)->Result<(),String>{
    let view=source_view(app,link)?;
    let media=if action=="mirror-offer"{select_media(&view,link)?}else{
        let Some(t)=link.media.lock().map_err(|e|e.to_string())?.clone()else{return Ok(());};t
    };
    let (url,embedded)=match &media{MediaTarget::Top=>(link.url.as_str(),false),MediaTarget::Frame{url,..}=>(url.as_str(),true)};
    let request=json!({"action":action,"session":link.session,"url":url,"sdp":sdp,"embedded":embedded});
    if !embedded{
        let code=format!("if(!window.MarmaladeLocalMirror){{{}}}\nvoid window.MarmaladeLocalMirror.sender({},m=>window.chrome.webview.postMessage(JSON.stringify({{minternetMarmalade:1,action:'mirror-result',...m}})));",include_str!("marmalade_local_mirror.js"),request);
        return view.eval(&code).map_err(|e|e.to_string());
    }
    // The top-level WebMessage receiver intentionally cannot accept a frame
    // sender. Poll a bounded, session-specific result from this exact frame
    // instead of granting that document any native command bridge.
    let sender=include_str!("marmalade_local_mirror.js");
    if action!="mirror-offer"{
        if action=="mirror-stop"{if let Ok(mut offer)=link.offer.lock(){*offer=None;}}
        let code=format!("if(window.MarmaladeLocalMirror)void window.MarmaladeLocalMirror.sender({},()=>{{}});true",request);
        let _=evaluate(&view,&media,&code,Duration::from_millis(1200))?;
        return Ok(());
    }
    let offer=sdp.ok_or("Missing embedded offer")?.to_owned();
    {
        let mut current=link.offer.lock().map_err(|e|e.to_string())?;
        if current.as_deref()==Some(offer.as_str()){return Ok(());}
        *current=Some(offer.clone());
    }
    let current_offer=||link.offer.lock().ok().is_some_and(|v|v.as_deref()==Some(offer.as_str()));
    let secret=format!("{:032x}",rand::random::<u128>());
    let code=format!("if(!window.MarmaladeLocalMirror){{{sender}}}\n(()=>{{let result=null;let key={};const request={request};if(location.href!==request.url)return {{ok:false}};window.__minternetMarmaladeFrameReply=candidate=>{{if(candidate!==key)return null;const value=result;result=null;return value;}};void window.MarmaladeLocalMirror.sender(request,m=>{{if(m?.session===request.session)result=m;}});return {{ok:true}};}})()",json!(secret));
    let outcome=(||->Result<(),String>{
    if !current_offer(){return Ok(());}
    if evaluate(&view,&media,&code,Duration::from_millis(1500))?["ok"]!=true{return Err("Embedded player changed before local mirroring began.".into());}
    let poll=format!("window.__minternetMarmaladeFrameReply?.({})??null",json!(secret));
    let until=Instant::now()+Duration::from_secs(12);
    while Instant::now()<until{
        if !current_offer(){return Ok(());}
        source_view(app,link)?;
        let target=app.state::<WatchState>().0.lock().ok().and_then(|s|s.iter().find(|(_,l)|l.session==link.session&&l.source==link.source&&l.url==link.url&&l.acknowledged).map(|(id,_)|*id));
        let Some(target)=target else{return Ok(());};
        let value=evaluate(&view,&media,&poll,Duration::from_secs(1))?;
        if !current_offer(){return Ok(());}
        match value["type"].as_str(){
            Some("mirror-answer")=>{
                if value["session"].as_str()!=Some(link.session.as_str()){return Err("Embedded response did not match the selected session.".into());}
                let sdp=value["sdp"].as_str().filter(|s|local_sdp(s)).ok_or("No permitted local media connection.")?;
                answer(app,target,json!({"source":"minternet-marmalade","type":"mirror-answer","session":link.session,"sdp":sdp,"sourceMuted":value["sourceMuted"].as_bool().unwrap_or(false)}));return Ok(());
            },
            Some("mirror-error")=>return Err(value["error"].as_str().unwrap_or("Embedded local mirror failed.").chars().take(200).collect()),
            _=>{}
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Err("Embedded video did not establish a local connection.".into())
    })();
    if outcome.is_err(){
        // Clear only our failed offer. A superseding offer/stop must never
        // be overwritten or receive an error from this retired connection.
        let still_current=link.offer.lock().ok().is_some_and(|mut v|{
            if v.as_deref()==Some(offer.as_str()){*v=None;true}else{false}
        });
        if !still_current{return Ok(());}
        let stop=json!({"action":"mirror-stop","session":link.session,"url":url,"embedded":true});
        let code=format!("if(window.MarmaladeLocalMirror)void window.MarmaladeLocalMirror.sender({},()=>{{}});true",stop);
        let _=evaluate(&view,&media,&code,Duration::from_millis(700));
    }
    outcome
}
pub fn message(app:&AppHandle,target:u32,from:&str,m:Value){
    let Ok(sender)=tauri::Url::parse(from)else{return};
    if m["action"]=="mirror-result"{
        let Some(session)=m["session"].as_str()else{return};
        let association=app.state::<WatchState>().0.lock().ok().and_then(|s|s.iter().find(|(_,l)|l.source==target&&l.session==session&&l.acknowledged&&l.url==sender.as_str()).map(|(id,l)|(*id,l.clone())));
        let Some((room_id,link))=association else{return};
        let allowed=app.state::<Mutex<Browser>>().lock().ok().is_some_and(|b|b.tabs.iter().any(|t|t.id==target&&!t.private&&!t.tor&&t.secret_id.is_none()&&t.url==link.url));
        if !allowed{return;}
        let payload=match m["type"].as_str(){
            Some("mirror-answer")=>{let Some(sdp)=m["sdp"].as_str().filter(|s|local_sdp(s))else{return};json!({"source":"minternet-marmalade","type":"mirror-answer","session":session,"sdp":sdp,"sourceMuted":m["sourceMuted"].as_bool().unwrap_or(false)})},
            Some("mirror-error")=>json!({"source":"minternet-marmalade","type":"mirror-error","session":session,"error":m["error"].as_str().unwrap_or("Local mirror failed.").chars().take(200).collect::<String>()}),
            _=>return
        };
        let handle=app.clone();std::thread::spawn(move||answer(&handle,room_id,payload));return;
    }
    if !room(&sender){return;}
    let ordinary=app.state::<Mutex<Browser>>().lock().ok().is_some_and(|b|b.tabs.iter().any(|t|t.id==target&&!t.private&&!t.tor&&t.secret_id.is_none()&&tauri::Url::parse(&t.url).ok().is_some_and(|u|room(&u))));
    if !ordinary{return;}
    let op=m["action"].as_str().unwrap_or("");
    let link=app.state::<WatchState>().0.lock().ok().and_then(|s|s.get(&target).cloned());
    let Some(link)=link else{return};
    if op=="discover"{let app=app.clone();std::thread::spawn(move||answer(&app,target,json!({"source":"minternet-marmalade","type":"selected","url":link.url,"session":link.session,"protocol":2})));return;}
    if m["expectedUrl"].as_str()!=Some(link.url.as_str()){return;}
    if op=="ack-selection"&&m["session"].as_str()==Some(link.session.as_str()){
        let confirmed=app.state::<WatchState>().0.lock().ok().is_some_and(|mut s|{
            if let Some(l)=s.get_mut(&target){if l.session==link.session{l.acknowledged=true;return true;}}false
        });
        if confirmed{let handle=app.clone();std::thread::spawn(move||answer(&handle,target,json!({"source":"minternet-marmalade","type":"selection-ready","url":link.url,"session":link.session,"protocol":2})));}return;
    }
    if matches!(op,"mirror-offer"|"mirror-stop"|"mirror-audio"){
        if !link.acknowledged||m["session"].as_str()!=Some(link.session.as_str()){return;}
        let sdp=if op=="mirror-offer"{let Some(s)=m["sdp"].as_str().filter(|s|local_sdp(s))else{let handle=app.clone();std::thread::spawn(move||answer(&handle,target,json!({"source":"minternet-marmalade","type":"mirror-error","session":link.session,"error":"Local connection has no supported host media candidates."})));return;};Some(s.to_owned())}else{None};
        let op=op.to_owned();let handle=app.clone();std::thread::spawn(move||{
            let linked=handle.state::<WatchState>().0.lock().ok().is_some_and(|s|s.get(&target).is_some_and(|l|l.session==link.session));
            if linked{if let Err(e)=dispatch_mirror(&handle,&link,&op,sdp.as_deref()){answer(&handle,target,json!({"source":"minternet-marmalade","type":"mirror-error","session":link.session,"error":e}));}}
        });return;
    }
    let Some(id)=m["id"].as_str().filter(|s|s.len()<=64).map(str::to_owned)else{return};
    if op=="detach"{if let Ok(mut s)=app.state::<WatchState>().0.lock(){if s.get(&target).is_some_and(|l|l.session==link.session){s.remove(&target);}}let handle=app.clone();std::thread::spawn(move||{let _=dispatch_mirror(&handle,&link,"mirror-stop",None);});return;}
    if !matches!(op,"read"|"play"|"pause"|"seek"|"rate"){return;}
    if m["expectedUrl"].as_str()!=Some(link.url.as_str()){return;}
    let time=m["time"].as_f64().unwrap_or(0.0);let rate=m["rate"].as_f64().unwrap_or(1.0);
    if !(0.0..=1e8).contains(&time)||!(0.25..=4.0).contains(&rate){return;}
    let request=json!({"action":op,"url":link.url,"time":time,"rate":rate});
    let app=app.clone();
    std::thread::spawn(move||{
        let response=(||->Result<Value,String>{
            let view=source_view(&app,&link)?;
            let media=select_media(&view,&link)?;
            let mut request=request;
            if let MediaTarget::Frame{url,..}=&media{request["url"]=json!(url);request["embedded"]=json!(true);}
            let script=player_script(request);
            let v=evaluate(&view,&media,&script,Duration::from_millis(1000))?;
            source_view(&app,&link)?;
            if v["error"].is_string(){return Err(v["error"].as_str().unwrap_or("").chars().take(180).collect());}
            if !v["time"].is_number()||!v["playing"].is_boolean(){return Err("No accessible HTML video in the selected tab".into());}
            Ok(v)
        })();
        let still_linked=app.state::<WatchState>().0.lock().ok().is_some_and(|s|s.get(&target).is_some_and(|v|v.source==link.source&&v.url==link.url&&v.session==link.session));
        if still_linked{let payload=match response{Ok(v)=>json!({"source":"minternet-marmalade","id":id,"ok":true,"result":v}),Err(e)=>json!({"source":"minternet-marmalade","id":id,"ok":false,"error":e})};answer(&app,target,payload);}
    });
}

#[cfg(test)]
mod mirror_tests{
 use super::{local_sdp,decode_message};
 use serde_json::json;
 #[test] fn native_wire_accepts_object_and_encoded_string_only(){
    let event=json!({"minternetMarmalade":1,"action":"ack-selection","session":"00112233445566778899aabbccddeeff","expectedUrl":"https://example.com/video"});
    let raw=event.to_string();
    assert_eq!(decode_message(&raw),Some(event.clone()));
    assert_eq!(decode_message(&json!(raw).to_string()),Some(event));
    assert!(decode_message("{}").is_none());
    assert!(decode_message(r#"{"minternetMarmalade":2}"#).is_none());
    assert!(decode_message(r#"{"minternetMarmalade":"1"}"#).is_none());
    assert!(decode_message(&json!(json!(raw).to_string()).to_string()).is_none());
    assert!(decode_message(&"x".repeat(40001)).is_none());
 }
 #[test] fn accepts_host_only_media_signaling(){let good="v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=candidate:1 1 udp 1 127.0.0.1 12345 typ host\r\n";assert!(local_sdp(good));assert!(!local_sdp(&good.replace("typ host","typ relay")));assert!(!local_sdp("v=0\nm=video 9 UDP/TLS/RTP/SAVPF 96"));assert!(!local_sdp(&format!("{good}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n")));}
}
