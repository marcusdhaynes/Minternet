//! User-selected, read-only media import; never a generic filesystem bridge.
use std::{fs,io::Read,path::{Path,PathBuf},sync::{atomic::{AtomicBool,Ordering},mpsc},time::Duration};
use std::os::windows::fs::MetadataExt;
use base64::Engine as _;
use serde_json::{json,Value};
use tauri::{AppHandle,Manager};
use tauri_plugin_dialog::DialogExt;
static RUNNING:AtomicBool=AtomicBool::new(false);
const MAX_FILE:u64=256*1024*1024;
const MAX_ENTRIES:usize=100_000;
const CHUNK:usize=192*1024;
fn trusted(url:&tauri::Url)->bool{
    url.scheme()=="https"&&url.host_str()==Some("marcusdhaynes.github.io")
        &&url.port_or_known_default()==Some(443)&&matches!(url.path(),"/Mnemosyne/"|"/Mnemosyne/index.html")
        &&url.username().is_empty()&&url.password().is_none()
}
fn media(path:&Path)->bool{
    path.extension().and_then(|s|s.to_str()).is_some_and(|s|
        matches!(s.to_ascii_lowercase().as_str(),"jpg"|"jpeg"|"png"|"gif"|"webp"|"bmp"|"avif"|"heic"|"heif"|"tif"|"tiff"|"mp4"|"webm"|"mov"|"m4v"|"mkv"|"avi"|"3gp"))
}
fn safe_metadata(m:&fs::Metadata)->bool{
    // Hidden, system and reparse-point entries (including junctions) are excluded.
    m.file_attributes() & (0x2|0x4|0x400)==0 && !m.file_type().is_symlink()
}
fn invoke(app:&AppHandle,id:u32,token:&str,message:Value)->Result<bool,String>{
    let view=app.get_webview(&format!("tab-{id}")).ok_or("Import tab closed")?;
    if !trusted(&view.url().map_err(|e|e.to_string())?){return Err("Import page changed".into());}
    let t=serde_json::to_string(token).map_err(|e|e.to_string())?;
    let script=format!("(()=>{{if(window!==window.top||location.origin!=='https://marcusdhaynes.github.io'||!['/Mnemosyne/','/Mnemosyne/index.html'].includes(location.pathname))return false;return window.__mnemosyneNativeReceive?.({t},{message})===true;}})()");
    let (tx,rx)=mpsc::sync_channel(1);
    view.eval_with_callback(&script,move|answer|{let _=tx.send(answer.to_string());}).map_err(|e|e.to_string())?;
    let answer=rx.recv_timeout(Duration::from_secs(10)).map_err(|_|"Import page did not respond")?;
    Ok(answer.trim()=="true")
}
fn send(app:&AppHandle,id:u32,token:&str,message:Value)->Result<(),String>{
    if invoke(app,id,token,message)?{Ok(())}else{Err("Import cancelled or page changed".into())}
}
fn walk(app:&AppHandle,id:u32,token:&str,root:&Path)->Result<(),String>{
    let mut stack=vec![root.to_path_buf()];let mut seen=0usize;let mut skipped=0usize;
    while let Some(dir)=stack.pop(){
        if !invoke(app,id,token,json!({"type":"alive"}))?{return Err("Import cancelled".into())}
        let iter=match fs::read_dir(&dir){Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
        for entry in iter{
            seen+=1;if seen>MAX_ENTRIES{return Err("Scan limit reached; select a smaller folder".into())}
            let entry=match entry{Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
            let path=entry.path();
            let meta=match fs::symlink_metadata(&path){Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
            if !safe_metadata(&meta){continue}
            if meta.is_dir(){stack.push(path);continue}
            if !meta.is_file()||!media(&path){continue}
            if meta.len()>MAX_FILE{skipped+=1;continue}
            // Recheck resolved path, size and type before opening; no outside-root links.
            let resolved=match fs::canonicalize(&path){Ok(v) if v.starts_with(root)=>v,_=>{skipped+=1;continue}};
            let check=match fs::symlink_metadata(&resolved){Ok(v) if safe_metadata(&v)&&v.is_file()&&v.len()<=MAX_FILE=>v,_=>{skipped+=1;continue}};
            let mut file=match fs::File::open(&resolved){Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
            // Wait for the consumer to take the preceding file (bounded queue).
            let mut ready=false;
            for _ in 0..6000{
                if !invoke(app,id,token,json!({"type":"alive"}))?{return Err("Import cancelled".into())}
                if invoke(app,id,token,json!({"type":"ready"}))?{ready=true;break}
                std::thread::sleep(Duration::from_millis(50));
            }
            if !ready{return Err("Import consumer timed out".into())}
            let name=entry.file_name().to_string_lossy().into_owned();
            let relative=path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\',"/");
            let modified=check.modified().ok().and_then(|v|v.duration_since(std::time::UNIX_EPOCH).ok()).map(|v|v.as_millis() as u64).unwrap_or(0);
            send(app,id,token,json!({"type":"file","name":name,"path":relative,"size":check.len(),"modified":modified}))?;
            let mut buf=vec![0u8;CHUNK];let mut total=0u64;
            loop{
                let n=match file.read(&mut buf){Ok(n)=>n,Err(_)=>{skipped+=1;send(app,id,token,json!({"type":"discard"}))?;break}};
                if n==0{
                    if total==check.len(){send(app,id,token,json!({"type":"end"}))?}
                    else{skipped+=1;send(app,id,token,json!({"type":"discard"}))?}
                    break;
                }
                total+=n as u64;
                if total>check.len(){skipped+=1;send(app,id,token,json!({"type":"discard"}))?;break}
                send(app,id,token,json!({"type":"chunk","data":base64::engine::general_purpose::STANDARD.encode(&buf[..n])}))?;
            }
        }
    }
    send(app,id,token,json!({"type":"finish","skipped":skipped}))
}
pub fn start(app:AppHandle,id:u32,token:String){
    if token.len()!=32||!token.bytes().all(|b|b.is_ascii_hexdigit()){return}
    if RUNNING.swap(true,Ordering::AcqRel){return}
    std::thread::spawn(move||{
        struct Reset;impl Drop for Reset{fn drop(&mut self){RUNNING.store(false,Ordering::Release)}}
        let _reset=Reset;
        if !invoke(&app,id,&token,json!({"type":"alive"})).unwrap_or(false){return}
        let picker=app.dialog().file().set_title("Mnemosyne — Select folder for read-only photo/video import");
        let picked=if let Some(main)=app.get_window("main"){picker.set_parent(&main).blocking_pick_folder()}else{picker.blocking_pick_folder()};
        let Some(picked)=picked else{let _=send(&app,id,&token,json!({"type":"cancel"}));return};
        let result=(||{
            let selected:PathBuf=picked.into_path().map_err(|e|e.to_string())?;
            let meta=fs::symlink_metadata(&selected).map_err(|e|e.to_string())?;
            if !meta.is_dir()||!safe_metadata(&meta){return Err("Select a normal local folder (not a hidden/system folder or junction)".into())}
            let root=fs::canonicalize(selected).map_err(|e|e.to_string())?;
            send(&app,id,&token,json!({"type":"begin"}))?;
            walk(&app,id,&token,&root)
        })();
        if let Err(error)=result{let _=send(&app,id,&token,json!({"type":"error","message":error}));}
    });
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn origin_is_exact(){
        for s in ["https://marcusdhaynes.github.io/Mnemosyne/","https://marcusdhaynes.github.io/Mnemosyne/index.html"]{assert!(trusted(&tauri::Url::parse(s).unwrap()))}
        for s in ["http://marcusdhaynes.github.io/Mnemosyne/","https://marcusdhaynes.github.io/Other/","https://marcusdhaynes.github.io:444/Mnemosyne/","https://evil.example/Mnemosyne/","https://marcusdhaynes.github.io/Mnemosyne/evil.html"]{assert!(!trusted(&tauri::Url::parse(s).unwrap()))}
    }
    #[test]fn only_supported_media(){assert!(media(Path::new("photo.JPG")));assert!(media(Path::new("clip.mp4")));assert!(!media(Path::new("secret.txt")));assert!(!media(Path::new("payload.exe")))}
}
