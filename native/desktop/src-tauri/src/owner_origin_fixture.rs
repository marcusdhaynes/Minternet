//! Windows feature-only synthetic owner archive + native WebView2 sender/epoch
//! qualification. No Tauri invoke, actual Chrome/Muse runtime, user profile,
//! arbitrary code/command, external listener, or production registration.
#![cfg(all(windows,feature="owner-origin-ipc-fixture"))]
use super::{Browser,new_sync_id};
use serde::Deserialize;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::{HashMap,HashSet},fs,io::{Cursor,Read,Write},path::{Path,PathBuf},sync::{Arc,Mutex,OnceLock,atomic::{AtomicUsize,Ordering}},time::{Duration,Instant}};
use tauri::{AppHandle,Manager,Webview,WebviewUrl,LogicalPosition,LogicalSize,window::WindowBuilder,webview::{WebviewBuilder,NewWindowResponse,PermissionResponse}};
use windows::core::{BOOL,HSTRING,Interface,IUnknown,PWSTR};
use webview2_com::{WebMessageReceivedEventHandler,NavigationStartingEventHandler,NavigationCompletedEventHandler,FrameCreatedEventHandler,FrameWebMessageReceivedEventHandler,ProfileAddBrowserExtensionCompletedHandler,
 Microsoft::Web::WebView2::Win32::{ICoreWebView2,ICoreWebView2_3,ICoreWebView2_4,ICoreWebView2_13,ICoreWebView2Profile7,ICoreWebView2Frame2,ICoreWebView2WebMessageReceivedEventArgs,COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY}};
const PUBLIC:&str="https://owner-public.test/public.html";
const DENIED:&str="Fixture denied";
const FILES:[&str;5]=["manifest.json","panel.html","panel.js","frame.html","frame.js"];
static TRACE:OnceLock<PathBuf>=OnceLock::new();
static TRACE_COUNT:AtomicUsize=AtomicUsize::new(0);
static TRACE_LOCK:Mutex<()>=Mutex::new(());
fn log(stage:&str){if TRACE_COUNT.fetch_add(1,Ordering::Relaxed)>=128{return}let Some(path)=TRACE.get()else{return};let Ok(_lock)=TRACE_LOCK.lock()else{return};if let Ok(mut f)=fs::OpenOptions::new().create(true).append(true).open(path){let _=writeln!(f,"{stage}");}}
fn archive(bytes:&[u8],pin:&str)->Result<HashMap<String,Vec<u8>>,String>{
 if bytes.is_empty()||bytes.len()>128*1024||pin.len()!=64||format!("{:x}",Sha256::digest(bytes))!=pin{return Err(DENIED.into())}
 let mut zip=zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_|DENIED)?;
 if zip.len()!=FILES.len(){return Err(DENIED.into())}
 let mut out=HashMap::new();
 for i in 0..zip.len(){
  let mut f=zip.by_index(i).map_err(|_|DENIED)?;
  let name=f.name().map_err(|_|DENIED)?.into_owned();
  if !FILES.contains(&name.as_str())||out.contains_key(&name)||f.is_dir()||f.size()==0||f.size()>32*1024||f.unix_mode().is_some_and(|m|m&0o170000!=0&&m&0o170000!=0o100000){return Err(DENIED.into())}
  let mut data=Vec::new();(&mut f).take(32*1024+1).read_to_end(&mut data).map_err(|_|DENIED)?;
  if data.len()>32*1024||data.len() as u64!=f.size(){return Err(DENIED.into())}
  out.insert(name,data);
 }
 let manifest:Value=serde_json::from_slice(out.get("manifest.json").ok_or(DENIED)?).map_err(|_|DENIED)?;
 if manifest!=json!({"manifest_version":3,"name":"Minternet owner IPC synthetic fixture","version":"1.0.0","options_page":"panel.html","permissions":[]}){return Err(DENIED.into())}
 Ok(out)
}
fn stage_archive(root:&Path)->Result<PathBuf,String>{
 let path=PathBuf::from(std::env::var_os("MINTERNET_ORIGIN_ARCHIVE").ok_or(DENIED)?);
 let pin=std::env::var("MINTERNET_ORIGIN_ARCHIVE_SHA256").map_err(|_|DENIED)?;
 if path.extension().and_then(|s|s.to_str())!=Some("mext")||fs::metadata(&path).map_err(|_|DENIED)?.len()>128*1024{return Err(DENIED.into())}
 let bytes=fs::read(path).map_err(|_|DENIED)?;
 let files=archive(&bytes,&pin)?;
 // Exact reviewed archive independently pinned by workflow, not self hash.
 let mut tampered=bytes.clone();tampered[0]^=1;
 if archive(&tampered,&pin).is_ok()||archive(&bytes,&"0".repeat(64)).is_ok(){return Err(DENIED.into())}
 let dir=root.join("owner-package");fs::create_dir(&dir).map_err(|_|DENIED)?;
 for name in FILES{fs::write(dir.join(name),files.get(name).ok_or(DENIED)?).map_err(|_|DENIED)?}
 log("owner-pin-tamper-wrong-pin-passed");Ok(dir)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request{op:String,epoch:String,#[serde(default)] runtime_id:Option<String>}
fn parse_request(args:&ICoreWebView2WebMessageReceivedEventArgs)->Option<(String,Request)>{
 let mut raw=PWSTR::null();unsafe{args.Source(&mut raw).ok()?};
 let from=take(raw)?;
 let mut raw=PWSTR::null();unsafe{args.TryGetWebMessageAsString(&mut raw).ok()?};
 let envelope=take(raw)?;if envelope.len()>512{return None}
 // Wry 0.58.2's preceding top-level native handler expects a string. Use a
 // dedicated non-invoke prefix and exact typed schema, never a generic dispatcher.
 let body=envelope.strip_prefix("minternet-owner-origin-fixture:")?;
 let req=serde_json::from_str::<Request>(body).ok()?;
 if req.op!="read"||req.epoch.len()!=32||!req.epoch.bytes().all(|b|b.is_ascii_hexdigit()){return None}
 Some((from,req))
}
fn take(raw:PWSTR)->Option<String>{
 if raw.is_null(){return None}
 let result=unsafe{raw.to_string().ok()};
 unsafe{windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()))};result
}
fn source(core:&ICoreWebView2)->Option<String>{let mut raw=PWSTR::null();unsafe{core.Source(&mut raw).ok()?};take(raw)}
fn identity(core:&ICoreWebView2)->Option<usize>{core.cast::<IUnknown>().ok().map(|v|v.as_raw() as usize)}
fn post(core:&ICoreWebView2,value:Value)->windows::core::Result<()>{unsafe{core.PostWebMessageAsJson(&HSTRING::from(value.to_string()))}}
struct State{
 marker:PathBuf,browser:Browser,opaque_tab:String,panel_id:Option<usize>,public_id:Option<usize>,
 public_pending:Option<u64>,public_live:bool,panel_seen:bool,public_seen:bool,pending_nav:Option<u64>,epoch:Option<String>,old_epoch:Option<String>,expires:Instant,
 navs:u8,first:bool,second:bool,frame_denied:bool,wrong_denied:bool,stale_denied:bool,revoked:bool,revoked_denied:bool,reload_requested:bool,complete:bool,
}
impl State{
 fn new(marker:PathBuf)->Self{
  let mut b=Browser::new();let id=b.add(false).unwrap();let tab=b.tabs.iter_mut().find(|t|t.id==id).unwrap();
  tab.url=PUBLIC.into();tab.view=Some("owner-native-public".into());
  Self{marker,browser:b,opaque_tab:new_sync_id(),panel_id:None,public_id:None,public_pending:None,public_live:false,panel_seen:false,public_seen:false,pending_nav:None,epoch:None,old_epoch:None,expires:Instant::now()+Duration::from_secs(90),navs:0,first:false,second:false,frame_denied:false,wrong_denied:false,stale_denied:false,revoked:false,revoked_denied:false,reload_requested:false,complete:false}
 }
 fn maybe_finish(&mut self,app:&AppHandle){
  if !self.complete&&self.first&&self.second&&self.frame_denied&&self.wrong_denied&&self.stale_denied&&self.revoked&&self.revoked_denied&&self.navs>=2{
   self.complete=true;let proof=json!({"ok":true,"owner_pin":true,"wrong_pin_denied":true,"tamper_denied":true,"native_sender":true,"frame_denied":true,"actual_public_view":true,"wrong_origin_denied":true,"reload_epoch":true,"stale_denied":true,"revoked_denied":true,"typed_read":true,"official_mv3_install":true,"actual_extension_origin_and_runtime_id":true});
   if fs::write(&self.marker,proof.to_string()).is_err(){log("proof-write-failed");app.exit(1);return}
   log("all-proof-flags-written");let app=app.clone();std::thread::spawn(move||{std::thread::sleep(Duration::from_millis(500));app.exit(0);});
  }
 }
 fn public_read(&self,app:&AppHandle)->Option<Value>{
  let tab=self.browser.tabs.first()?;
  if tab.private||tab.tor||tab.secret_id.is_some()||tab.url!=PUBLIC||tab.view.as_deref()!=Some("owner-native-public"){return None}
  // The actual public controller establishes Source and matching completed navigation in its own native callbacks; every new navigation immediately invalidates the proof. Never synchronously dispatch to a second WebView under this COM callback/state lock.
  if !self.public_live||!self.wrong_denied{return None}
  let _=app;
  Some(json!({"kind":"result","tabs":[{"id":self.opaque_tab,"origin":"https://owner-public.test"}]}))
 }
}
fn register_panel(app:&AppHandle,core:&ICoreWebView2,extension_id:String)->Result<(),String>{
 let panel_uri=format!("chrome-extension://{extension_id}/panel.html");let frame_uri=format!("chrome-extension://{extension_id}/frame.html");
 let id=identity(core).ok_or(DENIED)?;app.state::<Mutex<State>>().lock().map_err(|_|DENIED)?.panel_id=Some(id);
 let owner=app.clone();let handler=NavigationStartingEventHandler::create(Box::new(move|sender,args|{
  let (Some(sender),Some(args))=(sender,args)else{return Ok(())};
  if identity(&sender)!=Some(id){return Ok(())}
  let mut nav=0;unsafe{args.NavigationId(&mut nav)?};
  if let Ok(mut s)=owner.state::<Mutex<State>>().lock(){if let Some(epoch)=s.epoch.take(){s.old_epoch=Some(epoch)}s.pending_nav=Some(nav);log("native-navigation-invalidated-epoch");}
  Ok(())
 }));let mut token=0;unsafe{core.add_NavigationStarting(&handler,&mut token)}.map_err(|_|"register-start")?;
 let owner=app.clone();let committed_uri=panel_uri.clone();let handler=NavigationCompletedEventHandler::create(Box::new(move|sender,args|{
  let (Some(sender),Some(args))=(sender,args)else{return Ok(())};
  if identity(&sender)!=Some(id)||source(&sender).as_deref()!=Some(committed_uri.as_str()){return Ok(())}
  let mut success=BOOL::default();let mut nav=0;
  unsafe{args.IsSuccess(&mut success)?;args.NavigationId(&mut nav)?;}
  if !success.as_bool(){return Ok(())}
  let challenge={let managed=owner.state::<Mutex<State>>();let Ok(mut s)=managed.lock()else{return Ok(())};
   if s.pending_nav!=Some(nav)||s.revoked||Instant::now()>=s.expires{return Ok(())}
   s.pending_nav=None;s.navs=s.navs.saturating_add(1);s.epoch=Some(new_sync_id());
   log("native-committed-fresh-epoch");
   json!({"kind":"challenge","epoch":s.epoch,"stale":s.old_epoch})
  };
  match post(&sender,challenge){Ok(())=>log("native-challenge-posted"),Err(_)=>log("native-challenge-post-failed")};Ok(())
 }));let mut token=0;unsafe{core.add_NavigationCompleted(&handler,&mut token)}.map_err(|_|"register-complete")?;
 let owner=app.clone();let frame_extension_id=extension_id.clone();let frame_handler=FrameCreatedEventHandler::create(Box::new(move|sender,args|{
  let (Some(sender),Some(args))=(sender,args)else{return Ok(())};if identity(&sender)!=Some(id){return Ok(())}
  let frame=unsafe{args.Frame()?}.cast::<ICoreWebView2Frame2>()?;
  let owner=owner.clone();let expected_uri=frame_uri.clone();let expected_id=frame_extension_id.clone();let handler=FrameWebMessageReceivedEventHandler::create(Box::new(move|_,args|{
   if let Some(args)=args{if let Some((from,request))=parse_request(&args){if from==expected_uri&&request.runtime_id.as_deref()==Some(expected_id.as_str()){
      if let Ok(mut s)=owner.state::<Mutex<State>>().lock(){s.frame_denied=true;log("native-frame-request-denied");s.maybe_finish(&owner);}
   }}}
   // No frame handler ever dispatches a tool or returns a capability.
   Ok(())
  }));let mut token=0;unsafe{frame.add_WebMessageReceived(&handler,&mut token)?};Ok(())
 }));let mut token=0;unsafe{core.cast::<ICoreWebView2_4>().map_err(|_|DENIED)?.add_FrameCreated(&frame_handler,&mut token)}.map_err(|_|"register-frame")?;
 let owner=app.clone();let handler=WebMessageReceivedEventHandler::create(Box::new(move|sender,args|{
  let (Some(sender),Some(args))=(sender,args)else{return Ok(())};
  let Some((from,request))=parse_request(&args)else{log("native-panel-parse-denied");return Ok(())};
  if identity(&sender)!=Some(id)||from!=panel_uri||source(&sender).as_deref()!=Some(panel_uri.as_str())||request.runtime_id.as_deref()!=Some(extension_id.as_str()){log("native-panel-sender-or-extension-id-denied");return Ok(())}
  let(mut response,mut reload)=(None,false);
  {
   let managed=owner.state::<Mutex<State>>();let Ok(mut s)=managed.lock()else{return Ok(())};
   if !s.panel_seen{s.panel_seen=true;log("native-panel-top-message-observed");}
   if s.panel_id!=Some(id)||Instant::now()>=s.expires||s.pending_nav.is_some(){return Ok(())}
   if s.revoked{s.revoked_denied=true;log("native-revoked-request-denied");s.maybe_finish(&owner);return Ok(())}
   if s.epoch.as_deref()!=Some(request.epoch.as_str()){
    if s.old_epoch.as_deref()==Some(request.epoch.as_str())&&s.navs>=2{s.stale_denied=true;log("native-stale-request-denied");return Ok(())}
    // Fixed invalid probe only requests redelivery of an already-committed native challenge; never records a read/grant.
    if request.epoch=="00000000000000000000000000000000"&&s.epoch.is_some(){response=Some(json!({"kind":"challenge","epoch":s.epoch,"stale":s.old_epoch}));log("native-challenge-redelivery");}
   }else if let Some(result)=s.public_read(&owner){
    if s.navs==1{
     if !s.first{s.first=true;log("native-first-scoped-read");response=Some(result)}
     if s.frame_denied&&s.wrong_denied&&!s.reload_requested{s.reload_requested=true;reload=true}
    }else if s.navs>=2&&s.stale_denied{
     s.second=true;s.revoked=true;log("native-second-scoped-read-then-revoke");
     response=Some(json!({"kind":"revoked"}));
    }
   }
  }
  if let Some(response)=response{post(&sender,response)?}
  if reload{unsafe{sender.Reload()?}}
  Ok(())
 }));let mut token=0;unsafe{core.add_WebMessageReceived(&handler,&mut token)}.map_err(|_|"register-panel")?;
 Ok(())
}
fn register_public(app:&AppHandle,core:&ICoreWebView2)->Result<(),String>{
 let id=identity(core).ok_or(DENIED)?;app.state::<Mutex<State>>().lock().map_err(|_|DENIED)?.public_id=Some(id);
 let owner=app.clone();let start=NavigationStartingEventHandler::create(Box::new(move|sender,args|{
  if let(Some(sender),Some(args))=(sender,args){if identity(&sender)==Some(id){let mut nav=0;unsafe{args.NavigationId(&mut nav)?};if let Ok(mut s)=owner.state::<Mutex<State>>().lock(){s.public_live=false;s.wrong_denied=false;s.public_pending=Some(nav);log("native-public-navigation-invalidated");}}}Ok(())
 }));let mut token=0;unsafe{core.add_NavigationStarting(&start,&mut token)}.map_err(|_|"register-public-start")?;
 let owner=app.clone();let completed=NavigationCompletedEventHandler::create(Box::new(move|sender,args|{
  if let(Some(sender),Some(args))=(sender,args){if identity(&sender)==Some(id){let mut nav=0;let mut success=BOOL::default();unsafe{args.NavigationId(&mut nav)?;args.IsSuccess(&mut success)?};let exact=source(&sender).as_deref()==Some(PUBLIC);if let Ok(mut s)=owner.state::<Mutex<State>>().lock(){s.public_live=success.as_bool()&&exact&&s.public_pending==Some(nav);s.public_pending=None;log(if s.public_live{"native-public-committed"}else{"native-public-commit-denied"});}}}Ok(())
 }));let mut token=0;unsafe{core.add_NavigationCompleted(&completed,&mut token)}.map_err(|_|"register-public-complete")?;
 let owner=app.clone();let handler=WebMessageReceivedEventHandler::create(Box::new(move|sender,args|{
  if let(Some(sender),Some(args))=(sender,args){if let Some((from,_))=parse_request(&args){
   if identity(&sender)==Some(id)&&from==PUBLIC&&source(&sender).as_deref()==Some(PUBLIC){
    if let Ok(mut s)=owner.state::<Mutex<State>>().lock(){if !s.public_seen{s.public_seen=true;log("native-public-top-message-observed");}if s.public_id==Some(id)&&s.public_live&&!s.wrong_denied{s.wrong_denied=true;log("native-public-wrong-origin-denied");s.maybe_finish(&owner);}}
   }
  }else{log("native-public-parse-denied");}}
  // Ordinary public tab has no tool dispatch, regardless of payload.
  Ok(())
 }));let mut token=0;unsafe{core.add_WebMessageReceived(&handler,&mut token)}.map_err(|_|"register-public")?;Ok(())
}
fn attach(app:&AppHandle,view:&Webview,folder:PathBuf,target:Option<Arc<Mutex<Option<String>>>>)->Result<(),String>{
 let owner=app.clone();
 view.with_webview(move|native|{
  let result=(||->Result<(),String>{
   let core=unsafe{native.controller().CoreWebView2()}.map_err(|_|"core unavailable")?;
   if let Some(target)=target{
    let profile=unsafe{core.cast::<ICoreWebView2_13>().map_err(|_|DENIED)?.Profile()}.map_err(|_|DENIED)?.cast::<ICoreWebView2Profile7>().map_err(|_|"extension API unavailable")?;
    let owner=owner.clone();let core=core.clone();
    let handler=ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move|status,extension|{
     let installed=(||->Result<(),String>{
      status.map_err(|_|"official MV3 install failed")?;
      let ext=extension.ok_or("official extension handle missing")?;
      let mut raw=PWSTR::null();let mut enabled=BOOL::default();
      unsafe{ext.Id(&mut raw)}.map_err(|_|"extension id unavailable")?;
      let id=take(raw).ok_or("extension id unavailable")?;
      unsafe{ext.IsEnabled(&mut enabled)}.map_err(|_|"extension enabled unavailable")?;
      if !enabled.as_bool()||id.len()!=32||!id.bytes().all(|b|(b'a'..=b'p').contains(&b)){return Err("official extension identity invalid".into())}
      let uri=format!("chrome-extension://{id}/panel.html");
      *target.lock().map_err(|_|DENIED)?=Some(uri.clone());
      register_panel(&owner,&core,id)?;
      log("official-mv3-installed-id-enabled");
      unsafe{core.Navigate(&HSTRING::from(uri))}.map_err(|_|"extension page navigate failed")?;
      Ok(())
     })();
     if let Err(stage)=installed{log(&stage);owner.exit(1)}
     Ok(())
    }));
    unsafe{profile.AddBrowserExtension(&HSTRING::from(folder.as_path()),&handler)}.map_err(|_|"official extension install dispatch failed")?;
    log("official-mv3-install-dispatched");
   }else{
    let folder=folder.to_str().ok_or(DENIED)?;
    let mapping=core.cast::<ICoreWebView2_3>().map_err(|_|"mapping unsupported")?;
    unsafe{mapping.SetVirtualHostNameToFolderMapping(&HSTRING::from("owner-public.test"),&HSTRING::from(folder),COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY)}.map_err(|_|"mapping failed")?;
    register_public(&owner,&core)?;log("native-public-attached");
    unsafe{core.Navigate(&HSTRING::from(PUBLIC))}.map_err(|_|"navigate failed")?;
   }
   Ok(())
  })();
  if let Err(stage)=result{log(&stage);owner.exit(1)}
 }).map_err(|_|"with-webview failed".into())
}
fn builder(label:&str,target:Arc<Mutex<Option<String>>>,root:&Path,panel:bool)->WebviewBuilder<tauri::Wry>{
 WebviewBuilder::new(label,WebviewUrl::External(tauri::Url::parse("about:blank").unwrap())).data_directory(root.join(label))
  .browser_extensions_enabled(panel)
  .on_navigation(move|u|u.as_str()=="about:blank"||target.lock().ok().and_then(|v|v.clone()).as_deref()==Some(u.as_str()))
  .on_document_title_changed(move|_,title|{if title=="fixture:panel-script-ready"{log("panel-script-ready")}else if title=="fixture:public-script-ready"{log("public-script-ready")}else if title=="fixture:ipc-missing"{log("fixture-ipc-missing")}})
  .on_new_window(|_,_|NewWindowResponse::Deny).on_permission_request(|_,_|PermissionResponse::Deny).disable_drag_drop_handler()
}
pub(super) fn run()->Result<(),String>{
 if std::env::var("MINTERNET_OWNER_ORIGIN_FIXTURE").ok().as_deref()!=Some("synthetic-only"){return Err(DENIED.into())}
 let runner=PathBuf::from(std::env::var_os("RUNNER_TEMP").ok_or(DENIED)?).canonicalize().map_err(|_|DENIED)?;
 let marker=runner.join("owner-origin-proof.json");let trace=runner.join("owner-origin-trace.txt");
 if marker.exists()||trace.exists(){return Err(DENIED.into())}TRACE.set(trace).map_err(|_|DENIED)?;
 std::panic::set_hook(Box::new(|_|log("fixture-panic")));
 let root=runner.join(format!("minternet-owner-origin-{}",new_sync_id()));fs::create_dir(&root).map_err(|_|DENIED)?;
 let package=stage_archive(&root)?;
 let public=root.join("ordinary-public");fs::create_dir(&public).map_err(|_|DENIED)?;
 fs::write(public.join("public.html"),include_bytes!("../owner-origin-public/public.html")).map_err(|_|DENIED)?;
 fs::write(public.join("public.js"),include_bytes!("../owner-origin-public/public.js")).map_err(|_|DENIED)?;
 let data=root.clone();
 tauri::Builder::default().manage(Mutex::new(State::new(marker)))
  .setup(move|app|{
   if app.config().identifier!="app.minternet.owneroriginfixture"{return Err(std::io::Error::other("wrong fixture config").into())}
   let win=WindowBuilder::new(app,"owner-origin-window").title("Owner native origin fixture").inner_size(900.0,500.0).build()?;
   let public_view=win.add_child(builder("owner-native-public",Arc::new(Mutex::new(Some(PUBLIC.into()))),&data,false),LogicalPosition::new(0.0,0.0),LogicalSize::new(450.0,500.0))?;
   attach(app.handle(),&public_view,public.clone(),None).map_err(std::io::Error::other)?;
   let target=Arc::new(Mutex::new(None));
   let panel_view=win.add_child(builder("owner-native-panel",target.clone(),&data,true),LogicalPosition::new(450.0,0.0),LogicalSize::new(450.0,500.0))?;
   attach(app.handle(),&panel_view,package.clone(),Some(target)).map_err(std::io::Error::other)?;
   Ok(())
  }).run(tauri::generate_context!("owner-origin-fixture/tauri.conf.json")).map_err(|_|DENIED.to_owned())?;
 let _=fs::remove_dir_all(root);Ok(())
}
