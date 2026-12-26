//! Compact login controls reside in a dedicated trusted local WebView. The
//! underlying website never receives browser IPC, credentials or a click token.
use super::*;
const LABEL:&str="login-inline-controls";
#[derive(Clone,Debug,PartialEq)]
struct Lease { id:u32,url:String,token:String,rect:[i32;4],site_rect:[i32;4] }
#[derive(Default)]
pub struct State(Mutex<Option<Lease>>);
fn active(app:&tauri::AppHandle)->Option<(u32,String,tauri::Webview)> {
    let b=app.state::<Mutex<Browser>>();
    let b=b.lock().ok()?;
    let tab=b.active()?;
    if tab.private||tab.tor||tab.secret_id.is_some(){return None;}
    let view=app.get_webview(tab.view.as_ref()?)?;
    let url=view.url().ok()?.to_string();
    if password_vault::origin(&url).ok()?!=password_vault::origin(&tab.url).ok()?{return None;}
    Some((tab.id,url,view))
}
fn blocked(app:&tauri::AppHandle)->bool{
    app.state::<Mutex<LayoutCache>>().lock().map(|c|c.any_overlay_open()).unwrap_or(true)||site_fullscreen::active(app)
}
pub fn hide(app:&tauri::AppHandle){
    let shown=app.state::<State>().0.lock().map(|mut state|state.take().is_some()).unwrap_or(false);
    if shown{if let Some(view)=app.get_webview(LABEL){let _=view.hide();}}
}
pub fn invalidate_if_stale(app:&tauri::AppHandle){
    if !app.state::<State>().0.lock().map(|s|s.is_some()).unwrap_or(false){return;}
    let identity=active(app).and_then(|(id,url,site)|{
        let (pos,size)=(site.position().ok()?,site.size().ok()?);
        Some((id,url,[pos.x,pos.y,size.width as i32,size.height as i32]))
    });
    let invalid=app.state::<State>().0.lock().map(|s|s.as_ref().is_some_and(|l|identity.as_ref().is_none_or(|(id,url,rect)|*id!=l.id||*url!=l.url||*rect!=l.site_rect))).unwrap_or(true);
    // A no-op chrome/overlay reconciliation can be caused by the focus
    // change on the first mouse-down of the inline button itself. Do not
    // hide the child between pointer down and up unless the page actually
    // changed, moved, or a real chrome overlay opened.
    if invalid||blocked(app){hide(app);}
}
// All inputs are finite logical coordinates. Prefer the space immediately
// beside the boxes; on a narrow page use a compact right-edge inset instead.
fn bounds(x:f64,y:f64,w:f64,h:f64,view_w:f64,view_h:f64)->Option<[i32;4]>{
    if ![x,y,w,h,view_w,view_h].iter().all(|v|v.is_finite())||w<16.0||h<10.0||view_w<90.0||view_h<40.0||x+w<=0.0||x>=view_w||y<0.0||y+h>view_h{return None;}
    let side=h.clamp(22.0,32.0);let width=2.0*side+2.0;
    let right=(x+w).min(view_w);let left=if right+4.0+width<=view_w{right+4.0}else{(right-width-3.0).max(x.max(0.0))};
    let top=(y+(h-side)/2.0).clamp(0.0,view_h-side);
    Some([left.round() as i32,top.round() as i32,width.round() as i32,side.round() as i32])
}
pub fn show(app:&tauri::AppHandle,v:&Value){
    let Some((id,url,site))=active(app)else{hide(app);return};
    let token=v.get("token").and_then(Value::as_str).unwrap_or("");
    if blocked(app)||token.is_empty()||token.len()>100||v.get("tabId").and_then(Value::as_u64)!=Some(id as u64)||v.get("origin").and_then(Value::as_str)!=password_vault::origin(&url).ok().as_deref(){hide(app);return;}
    let Some(window)=app.get_window("main")else{hide(app);return};
    let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
    let zoom=app.state::<ZoomState>().0.lock().map(|z|*z).unwrap_or(1.0);
    let (Ok(pos),Ok(size))=(site.position(),site.size())else{hide(app);return};
    let n=|key:&str|v.get("rect").and_then(|r|r.get(key)).and_then(Value::as_f64).unwrap_or(f64::NAN)*zoom;
    let Some(mut rect)=bounds(n("x"),n("y"),n("width"),n("height"),size.width as f64/scale,size.height as f64/scale)else{hide(app);return};
    rect[0]+=(pos.x as f64/scale).round() as i32;rect[1]+=(pos.y as f64/scale).round() as i32;
    let lease=Lease{id,url,token:token.to_owned(),rect,site_rect:[pos.x,pos.y,size.width as i32,size.height as i32]};
    let state=app.state::<State>();
    let same=state.0.lock().map(|s|s.as_ref()==Some(&lease)).unwrap_or(false);
    let position=LogicalPosition::new(rect[0] as f64,rect[1] as f64);
    let size=LogicalSize::new(rect[2] as f64,rect[3] as f64);
    if let Some(view)=app.get_webview(LABEL){
        if !same{let _=view.set_bounds(tauri::Rect{position:position.into(),size:size.into()});let _=view.show();}
        #[cfg(windows)] {
            if !same{if let Ok(hwnd)=window.hwnd(){native_surface::verify(&view,hwnd.0 as isize,rect.map(|v|(v as f64*scale).round() as i32));}}
            native_surface::raise_split_control(&view);
        }
    }else{
        let callback=app.clone();
        let builder=WebviewBuilder::new(LABEL,WebviewUrl::App("login-inline.html".into())).transparent(true)
            .on_navigation(move|url|{
                if url.scheme()=="https"&&url.host_str()==Some("minternet.invalid"){
                    let action=match url.path(){"/login-inline/login"=>"login","/login-inline/edit"=>"edit",_=>return false};
                    smoke_trace(if action=="login"{"native-navigation-login"}else{"native-navigation-edit"});
                    let handle=callback.clone();
                    let _=callback.run_on_main_thread(move||{
                        if blocked(&handle){smoke_trace("native-blocked");hide(&handle);return;}
                        let lease=handle.state::<State>().0.lock().ok().and_then(|s|s.clone());
                        let Some(lease)=lease else{smoke_trace("native-no-lease");return};
                        if active(&handle).is_none_or(|(id,url,_)|id!=lease.id||url!=lease.url){smoke_trace("native-stale-lease");hide(&handle);return;}
                        let token=serde_json::to_string(&lease.token).unwrap_or_else(|_|"\"\"".into());
                        if let Some(chrome)=handle.get_webview("chrome"){
                            if action=="edit"{let _=chrome.set_focus();}
                            let result=chrome.eval(&format!("window.minternetFormSuggestions?.inlineAction('{action}',{token});"));
                            smoke_trace(if result.is_ok(){"native-chrome-dispatched"}else{"native-chrome-eval-error"});
                        }
                    });
                    return false;
                }
                // Only the packaged controls, never navigate to external content.
                (url.scheme()=="tauri"||matches!(url.host_str(),Some("tauri.localhost")|Some("localhost")))&&url.path().ends_with("/login-inline.html")
            });
        let Ok(view)=window.add_child(builder,position,size)else{return};
        #[cfg(windows)] {
            if let Ok(hwnd)=window.hwnd(){native_surface::verify(&view,hwnd.0 as isize,rect.map(|v|(v as f64*scale).round() as i32));}
            native_surface::raise_split_control(&view);
        }
    }
    if let Ok(mut state)=state.0.lock(){*state=Some(lease);};
    #[cfg(windows)] if (235.0..=260.0).contains(&(n("width")/zoom)){smoke_geometry(app);}
}
#[cfg(test)]
#[test]
fn inline_geometry_stays_at_right_edge_and_in_view(){
    assert_eq!(bounds(48.,50.,355.,38.,600.,400.),Some([407,53,66,32]));
    assert_eq!(bounds(48.,50.,355.,38.,430.,400.),Some([334,53,66,32]));
    assert_eq!(bounds(48.,-50.,355.,38.,430.,400.),None);
    assert_eq!(bounds(f64::NAN,50.,355.,38.,430.,400.),None);
}

// Test-only fixed-stage markers. Never log form values or credentials.
pub fn smoke_trace(stage:&str){
    if !std::env::args().any(|a|a=="--minternet-autofill-smoke"){return;}
    use std::io::Write;
    let path=std::env::temp_dir().join(format!("minternet-autofill-{}.inline-trace",std::process::id()));
    if let Ok(mut out)=std::fs::OpenOptions::new().create(true).append(true).open(path){let _=writeln!(out,"{stage}");}
}
#[cfg(windows)]
fn smoke_geometry(app:&tauri::AppHandle){
    if !std::env::args().any(|a|a=="--minternet-autofill-smoke"){return;}
    let root=std::env::temp_dir().join(format!("minternet-autofill-{}",std::process::id()));
    if !root.with_extension("inline-stage").exists()||root.with_extension("inline-ready").exists(){return;}
    let Some(window)=app.get_window("main")else{return};
    let Some(view)=app.get_webview(LABEL)else{return};
    let (Ok(origin),Ok(pos),Ok(size),Ok(hwnd))=(window.inner_position(),view.position(),view.size(),window.hwnd())else{return};
    let expected=[origin.x+pos.x,origin.y+pos.y,size.width as i32,size.height as i32];
    let hwnd=hwnd.0 as isize;
    let actual_view=view.clone();
    let _=view.with_webview(move|native|{
        use windows::Win32::{Foundation::{HWND,RECT},UI::WindowsAndMessaging::{GetWindowRect,IsWindowVisible,GetAncestor,GA_ROOT}};
        let mut badge=HWND::default();
        if unsafe{native.controller().ParentWindow(&mut badge)}.is_err(){return;}
        if !unsafe{IsWindowVisible(badge)}.as_bool()||unsafe{GetAncestor(badge,GA_ROOT)}!=HWND(hwnd as _){return;}
        let mut r=RECT::default();if unsafe{GetWindowRect(badge,&mut r)}.is_err(){return;}
        let actual=[r.left,r.top,r.right-r.left,r.bottom-r.top];
        if actual.iter().zip(expected).any(|(a,b)|(*a-b).abs()>4){smoke_trace("native-bounds-mismatch");return;}
        let [x,y,w,h]=actual;let child=badge.0 as isize;
        if !(30..=160).contains(&w)||!(16..=80).contains(&h){return;}
        let _=actual_view.eval_with_callback(r#"(() => {const buttons=[...document.querySelectorAll('button')];return buttons.length===2&&buttons.every(b=>{const r=b.getBoundingClientRect();return r.width>=16&&r.height>=16&&!!b.getAttribute('aria-label')});})()"#,move|answer|{
            if answer.trim()=="true"{
                let target=json!({"loginX":x+w/4,"editX":x+3*w/4,"y":y+h/2,"width":w,"height":h,"hwnd":hwnd,"child":child});
                let _=std::fs::write(root.with_extension("inline-ready"),target.to_string());
            }
        });
    });
}
