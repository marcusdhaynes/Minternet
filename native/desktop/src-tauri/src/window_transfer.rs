// Cross-process window docking. Only the packaged chrome can initiate a move.
// The per-user rendezvous directory contains geometry and a random capability,
// never page data. Tab data travels over a bounded loopback connection.
use super::*;
use std::{io::{Read,Write},net::{TcpListener,TcpStream,SocketAddr,Ipv4Addr},sync::mpsc};

#[derive(Clone,Serialize,Deserialize)]
struct Endpoint {
    pid:u32, token:String, port:u16,
    x:f64,y:f64,scale:f64,left:f64,right:f64,top:f64,bottom:f64,
}
impl Endpoint {
    fn hit(&self,x:f64,y:f64)->bool {
        let x=(x-self.x)/self.scale;
        let y=(y-self.y)/self.scale;
        self.scale>0.0 && x>=self.left && x<=self.right && y>=self.top && y<=self.bottom
    }
}
#[derive(Clone,Serialize,Deserialize)]
struct MovingTab {
    url:String,title:String,history:Vec<String>,at:usize,pinned:bool,sync_id:String,
}
#[derive(Serialize,Deserialize)]
struct Request { token:String,tabs:Vec<MovingTab>,x:f64,replace_blank:bool }
#[derive(Default)]
pub(super) struct TransferState {
    endpoint:Mutex<Option<Endpoint>>,
    busy:AtomicBool,
}
fn folder(app:&tauri::AppHandle)->Result<PathBuf,String>{
    let dir=app.path().app_data_dir().map_err(|e|e.to_string())?.join("window-transfer-v1");
    std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir,std::fs::Permissions::from_mode(0o700)).map_err(|e|e.to_string())?;
    }
    Ok(dir)
}
fn registry_path(app:&tauri::AppHandle)->Result<PathBuf,String>{
    Ok(folder(app)?.join(format!("{}.json",std::process::id())))
}
fn endpoints(app:&tauri::AppHandle)->Vec<Endpoint>{
    let Ok(dir)=folder(app) else{return vec![]};
    std::fs::read_dir(dir).ok().into_iter().flatten().flatten().filter_map(|entry|{
        if entry.path().extension()?.to_str()? != "json" || entry.metadata().ok()?.len()>4096{return None;}
        let endpoint:Endpoint=serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()?;
        if endpoint.pid==std::process::id()||endpoint.port==0||endpoint.token.len()!=32||
            !endpoint.scale.is_finite()||endpoint.scale<=0.0{return None;}
        Some(endpoint)
    }).collect()
}
pub(super) fn geometry(app:&tauri::AppHandle,strip:Option<&Value>){
    let Some(window)=app.get_window("main") else{return};
    // These native APIs may pump window messages. Never hold the endpoint
    // mutex across them, especially while a real HWND is being resized.
    let (Ok(pos),Ok(scale))=(window.inner_position(),window.scale_factor()) else{return};
    let minimized=window.is_minimized().unwrap_or(false);
    let state=app.state::<TransferState>();
    let Ok(mut slot)=state.endpoint.lock() else{return};
    let Some(endpoint)=slot.as_mut() else{return};
    if let Some(strip)=strip {
        let get=|key|strip.get(key).and_then(Value::as_f64).filter(|n|n.is_finite());
        if let (Some(l),Some(r),Some(t),Some(b))=(get("left"),get("right"),get("top"),get("bottom")){
            if l>=0.0&&r>=l&&t>=0.0&&b>=t&&b<=80.0{
                endpoint.left=l;endpoint.right=r;endpoint.top=t;endpoint.bottom=b;
            }
        }
    }
    endpoint.x=pos.x as f64;endpoint.y=pos.y as f64;endpoint.scale=scale;
    if minimized{endpoint.bottom=-1.0;}else if endpoint.bottom<0.0{endpoint.bottom=22.0;}
    let Ok(path)=registry_path(app) else{return};
    if let Ok(bytes)=serde_json::to_vec(endpoint){
        let _=std::fs::write(path,bytes);
    }
}
pub(super) fn cleanup(app:&tauri::AppHandle){
    if let Ok(path)=registry_path(app){let _=std::fs::remove_file(path);}
}
fn valid_address(url:&str)->bool{url==HOME||valid_browser_window_url(url).is_ok()}
fn valid_tab(tab:&MovingTab)->bool{
    tab.url.len()<=16384 && valid_address(&tab.url)&&tab.title.len()<=16384&&
    tab.sync_id.len()<=128&&tab.history.len()<=256&&tab.at<tab.history.len()&&
    tab.history.iter().all(|url|url.len()<=16384&&valid_address(url))
}
fn read_packet(stream:&mut TcpStream)->Result<Request,String>{
    let mut size=[0;4];
    stream.read_exact(&mut size).map_err(|e|e.to_string())?;
    let size=u32::from_be_bytes(size) as usize;
    if size==0||size>2_000_000{return Err("Invalid tab transfer size".into());}
    let mut bytes=vec![0;size];
    stream.read_exact(&mut bytes).map_err(|e|e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e|e.to_string())
}
pub(super) fn start(app:&tauri::AppHandle){
    if std::env::args().any(|a|a.starts_with("--minternet-")&&(a.ends_with("-smoke")||a.ends_with("-reopen"))){return;}
    let Ok(listener)=TcpListener::bind((Ipv4Addr::LOCALHOST,0)) else{return};
    let Ok(address)=listener.local_addr() else{return};
    let token=new_sync_id();
    let endpoint=Endpoint{pid:std::process::id(),token:token.clone(),port:address.port(),
        x:0.0,y:0.0,scale:1.0,left:25.0,right:0.0,top:0.0,bottom:22.0};
    if let Ok(mut slot)=app.state::<TransferState>().endpoint.lock(){*slot=Some(endpoint);}
    geometry(app,None);
    let handle=app.clone();
    std::thread::spawn(move||{
        for accepted in listener.incoming(){
            let Ok(mut stream)=accepted else{break};
            let _=stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _=stream.set_write_timeout(Some(Duration::from_secs(2)));
            let Ok(request)=read_packet(&mut stream) else{continue};
            if request.token!=token||!request.x.is_finite()||request.tabs.is_empty()||
                request.tabs.len()>100||!request.tabs.iter().all(valid_tab){continue;}
            let (tx,rx)=mpsc::sync_channel(1);
            let target=handle.clone();
            if handle.run_on_main_thread(move||{
                let accepted=receive(&target,request).is_ok();
                let _=tx.send(accepted);
            }).is_err(){continue;}
            // Don't time out after accepting ownership: the sender keeps its
            // original tabs unless it receives a positive acknowledgement.
            let accepted=rx.recv().unwrap_or(false);
            let _=stream.write_all(&[u8::from(accepted)]);
        }
    });
}
fn receive(app:&tauri::AppHandle,request:Request)->Result<(),String>{
    let (ids,selected)={
        let state=app.state::<Mutex<Browser>>();
        let mut b=state.lock().map_err(|e|e.to_string())?;
        let replace=request.replace_blank&&is_spawned_browser_window()&&
            b.tabs.len()==1&&b.tabs[0].url==HOME&&!b.tabs[0].private&&b.tabs[0].view.is_none();
        if !has_tab_capacity(b.tabs.len()-(if replace{1}else{0}),request.tabs.len(),b.tab_limit){
            return Err("Destination tab limit reached".into());
        }
        if replace{b.tabs.clear();b.active_id=0;}
        let mut ids=Vec::new();
        for incoming in request.tabs{
            let id=b.add(false)?;
            let tab=b.tabs.last_mut().ok_or("Missing transferred tab")?;
            tab.url=incoming.url;tab.title=incoming.title;tab.history=incoming.history;
            tab.at=incoming.at;tab.pinned=incoming.pinned;tab.sync_id=incoming.sync_id;
            ids.push(id);
        }
        (ids,b.active_id)
    };
    // Commit model ownership before reloading the selected page, so a renderer
    // failure cannot silently discard a successfully transferred tab.
    // Destination must retain the transfer in its own checkpoint before ACK.
    // If storage fails, source remains intact rather than losing transferred tabs.
    save_session_checkpoint(app)?;
    invalidate_layout(app);
    notify(app);
    if let Some(chrome)=app.get_webview("chrome"){
        let ids=serde_json::to_string(&ids).unwrap_or_else(|_|"[]".into());
        let _=chrome.eval(&format!("window.minternetGroups?.placeTransferred({ids},{});",request.x));
    }
    let handle=app.clone();
    let _=app.run_on_main_thread(move||{
        if selected!=0{let _=activated(&handle);}
        let _=save_pinned(&handle);
        if let Some(window)=handle.get_window("main"){let _=window.set_focus();}
    });
    Ok(())
}
fn send(endpoint:&Endpoint,tabs:Vec<MovingTab>,x:f64,replace_blank:bool)->Result<(),String>{
    let addr=SocketAddr::from((Ipv4Addr::LOCALHOST,endpoint.port));
    let mut stream=TcpStream::connect_timeout(&addr,Duration::from_millis(400)).map_err(|e|e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(3))).map_err(|e|e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e|e.to_string())?;
    let request=Request{token:endpoint.token.clone(),tabs,x,replace_blank};
    let bytes=serde_json::to_vec(&request).map_err(|e|e.to_string())?;
    if bytes.len()>2_000_000{return Err("Too many tabs to move at once".into());}
    stream.write_all(&(bytes.len() as u32).to_be_bytes()).and_then(|_|stream.write_all(&bytes)).map_err(|e|e.to_string())?;
    let mut ack=[0];
    stream.read_exact(&mut ack).map_err(|e|e.to_string())?;
    if ack[0]!=1{return Err("Destination could not accept the tabs".into());}
    Ok(())
}
fn toast(app:&tauri::AppHandle,message:&str){
    if let Some(chrome)=app.get_webview("chrome"){
        let msg=serde_json::to_string(message).unwrap_or_default();
        let _=chrome.eval(&format!("window.minternetToast?.({msg});"));
    }
}
fn capture(app:&tauri::AppHandle,ids:&[u32])->Result<Vec<MovingTab>,String>{
    let state=app.state::<Mutex<Browser>>();
    let b=state.lock().map_err(|e|e.to_string())?;
    if ids.is_empty()||ids.len()>100{return Err("Select up to 100 tabs to move.".into());}
    let mut result=Vec::new();
    for id in ids{
        let tab=b.tabs.iter().find(|t|t.id==*id).ok_or("Tab already closed")?;
        if tab.private||tab.tor||tab.secret_id.is_some(){
            return Err("Private, Tor and Secret tabs stay in their original window to protect their isolated sessions.".into());
        }
        let mut history=tab.history.clone();
        if history.len()>256{history=vec![tab.url.clone()];}
        let at=if history.len()==1{0}else{tab.at};
        let moving=MovingTab{url:tab.url.clone(),title:tab.title.clone(),
            history,at,pinned:tab.pinned,sync_id:tab.sync_id.clone()};
        if !valid_tab(&moving){return Err("This tab cannot be moved to another window.".into());}
        result.push(moving);
    }
    Ok(result)
}
fn remove_source(app:&tauri::AppHandle,ids:&[u32],close_window:bool){
    let labels={
        let state=app.state::<Mutex<Browser>>();
        let Ok(mut b)=state.lock() else{return};
        let labels=b.tabs.iter().filter(|t|ids.contains(&t.id)).filter_map(|t|t.view.clone()).collect::<Vec<_>>();
        b.tabs.retain(|t|!ids.contains(&t.id));
        if ids.contains(&b.active_id){b.active_id=b.tabs.last().map(|t|t.id).unwrap_or(0);}
        labels
    };
    for label in labels{if let Some(view)=app.get_webview(&label){let _=view.close();}}
    prune_splits(app);
    let _=save_pinned(app);
    let _=activated(app);
    notify(app);
    let _=save_session(app);
    if close_window&&app.state::<Mutex<Browser>>().lock().map(|b|b.tabs.is_empty()).unwrap_or(false){
        if let Some(window)=app.get_window("main"){let _=window.close();}
    }
}
fn choose_target(app:&tauri::AppHandle,x:f64,y:f64)->Option<Endpoint>{
    endpoints(app).into_iter().filter(|endpoint|endpoint.hit(x,y))
        .min_by(|a,b| ((x-a.x).abs()+(y-a.y).abs()).total_cmp(&((x-b.x).abs()+(y-b.y).abs())))
}
pub(super) fn move_tabs(app:&tauri::AppHandle,ids:Vec<u32>,x:f64,y:f64,whole_window:bool){
    let target=choose_target(app,x,y);
    if whole_window&&target.is_none(){return;}
    let state=app.state::<TransferState>();
    if state.busy.swap(true,Ordering::AcqRel){return;}
    refresh_session_urls(app);
    let tabs=match capture(app,&ids){Ok(tabs)=>tabs,Err(err)=>{
        state.busy.store(false,Ordering::Release);toast(app,&err);return;
    }};
    let handle=app.clone();
    std::thread::spawn(move||{
        let result=(||{
            if let Some(endpoint)=target{
                let local_x=(x-endpoint.x)/endpoint.scale;
                return send(&endpoint,tabs,local_x,false);
            }
            let exe=std::env::current_exe().map_err(|e|e.to_string())?;
            let child=std::process::Command::new(exe).arg("--minternet-transfer-window")
                .spawn().map_err(|e|e.to_string())?;
            let deadline=Instant::now()+Duration::from_secs(20);
            while Instant::now()<deadline{
                if let Some(endpoint)=endpoints(&handle).into_iter().find(|e|e.pid==child.id()){
                    return send(&endpoint,tabs,0.0,true);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err("New Minternet window did not become ready; original tabs kept.".into())
        })();
        let callback=handle.clone();
        let _=handle.run_on_main_thread(move||{
            callback.state::<TransferState>().busy.store(false,Ordering::Release);
            match result{
                Ok(())=>remove_source(&callback,&ids,true),
                Err(err)=>toast(&callback,&format!("Could not move tabs: {err}")),
            }
        });
    });
}
pub(super) fn drop_local(app:&tauri::AppHandle,ids:Vec<u32>,x:f64,y:f64){
    let Some(window)=app.get_window("main") else{return};
    let (Ok(pos),Ok(scale),Ok((w,h)))=(window.inner_position(),window.scale_factor(),dimensions(&window)) else{return};
    if x>=0.0&&x<=w&&y>=0.0&&y<=h{return;}
    move_tabs(app,ids,pos.x as f64+x*scale,pos.y as f64+y*scale,false);
}
#[cfg(windows)]
pub(super) fn watch_tab_drag(app:&tauri::AppHandle,ids:Vec<u32>){
    let handle=app.clone();
    std::thread::spawn(move||{
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON,VK_ESCAPE};
        let deadline=Instant::now()+Duration::from_secs(30);
        loop{
            std::thread::sleep(Duration::from_millis(16));
            if Instant::now()>deadline||unsafe{GetAsyncKeyState(VK_ESCAPE.0 as i32)}<0{return;}
            if unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}>=0{
                let mut point=POINT::default();
                if unsafe{GetCursorPos(&mut point)}.is_err(){return;}
                let callback=handle.clone();
                let _=handle.run_on_main_thread(move||{
                    let Some(window)=callback.get_window("main") else{return};
                    let (Ok(pos),Ok(scale))=(window.inner_position(),window.scale_factor()) else{return};
                    drop_local(&callback,ids,(point.x-pos.x) as f64/scale,(point.y-pos.y) as f64/scale);
                });
                return;
            }
        }
    });
}
#[cfg(not(windows))]
pub(super) fn watch_tab_drag(_app:&tauri::AppHandle,_ids:Vec<u32>){}
#[cfg(windows)]
pub(super) fn watch_window_drag(app:&tauri::AppHandle){
    let handle=app.clone();
    std::thread::spawn(move||{
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON,VK_ESCAPE};
        let deadline=Instant::now()+Duration::from_secs(30);
        loop{
            std::thread::sleep(Duration::from_millis(20));
            if Instant::now()>deadline||unsafe{GetAsyncKeyState(VK_ESCAPE.0 as i32)}<0{return;}
            if unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}>=0{
                let mut point=POINT::default();
                if unsafe{GetCursorPos(&mut point)}.is_err(){return;}
                let callback=handle.clone();
                let _=handle.run_on_main_thread(move||{
                    let ids=callback.state::<Mutex<Browser>>().lock().map(|b|b.tabs.iter().map(|t|t.id).collect()).unwrap_or_default();
                    move_tabs(&callback,ids,point.x as f64,point.y as f64,true);
                });
                return;
            }
        }
    });
}
#[cfg(not(windows))]
pub(super) fn watch_window_drag(_app:&tauri::AppHandle){}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn scaled_negative_monitor_strip(){
        let e=Endpoint{pid:1,token:String::new(),port:1,x:-900.0,y:100.0,scale:1.5,left:30.0,right:400.0,top:0.0,bottom:22.0};
        assert!(e.hit(-800.0,115.0));assert!(!e.hit(-800.0,150.0));assert!(!e.hit(-899.0,115.0));
    }
    #[test]fn transfer_url_validation(){
        assert!(valid_address(HOME));assert!(valid_address("https://example.com/"));
        assert!(!valid_address("file:///etc/passwd"));assert!(!valid_address("https://example.onion/"));
    }
}
