//! Feature-gated Windows synthetic UI fixture. Separate app identifier and
//! fresh explicit WebView data dirs, no normal Minternet startup/profile.
use super::extension_browser_bridge::integrated_pipe_tests::Harness;
use super::owner_companion_transport::FixtureMode;
use serde::Deserialize;
use serde_json::{json,Value};
use std::{path::{Path,PathBuf},sync::Mutex,time::Duration};
use tauri::{Manager,WebviewUrl,LogicalPosition,LogicalSize,AppHandle,Webview,window::WindowBuilder,webview::{WebviewBuilder,NewWindowResponse,PermissionResponse}};

const DENIED:&str="Fixture request denied";
#[derive(Clone,Copy,Deserialize)]
#[serde(rename_all="kebab-case")]
enum Action{Status,Grant,Read,Preview,Approve,Commit,Revoke,ProbeAfterRevoke}
struct State{
    harness:Option<Harness>,phase:u8,list:Option<Value>,proposal:Option<String>,
    denied_site:bool,denied_panel_approve:bool,marker:PathBuf,complete:bool,
}
impl State{
    fn new(marker:PathBuf)->Self{Self{harness:None,phase:0,list:None,proposal:None,denied_site:false,denied_panel_approve:false,marker,complete:false}}
    fn maybe_finish(&mut self,app:&AppHandle)->Result<(),String>{
        if self.phase==7&&self.denied_site&&self.denied_panel_approve&&!self.complete{
            self.complete=true;
            let result=json!({"ok":true,"native_webview_binding":true,"real_pipe":true,
                "synthetic_browser_model":true,"operator_grant":true,"scoped_read":true,
                "local_approval":true,"model_activation":true,"revoke":true,
                "wrong_label_denied":true,"panel_self_approval_denied":true});
            std::fs::write(&self.marker,result.to_string()).map_err(|_|DENIED)?;
            let handle=app.clone();std::thread::spawn(move||{std::thread::sleep(Duration::from_millis(500));handle.exit(0);});
        }
        Ok(())
    }
}
fn exact_local(view:&Webview,path:&str)->bool{
    view.url().ok().is_some_and(|u|u.scheme()=="http"&&u.host_str()==Some("tauri.localhost")&&
      u.port().is_none()&&u.username().is_empty()&&u.password().is_none()&&u.path()==path&&u.query().is_none()&&u.fragment().is_none())
}
#[tauri::command]
fn fixture_bridge(webview:Webview,app:AppHandle,action:Action)->Result<Value,String>{
    // Two independent app-owned local contexts, and deliberately ineligible
    // third view used to prove that the command cannot be borrowed by a page.
    let operator=webview.label()=="owner-fixture-operator"&&exact_local(&webview,"/operator.html");
    let panel=webview.label()=="owner-fixture-panel"&&exact_local(&webview,"/panel.html");
    let site=webview.label()=="owner-fixture-untrusted"&&exact_local(&webview,"/untrusted.html");
    let managed=app.state::<Mutex<State>>();let mut s=managed.lock().map_err(|_|DENIED)?;
    if site{
        s.denied_site=true;s.maybe_finish(&app)?;return Err(DENIED.into())
    }
    if !operator&&!panel{return Err(DENIED.into())}
    if panel&&matches!(action,Action::Grant|Action::Approve|Action::Revoke){
        s.denied_panel_approve=true;s.maybe_finish(&app)?;return Err(DENIED.into())
    }
    match action{
        Action::Status=>Ok(json!({"phase":s.phase})),
        Action::Grant if operator&&s.phase==0=>{
            let h=Harness::new(FixtureMode::Integrated);
            if !h.active_other(){return Err(DENIED.into())}
            s.harness=Some(h);s.phase=1;Ok(json!({"ok":true}))
        }
        Action::Read if panel&&s.phase==1=>{
            let list=s.harness.as_mut().ok_or(DENIED)?.child_list()?;
            if list["tabs"].as_array().map(Vec::len)!=Some(1)||list["tabs"][0]["origin"]!="https://example.test"{return Err(DENIED.into())}
            // Only redacted native list/opaque ids, never saved URLs or profile.
            s.list=Some(list.clone());s.phase=2;Ok(list)
        }
        Action::Preview if panel&&s.phase==2=>{
            let list=s.list.clone().ok_or(DENIED)?;
            let h=s.harness.as_mut().ok_or(DENIED)?;
            let proposal=h.offer_eligible(&list)?;
            if !h.active_other(){return Err(DENIED.into())}
            s.proposal=Some(proposal);s.phase=3;Ok(json!({"pending":true}))
        }
        Action::Approve if operator&&s.phase==3=>{
            let id=s.proposal.clone().ok_or(DENIED)?;
            s.harness.as_mut().ok_or(DENIED)?.approve_local(&id)?;
            s.phase=4;Ok(json!({"ok":true}))
        }
        Action::Commit if panel&&s.phase==4=>{
            let id=s.proposal.take().ok_or(DENIED)?;
            let h=s.harness.as_mut().ok_or(DENIED)?;h.commit(&id)?;
            if !h.active_good(){return Err(DENIED.into())}
            s.phase=5;Ok(json!({"ok":true}))
        }
        Action::Revoke if operator&&s.phase==5=>{
            s.harness.as_mut().ok_or(DENIED)?.revoke();s.phase=6;Ok(json!({"ok":true}))
        }
        Action::ProbeAfterRevoke if panel&&s.phase==6=>{
            if s.harness.as_mut().ok_or(DENIED)?.child_list().is_ok(){return Err(DENIED.into())}
            s.phase=7;s.maybe_finish(&app)?;Err(DENIED.into())
        }
        _=>Err(DENIED.into())
    }
}
fn local_child(label:&str,file:&str,root:&Path)->WebviewBuilder<tauri::Wry>{
    let path=format!("/{file}");
    WebviewBuilder::new(label,WebviewUrl::App(file.into()))
        .data_directory(root.join(label))
        .on_navigation(move|u|u.scheme()=="http"&&u.host_str()==Some("tauri.localhost")&&u.path()==path&&u.query().is_none()&&u.fragment().is_none())
        .on_new_window(|_,_|NewWindowResponse::Deny)
        .on_permission_request(|_,_|PermissionResponse::Deny)
        .disable_drag_drop_handler()
}
pub(super) fn run()->Result<(),String>{
    if std::env::var("MINTERNET_OWNER_UI_FIXTURE").ok().as_deref()!=Some("synthetic-only"){return Err(DENIED.into())}
    let runner=PathBuf::from(std::env::var_os("RUNNER_TEMP").ok_or(DENIED)?).canonicalize().map_err(|_|DENIED)?;
    let root=runner.join(format!("minternet-owner-ui-{}",super::new_sync_id()));
    std::fs::create_dir(&root).map_err(|_|DENIED)?;
    // Marker location is generated in RUNNER_TEMP by workflow; no arbitrary
    // path from web content. Require absolute root in test runner only.
    let marker=runner.join("owner-companion-ui-proof.json");
    if marker.exists(){return Err(DENIED.into())}
    let data_root=root.clone();
    tauri::Builder::default()
        .manage(Mutex::new(State::new(marker)))
        .invoke_handler(tauri::generate_handler![fixture_bridge])
        .setup(move|app|{
            let window=WindowBuilder::new(app,"owner-fixture-window").title("Minternet isolated companion fixture").inner_size(970.0,500.0).build()?;
            window.add_child(local_child("owner-fixture-operator","operator.html",&data_root),LogicalPosition::new(0.0,0.0),LogicalSize::new(320.0,500.0))?;
            window.add_child(local_child("owner-fixture-untrusted","untrusted.html",&data_root),LogicalPosition::new(320.0,0.0),LogicalSize::new(320.0,500.0))?;
            window.add_child(local_child("owner-fixture-panel","panel.html",&data_root),LogicalPosition::new(640.0,0.0),LogicalSize::new(330.0,500.0))?;
            Ok(())
        })
        .run(tauri::generate_context!("owner-fixture.conf.json"))
        .map_err(|_|DENIED.to_owned())?;
    let _=std::fs::remove_dir_all(root);
    Ok(())
}
