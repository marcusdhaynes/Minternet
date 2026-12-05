//! User-initiated, read-only local media import; never a generic filesystem bridge.
use std::{fs,io::Read,path::{Path,PathBuf},sync::{atomic::{AtomicBool,Ordering},mpsc},time::Duration};
use std::os::windows::fs::MetadataExt;
use base64::Engine as _;
use serde_json::{json,Value};
use tauri::{AppHandle,Manager};
use tauri_plugin_dialog::DialogExt;
static RUNNING:AtomicBool=AtomicBool::new(false);
const MAX_FILE:u64=256*1024*1024;
const MAX_MANUAL_ENTRIES:usize=100_000;
const CHUNK:usize=192*1024;
fn trusted(url:&tauri::Url)->bool{
    url.scheme()=="https"&&url.host_str()==Some("marcusdhaynes.github.io")
        &&url.port_or_known_default()==Some(443)&&matches!(url.path(),"/Mnemosyne/"|"/Mnemosyne/index.html")
        &&url.username().is_empty()&&url.password().is_none()
}
fn media(path:&Path)->bool{
    path.extension().and_then(|s|s.to_str()).is_some_and(|s|
        matches!(s.to_ascii_lowercase().as_str(),"jpg"|"jpeg"|"png"|"gif"|"webp"|"bmp"|"avif"|"heic"|"heif"|"tif"|"tiff"|
        "dng"|"cr2"|"cr3"|"nef"|"arw"|"raf"|"orf"|"rw2"|"jxl"|"j2k"|"jp2"|"jpf"|"jpx"|"psd"|"psb"|"exr"|"hdr"|"ico"|"cur"|"svg"|"svgz"|"eps"|"tga"|"pcx"|"pnm"|"pbm"|"pgm"|"ppm"|"pam"|"wbmp"|"dds"|"ktx"|"ktx2"|"qoi"|"jfif"|"jpe"|"sr2"|"srf"|"nrw"|"pef"|"rwl"|"3fr"|"iiq"|"mos"|"mef"|"mrw"|"x3f"|"erf"|"kdc"|"dcr"|"raw"|
        "mp4"|"webm"|"mov"|"m4v"|"mkv"|"avi"|"3gp"|"mpeg"|"mpg"|"mts"|"m2ts"|"wmv"|
        "mp3"|"m4a"|"aac"|"wav"|"flac"|"ogg"|"opus"|"oga"|"wma"|"aif"|"aiff"|"amr"|"caf"|"m4b"|"mid"|"midi"|"3ga"|"alac"|"ac3"|"eac3"|"mka"))
}
fn safe_metadata(m:&fs::Metadata)->bool{
    // Hidden, system and reparse-point entries (including junctions) are excluded.
    m.file_attributes() & (0x2|0x4|0x400)==0 && !m.file_type().is_symlink()
}
fn invoke(app:&AppHandle,id:u32,token:&str,message:Value)->Result<bool,String>{
    let view=app.get_webview(&format!("tab-{id}")).ok_or("Import tab closed")?;
    if !trusted(&view.url().map_err(|e|e.to_string())?){return Err("Import page changed".into());}
    let t=serde_json::to_string(token).map_err(|e|e.to_string())?;
    let script=format!("(()=>{{if(window!==window.top||location.origin!=='https://marcusdhaynes.github.io'||!['/Mnemosyne/','/Mnemosyne/index.html'].includes(location.pathname))return false;const m={message};if(m.type==='authorize')return window.__minternetMnemosyneAuthorize?.(m.scope)===true;return window.__mnemosyneNativeReceive?.({t},m)===true;}})()");
    let (tx,rx)=mpsc::sync_channel(1);
    view.eval_with_callback(&script,move|answer|{let _=tx.send(answer.to_string());}).map_err(|e|e.to_string())?;
    let answer=rx.recv_timeout(Duration::from_secs(10)).map_err(|_|"Import page did not respond")?;
    Ok(answer.trim()=="true")
}
fn send(app:&AppHandle,id:u32,token:&str,message:Value)->Result<(),String>{
    if invoke(app,id,token,message)?{Ok(())}else{Err("Import cancelled or page changed".into())}
}
#[link(name="kernel32")]
extern "system" {
    fn GetLogicalDrives()->u32;
    fn GetDriveTypeW(root:*const u16)->u32;
}
/// Enumerate only real local fixed/removable Windows volumes, never network shares.
fn local_roots()->Vec<(PathBuf,String,bool)>{
    let mut roots=Vec::new();
    if let Some(profile)=std::env::var_os("USERPROFILE"){
        let p=PathBuf::from(profile);
        // A redirected/network profile is not a local-drive import source.
        if let Some(letter)=p.to_str().and_then(|v|v.as_bytes().first().copied()).filter(|v|v.is_ascii_alphabetic()){
            let wide=[letter.to_ascii_uppercase() as u16,b':' as u16,b'\\' as u16,0];
            if p.to_str().is_some_and(|v|v.as_bytes().get(1)==Some(&b':')) && matches!(unsafe{GetDriveTypeW(wide.as_ptr())},2|3){
                if let Ok(root)=fs::canonicalize(&p){
                    if root.is_dir() && fs::symlink_metadata(&p).is_ok_and(|v|safe_metadata(&v)){roots.push((root,"profile".into(),false));}
                }
            }
        }
    }
    let mask=unsafe{GetLogicalDrives()};
    for letter in b'A'..=b'Z'{
        if mask & (1u32 << (letter-b'A'))==0{continue}
        let wide=[letter as u16,b':' as u16,b'\\' as u16,0];
        // DRIVE_REMOVABLE=2, DRIVE_FIXED=3.
        if !matches!(unsafe{GetDriveTypeW(wide.as_ptr())},2|3){continue}
        let drive=format!("{}:\\",letter as char);
        if let Ok(root)=fs::canonicalize(&drive){
            if root.is_dir() && !roots.iter().any(|(p,_,_)|p==&root){
                roots.push((root,format!("drive-{}",letter as char),true));
            }
        }
    }
    roots
}
fn excluded_directory(root:&Path,path:&Path,drive_root:bool)->bool{
    let name=path.file_name().and_then(|n|n.to_str()).unwrap_or("").to_ascii_lowercase();
    if matches!(name.as_str(),"appdata"|"node_modules"){return true}
    if drive_root && path.parent()==Some(root){
        // The current profile is scanned separately. Do not collect other
        // accounts or operating-system/application data.
        return matches!(name.as_str(),"users"|"documents and settings"|"windows"|"program files"|"program files (x86)"|"programdata"|"system volume information"|"$recycle.bin"|"recovery"|"perflogs");
    }
    false
}
// Prioritize memory-rich folders without excluding ordinary accessible siblings.
fn memory_priority(path:&Path)->u8{
    let name=path.file_name().and_then(|n|n.to_str()).unwrap_or("").to_ascii_lowercase();
    if matches!(name.as_str(),"dcim"|"camera"|"pictures"|"photos"|"images"|"screenshots"|"camera roll"|"saved pictures"){3}
    else if matches!(name.as_str(),"downloads"|"download"|"documents"|"desktop"|"movies"|"videos"|"recordings"|"music"|"audio"|"voice recordings"|"sounds"|"media") || ["telegram","instagram","whatsapp","signal","snapchat","messenger","facebook","tiktok","wechat","discord","viber","line","onedrive"].iter().any(|part|name.contains(part)){2}
    else{1}
}
fn walk(app:&AppHandle,id:u32,token:&str,root:&Path,prefix:Option<&str>,drive_root:bool)->Result<usize,String>{
    let mut stack=vec![root.to_path_buf()];let mut seen=0usize;let mut skipped=0usize;
    while let Some(dir)=stack.pop(){
        if !invoke(app,id,token,json!({"type":"alive"}))?{return Err("Import cancelled".into())}
        let iter=match fs::read_dir(&dir){Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
        let mut directories=Vec::new();
        for entry in iter{
            seen+=1;
            if seen%128==0 && !invoke(app,id,token,json!({"type":"alive"}))?{return Err("Import cancelled".into())}
            if prefix.is_none() && seen>MAX_MANUAL_ENTRIES{return Err("Scan limit reached; select a smaller folder".into())}
            let entry=match entry{Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
            let path=entry.path();
            let meta=match fs::symlink_metadata(&path){Ok(v)=>v,Err(_)=>{skipped+=1;continue}};
            if !safe_metadata(&meta){continue}
            if meta.is_dir(){if prefix.is_none()||!excluded_directory(root,&path,drive_root){directories.push(path);}continue}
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
            let relative=path.strip_prefix(root).map_err(|_|"Import path escaped root")?.to_string_lossy().replace('\\',"/");
            let relative=match prefix{Some(p)=>format!("{p}/{relative}"),None=>relative};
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
        directories.sort_by_key(|dir|memory_priority(dir));
        stack.extend(directories);
    }
    Ok(skipped)
}
pub fn start(app:AppHandle,id:u32,token:String,scope:Option<String>){
    if token.len()!=32||!token.bytes().all(|b|b.is_ascii_hexdigit()){return}
    if RUNNING.swap(true,Ordering::AcqRel){return}
    std::thread::spawn(move||{
        struct Reset;impl Drop for Reset{fn drop(&mut self){RUNNING.store(false,Ordering::Release)}}
        let _reset=Reset;
        if !invoke(&app,id,&token,json!({"type":"alive"})).unwrap_or(false){return}
        // Native-injected guard consumes one genuine click on an import control.
        // Legacy pages omit scope; the clicked control determines it instead.
        let drives=scope.as_deref()!=Some("folder") && invoke(&app,id,&token,json!({"type":"authorize","scope":"drives"})).unwrap_or(false);
        let folder=!drives && scope.as_deref()!=Some("drives") && invoke(&app,id,&token,json!({"type":"authorize","scope":"folder"})).unwrap_or(false);
        if !drives&&!folder{let _=send(&app,id,&token,json!({"type":"error","message":"Click Import Photos to authorize a local scan."}));return}
        let result=(||{
            if drives{
                let roots=local_roots();
                if roots.is_empty(){return Err("No accessible local drives found".into())}
                send(&app,id,&token,json!({"type":"begin"}))?;
                let mut skipped=0usize;
                for (root,prefix,drive_root) in roots{
                    skipped=skipped.saturating_add(walk(&app,id,&token,&root,Some(&prefix),drive_root)?);
                }
                send(&app,id,&token,json!({"type":"finish","skipped":skipped}))
            }else{
                let picker=app.dialog().file().set_title("Mnemosyne — Select folder for read-only photo/video/audio import");
                let picked=if let Some(main)=app.get_window("main"){picker.set_parent(&main).blocking_pick_folder()}else{picker.blocking_pick_folder()};
                let Some(picked)=picked else{let _=send(&app,id,&token,json!({"type":"cancel"}));return Ok(())};
                let selected:PathBuf=picked.into_path().map_err(|e|e.to_string())?;
                let meta=fs::symlink_metadata(&selected).map_err(|e|e.to_string())?;
                if !meta.is_dir()||!safe_metadata(&meta){return Err("Select a normal local folder (not a hidden/system folder or junction)".into())}
                let root=fs::canonicalize(selected).map_err(|e|e.to_string())?;
                send(&app,id,&token,json!({"type":"begin"}))?;
                let skipped=walk(&app,id,&token,&root,None,false)?;
                send(&app,id,&token,json!({"type":"finish","skipped":skipped}))
            }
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
    #[test]fn automatic_drive_scope_excludes_other_profiles_and_system_data(){
        let root=Path::new(r"C:\");
        assert!(excluded_directory(root,Path::new(r"C:\Users"),true));
        assert!(excluded_directory(root,Path::new(r"C:\Windows"),true));
        assert!(!excluded_directory(root,Path::new(r"C:\Photos"),true));
        assert!(excluded_directory(Path::new(r"C:\Users\Me"),Path::new(r"C:\Users\Me\AppData"),false));
        assert!(!excluded_directory(Path::new(r"C:\Users\Me"),Path::new(r"C:\Users\Me\Downloads"),false));
    }
    #[test]fn memory_folders_first(){assert!(memory_priority(Path::new("DCIM"))>memory_priority(Path::new("other")));assert!(memory_priority(Path::new("Telegram Desktop"))>memory_priority(Path::new("other")));assert!(memory_priority(Path::new("Recordings"))>memory_priority(Path::new("other")));}
    #[test]fn only_supported_media(){assert!(media(Path::new("photo.JPG")));assert!(media(Path::new("clip.mp4")));assert!(media(Path::new("memo.opus")));assert!(media(Path::new("camera.CR3")));assert!(media(Path::new("recording.M4A")));assert!(!media(Path::new("secret.txt")));assert!(!media(Path::new("payload.exe")))}
}
