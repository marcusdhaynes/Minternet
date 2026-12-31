//! Native, in-process WebView2 control. No socket, child process, remote
//! debugging flags, arbitrary JS, profile access or public connector API.
//! This module is compiled only into the explicitly selected lab build.
use crate::{agent_gate::{Gate,Mode,Operation,Target,ElementDescriptor,eligible_https,project_accessibility,validate_node},Browser,visible_split};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{collections::HashMap,sync::Mutex,time::{Duration,Instant}};
use tauri::{AppHandle,Manager};

#[derive(Default)]
pub struct State(Mutex<Gate>);
pub(crate) fn current_target(app:&AppHandle)->Result<Target,String>{
    if visible_split(app).len()>1{return Err("Choose one ordinary page before sharing".into());}
    let browser=app.state::<Mutex<Browser>>();
    let b=browser.lock().map_err(|_|"Browser unavailable")?;
    let t=b.active().ok_or("No active page")?;
    if t.private||t.tor||t.secret_id.is_some()||t.loading||t.checking_unload{return Err("This page cannot be shared".into());}
    let u=tauri::Url::parse(&t.url).map_err(|_|"Invalid page")?;
    let host=u.host_str().ok_or("Invalid page")?;
    if !eligible_https(u.scheme(),host,!u.username().is_empty()||u.password().is_some()){
        return Err("Only ordinary HTTPS websites are eligible".into());
    }
    if let Some(fixture) = option_env!("MINTERNET_AGENT_FIXTURE_ONLY") {
        if t.url != fixture { return Err("This qualification build shares only its disposable fixture".into()); }
    }
    let label=t.view.clone().ok_or("No active controller")?;
    if label!=format!("tab-{}",t.id){return Err("Unexpected controller".into());}
    Ok(Target{tab:t.id,controller:label,url:t.url.clone()})
}
pub fn revoke_tab(app:&AppHandle,id:u32){
    if let Ok(mut state)=app.state::<State>().0.lock(){state.revoke_tab(id);}
}
pub fn revoke_if_stale(app:&AppHandle){
    let current=current_target(app).ok();
    if let Ok(mut state)=app.state::<State>().0.lock(){state.revoke_unless(current.as_ref());}
}
pub(crate) fn revoke(app:&AppHandle){
    if let Ok(mut state)=app.state::<State>().0.lock(){state.revoke();}
}
pub(crate) fn validate_session(app:&AppHandle,key:&str)->Result<(),String>{
    let target=current_target(app).map_err(|e|{revoke(app);e})?;
    let state=app.state::<State>();
    let result=state.0.lock().map_err(|_|"Agent unavailable")?.validate_session(key,&target,Instant::now());
    result
}
pub(crate) fn preview_approval(app:&AppHandle,key:&str,operation:&Operation)->Result<ElementDescriptor,String>{
    let target=current_target(app).map_err(|e|{revoke(app);e})?;
    let state=app.state::<State>();
    let result=state.0.lock().map_err(|_|"Agent unavailable")?.preview_approval(key,&target,operation,Instant::now());
    result
}
fn ensure_dispatch(app:&AppHandle,key:&str,expected:&Target)->Result<(),String>{
    let current=current_target(app);
    if current.as_ref().ok()!=Some(expected){revoke(app);return Err("Tab or document changed".into());}
    let state=app.state::<State>();
    let result=state.0.lock().map_err(|_|"Agent unavailable")?.validate_dispatch(key,expected,Instant::now());
    result
}
// Every *internal* method invocation must pass the grant check immediately
// before native dispatch, on the WebView thread, not merely in the worker.
fn native_call(app:&AppHandle,key:&str,target:&Target,method:&'static str,params:Value)->Result<Value,String>{
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::{HSTRING,PWSTR};
    // Defense in depth even for trusted internal callers.
    if !matches!(method,"Accessibility.getFullAXTree"|"DOM.describeNode"|"DOM.getBoxModel"|
        "Page.getLayoutMetrics"|"DOM.getNodeForLocation"|"DOM.focus"|"DOM.getDocument"|
        "DOM.querySelector"|"Input.dispatchMouseEvent"|"Input.insertText"){
        return Err("Unsupported native operation".into());
    }
    ensure_dispatch(app,key,target)?;
    let view=app.get_webview(&target.controller).ok_or("Page controller disappeared")?;
    let expected=target.clone();let key=key.to_owned();let app2=app.clone();
    let (tx,rx)=std::sync::mpsc::sync_channel::<Result<Value,String>>(1);
    view.with_webview(move|native|{
        let failure=tx.clone();
        let result=(||->Result<(),String>{
            ensure_dispatch(&app2,&key,&expected)?;
            if matches!(method,"DOM.focus"|"Input.dispatchMouseEvent"|"Input.insertText")&&!crate::agent_pointer_clear(&app2){return Err("Close local browser menus before interaction".into());}
            let controller=native.controller();
            let web=unsafe{controller.CoreWebView2()}.map_err(|e|e.to_string())?;
            let mut source=PWSTR::null();
            unsafe{web.Source(&mut source)}.map_err(|e|e.to_string())?;
            let source=webview2_com::take_pwstr(source);
            if source!=expected.url{revoke(&app2);return Err("Native page changed".into());}
            // CDP DOM.focus alone does not select the actual native WebView2
            // controller when trusted browser chrome or another controller owns
            // keyboard focus. Move focus only for the exact authorized text job.
            if method=="DOM.focus"{
                use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
                unsafe{controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)}
                    .map_err(|_|"Could not focus the authorized page")?;
                ensure_dispatch(&app2,&key,&expected)?;
            }
            let handler=CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move|status,result|{
                let reply=status.map_err(|_|"Browser operation failed".to_owned()).and_then(|_|{
                    if result.len()>2*1024*1024{return Err("Page inspection exceeded its local limit".into());}
                    serde_json::from_str::<Value>(&result).map_err(|_|"Invalid browser response".into())
                });
                let _=tx.send(reply);
                Ok(())
            }));
            unsafe{web.CallDevToolsProtocolMethod(&HSTRING::from(method),&HSTRING::from(params.to_string()),&handler)}
                .map_err(|_|"Could not dispatch browser operation".into())
        })();
        if let Err(e)=result{let _=failure.send(Err(e));}
    }).map_err(|_|"Could not reach page controller")?;
    rx.recv_timeout(Duration::from_secs(5)).map_err(|_|"Browser response timed out")?
}
fn inspect(app:&AppHandle,key:&str,t:&Target)->Result<(Value,HashMap<i64,ElementDescriptor>),String>{
    let reply=native_call(app,key,t,"Accessibility.getFullAXTree",json!({}))?;
    Ok(project_accessibility(&reply))
}
fn safe_node(app:&AppHandle,key:&str,t:&Target,id:i64,typing:bool)->Result<(),String>{
    let reply=native_call(app,key,t,"DOM.describeNode",json!({"backendNodeId":id}))?;
    validate_node(&reply,id,typing)
}
fn viewport(app:&AppHandle,key:&str,t:&Target)->Result<(f64,f64),String>{
    let v=native_call(app,key,t,"Page.getLayoutMetrics",json!({}))?;
    let width=v.pointer("/cssVisualViewport/clientWidth").and_then(Value::as_f64).unwrap_or(0.0);
    let height=v.pointer("/cssVisualViewport/clientHeight").and_then(Value::as_f64).unwrap_or(0.0);
    if width<=0.0||height<=0.0||!width.is_finite()||!height.is_finite(){return Err("No visible page".into());}
    Ok((width,height))
}
fn verify_semantics(app:&AppHandle,key:&str,t:&Target,id:i64,expected:Option<&ElementDescriptor>)->Result<(),String>{
    let (_,nodes)=inspect(app,key,t)?;
    if expected.is_none()||nodes.get(&id)!=expected{return Err("Approved element changed; inspect again".into());}
    Ok(())
}
fn mutation(app:&AppHandle,key:&str,t:&Target,op:&Operation,descriptor:Option<&ElementDescriptor>)->Result<Value,String>{
    match op {
        Operation::Scroll{delta_y}=>{
            let (w,h)=viewport(app,key,t)?;
            native_call(app,key,t,"Input.dispatchMouseEvent",json!({"type":"mouseWheel","x":(w/2.0).floor(),"y":(h/2.0).floor(),"deltaX":0,"deltaY":delta_y}))?;
        }
        Operation::Click{element}=>{
            verify_semantics(app,key,t,*element,descriptor)?;
            safe_node(app,key,t,*element,false)?;
            let reply=native_call(app,key,t,"DOM.getBoxModel",json!({"backendNodeId":element}))?;
            let q=reply.pointer("/model/content").and_then(Value::as_array).ok_or("Element has no visible bounds")?;
            if q.len()!=8{return Err("Invalid element bounds".into());}
            let q=q.iter().map(|v|v.as_f64().filter(|n|n.is_finite()).ok_or("Invalid element bounds")).collect::<Result<Vec<_>,_>>()?;
            let (x,y)=(((q[0]+q[4])/2.0).floor(),((q[1]+q[5])/2.0).floor());
            let (w,h)=viewport(app,key,t)?;
            if x<0.0||y<0.0||x>=w||y>=h{return Err("Element outside viewport; scroll first".into());}
            let hit=native_call(app,key,t,"DOM.getNodeForLocation",json!({"x":x as i64,"y":y as i64,"includeUserAgentShadowDOM":false,"ignorePointerEventsNone":false}))?;
            if hit.get("backendNodeId").and_then(Value::as_i64)!=Some(*element){return Err("Element no longer owns this pointer location".into());}
            native_call(app,key,t,"Input.dispatchMouseEvent",json!({"type":"mousePressed","x":x,"y":y,"button":"left","buttons":1,"clickCount":1}))?;
            native_call(app,key,t,"Input.dispatchMouseEvent",json!({"type":"mouseReleased","x":x,"y":y,"button":"left","buttons":0,"clickCount":1}))?;
        }
        Operation::Type{element,text}=>{
            verify_semantics(app,key,t,*element,descriptor)?;
            safe_node(app,key,t,*element,true)?;
            native_call(app,key,t,"DOM.focus",json!({"backendNodeId":element}))?;
            // Confirm that the focused node is still the same approved node.
            // Native focus can complete on a later renderer tick. Read back
            // only the focused backend ID; never retry or inject text until
            // the very same authorized element actually owns focus.
            let mut confirmed=false;
            for _ in 0..3{
                let doc=native_call(app,key,t,"DOM.getDocument",json!({"depth":0}))?;
                let root=doc.pointer("/root/nodeId").and_then(Value::as_i64).ok_or("Document changed")?;
                let focus=native_call(app,key,t,"DOM.querySelector",json!({"nodeId":root,"selector":":focus"}))?;
                if let Some(node)=focus.get("nodeId").and_then(Value::as_i64).filter(|n|*n>0){
                    let focus=native_call(app,key,t,"DOM.describeNode",json!({"nodeId":node}))?;
                    if focus.pointer("/node/backendNodeId").and_then(Value::as_i64)==Some(*element){confirmed=true;break;}
                    return Err("Focused element does not match approved control".into());
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            if !confirmed{return Err("Approved control never acquired focus".into());}
            safe_node(app,key,t,*element,true)?;
            verify_semantics(app,key,t,*element,descriptor)?;
            native_call(app,key,t,"Input.insertText",json!({"text":text}))?;
        }
        Operation::Inspect{..}=>return Err("Unsupported mutation".into()),
    }
    Ok(json!({"ok":true}))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant { mode:String }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request { key:String,operation:Operation,approval:Option<String> }

pub fn action(app:&AppHandle,name:&str,value:Value)->Result<Value,String>{
    let state=app.state::<State>();
    if name=="agent-control-revoke"{revoke(app);return Ok(json!({"ok":true}));}
    let target=current_target(app).map_err(|error|{revoke(app);error})?;
    if name=="agent-control-grant"{
        let grant:Grant=serde_json::from_value(value).map_err(|_|"Invalid permission request")?;
        let mode=match grant.mode.as_str(){"read"=>Mode::Read,"interact"=>Mode::Interact,_=>return Err("Invalid permission mode".into())};
        let key=state.0.lock().map_err(|_|"Agent unavailable")?.grant(target,mode,Instant::now())?;
        return Ok(json!({"key":key}));
    }
    let req:Request=serde_json::from_value(value).map_err(|_|"Invalid agent request")?;
    if name=="agent-control-approve"{
        let nonce=state.0.lock().map_err(|_|"Agent unavailable")?.approve(&req.key,&target,req.operation,Instant::now())?;
        return Ok(json!({"approval":nonce}));
    }
    if name!="agent-control-execute"{return Err("Unknown agent operation".into());}
    let descriptor=state.0.lock().map_err(|_|"Agent unavailable")?.begin(&req.key,&target,&req.operation,req.approval.as_deref(),Instant::now())?;
    let outcome=match &req.operation{
        Operation::Inspect{..}=>inspect(app,&req.key,&target).map(|(value,nodes)|(value,Some(nodes))),
        op=>mutation(app,&req.key,&target,op,descriptor.as_ref()).map(|value|(value,None)),
    };
    match outcome{
        Ok((value,nodes))=>{
            let current=current_target(app);
            let finish=state.0.lock().map_err(|_|"Agent unavailable")?.finish(&req.key,current.as_ref().unwrap_or(&target),Instant::now(),nodes);
            if current.as_ref().ok()!=Some(&target){revoke(app);return Err("Tab or document changed".into());}
            finish?;Ok(value)
        }
        Err(e)=>{if let Ok(mut state)=state.0.lock(){state.fail();}Err(e)}
    }
}
