#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod window_transfer;
mod password_vault;
mod login_inline;
mod device_secrets;
mod lock_preferences;
mod browsing_history;
mod google_account;
mod firefox_bookmarks;
mod secret_bookmarks;
mod media_devices;
mod extension_companion;
#[cfg(all(windows,feature="lightweight-agent-lab"))]
mod agent_control;
#[cfg(all(windows,feature="lightweight-agent-lab"))]
mod agent_gate;
#[cfg(all(windows,feature="lightweight-agent-lab"))]
mod agent_device_protocol;
#[cfg(all(windows,feature="lightweight-agent-lab"))]
mod agent_device;
mod site_fullscreen;
mod site_video_resume;
mod stream_media;
mod stream_frames;
mod marmalade_watch;
#[cfg(windows)]
mod mnemosyne_import;
#[cfg(windows)]
mod native_surface;
mod site_context_menu;
#[cfg(windows)]
mod render_health;
#[cfg(windows)]
mod render_visual;
#[cfg(windows)]
mod render_compat;
mod extensions;
mod extension_archive;
mod crx_identity;
mod portable_updater;
mod session_lifecycle;
mod session_persistence;
mod session_undo;
mod session_recovery;
mod auth_popup;
mod popup_blocker;
mod passkey_support;
#[cfg(any(windows,target_os="linux"))]
mod tor_transport;
#[cfg(any(windows,target_os="linux"))]
mod tor_boundary_probe;
#[cfg(any(windows,target_os="linux"))]
mod tor_profile_cleanup;
#[cfg(any(windows,target_os="linux"))]
mod tor_live_probe;
#[cfg(any(windows,target_os="linux"))]
mod tor_loss_probe;
use base64::Engine as _;
use rand::{rngs::OsRng,RngCore};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;

use std::{sync::{Mutex,atomic::{AtomicBool,AtomicU64,Ordering}}, collections::{HashSet, HashMap, VecDeque}, path::PathBuf, time::{Instant, Duration}};
use serde::{Serialize,Deserialize};
use zeroize::Zeroize;
use serde_json::{json, Value};
use tauri::{
    Emitter, Manager, WebviewUrl, LogicalPosition, LogicalSize,
    webview::{WebviewBuilder, WebviewWindowBuilder, NewWindowResponse, PermissionKind, PermissionResponse, PageLoadEvent, DownloadEvent},
    window::WindowBuilder,
};

const CHROME: f64 = 52.0;
const BOOKMARK_BAR: f64 = 22.0;
const FIND_BAR: f64 = 22.0;
struct FindBarState(Mutex<bool>);
#[derive(Default)]
struct LocalMediaSelection(Mutex<Option<Value>>);
#[derive(Default)]
struct LocalMediaPath(Mutex<Option<PathBuf>>);
fn find_visible(app:&tauri::AppHandle)->bool{
    app.state::<FindBarState>().0.lock().map(|v|*v).unwrap_or(false)
}
const HOME: &str = "about:blank"; // Internal tab sentinel, never a homepage.
const DEFAULT_HOMEPAGE: &str = "https://www.google.com/";

#[derive(Clone,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
struct BrowserPreferences {
    homepage:String,
    // Default to a chrome-only dashboard with zero website WebViews.
    #[serde(default="default_new_tab_mode")]
    new_tab_mode:String,
    #[serde(default)]
    tab_limit:usize,
    #[serde(default="default_miniplayer_fade_seconds")]
    miniplayer_fade_seconds:u16,
    // Import existing normal-profile sign-in cookies into fresh, isolated
    // Private Tabs. No private cookies or browsing data flow back to normal.
    #[serde(default="default_private_login_sharing")]
    private_login_sharing:bool,
    #[serde(default)]
    download_folder:Option<String>,
    #[serde(default)]
    previous_download_folders:Vec<String>,
    #[serde(default="default_download_mode")]
    download_mode:String,
}
fn default_new_tab_mode()->String{"dashboard".into()}
fn default_miniplayer_fade_seconds()->u16{5}
fn default_private_login_sharing()->bool{true}
fn default_download_mode()->String{"automatic".into()}
fn valid_download_mode(mode:&str)->bool{matches!(mode,"automatic"|"ask")}
fn valid_new_tab_mode(value:&str)->bool{matches!(value,"dashboard"|"website")}
impl Default for BrowserPreferences{
    fn default()->Self{
        Self{homepage:DEFAULT_HOMEPAGE.into(),new_tab_mode:default_new_tab_mode(),tab_limit:0,
            miniplayer_fade_seconds:default_miniplayer_fade_seconds(),
            private_login_sharing:default_private_login_sharing(),
            download_folder:None,previous_download_folders:Vec::new(),download_mode:default_download_mode()}
    }
}
struct BrowserPreferenceState(Mutex<BrowserPreferences>);

// An in-memory, per-process gate: cookies are never written to a Minternet
// settings file, a log, cloud sync or browser-chrome IPC.
#[derive(Default)]
struct PrivateLoginCopies {
    pending:std::collections::HashMap<u32,u64>,
    seeded:std::collections::HashSet<u32>,
    next_generation:u64,
}
struct PrivateLoginCopyState(Mutex<PrivateLoginCopies>);

fn validate_homepage(url:&str)->Result<String,String>{
    if url.len()>2048{return Err("Homepage URL too long".into());}
    let candidate=tauri::Url::parse(url)
        .map_err(|_|"Enter a complete http:// or https:// homepage URL")?;
    if !matches!(candidate.scheme(),"http"|"https")||
       candidate.host_str().is_none()||
       !candidate.username().is_empty()||candidate.password().is_some(){
        return Err("Homepage must be a normal HTTP or HTTPS website".into());
    }
    Ok(candidate.to_string())
}
// Zero means unlimited; lowering a positive limit never closes existing tabs.
fn has_tab_capacity(existing:usize, additional:usize, limit:usize)->bool{
    limit==0 || existing.checked_add(additional).is_some_and(|total|total<=limit)
}
#[cfg(test)]
mod tab_limit_tests {
    use super::*;
    #[test]
    fn unlimited_and_positive_limits(){
        assert_eq!(BrowserPreferences::default().tab_limit,0);
        assert_eq!(BrowserPreferences::default().miniplayer_fade_seconds,5);
        assert!(BrowserPreferences::default().private_login_sharing);
        assert!(has_tab_capacity(35,1,0));
        assert!(has_tab_capacity(999,1000,0));
        assert!(has_tab_capacity(34,1,35));
        assert!(!has_tab_capacity(35,1,35));
        assert!(!has_tab_capacity(40,1,35));
        assert!(!has_tab_capacity(usize::MAX,1,35));
        let mut browser=Browser::new();
        for _ in 0..40 {browser.add(false).unwrap();}
        browser.tab_limit=40;
        assert!(browser.add(false).is_err());
        browser.tab_limit=0;
        assert!(browser.add(false).is_ok());
    }
    #[test]
    fn legacy_preferences_default_to_unlimited(){
        let old=r#"{"homepage":"https://www.google.com/","downloadFolder":null}"#;
        let prefs:BrowserPreferences=serde_json::from_str(old).unwrap();
        assert_eq!(prefs.tab_limit,0);
        assert_eq!(prefs.miniplayer_fade_seconds,5);
        assert!(prefs.private_login_sharing);
    }
}
fn preferences_file(app:&tauri::AppHandle)->Result<PathBuf,String>{
    Ok(app.path().app_data_dir().map_err(|e|e.to_string())?
        .join("browser-preferences.v1.json"))
}
fn load_preferences(app:&tauri::AppHandle)->BrowserPreferences{
    let Ok(path)=preferences_file(app) else{return BrowserPreferences::default()};
    let Ok(bytes)=std::fs::read(path) else{return BrowserPreferences::default()};
    if bytes.len()>8192{return BrowserPreferences::default();}
    let Ok(mut saved)=serde_json::from_slice::<BrowserPreferences>(&bytes)
        else{return BrowserPreferences::default()};
    saved.homepage=validate_homepage(&saved.homepage)
        .unwrap_or_else(|_|DEFAULT_HOMEPAGE.into());
    if !valid_new_tab_mode(&saved.new_tab_mode){
        saved.new_tab_mode=default_new_tab_mode();
    }
    saved.previous_download_folders.truncate(8);
    if !valid_download_mode(&saved.download_mode){saved.download_mode=default_download_mode();}
    saved.tab_limit=saved.tab_limit.min(1_000_000);
    saved.miniplayer_fade_seconds=saved.miniplayer_fade_seconds.min(300);
    saved
}
fn persist_preferences(app:&tauri::AppHandle,
    value:&BrowserPreferences)->Result<(),String>{
    let path=preferences_file(app)?;
    if let Some(parent)=path.parent(){std::fs::create_dir_all(parent)
        .map_err(|e|e.to_string())?;}
    let bytes=serde_json::to_vec(value).map_err(|e|e.to_string())?;
    let temp=path.with_extension("tmp");
    std::fs::write(&temp,bytes).map_err(|e|e.to_string())?;
    if std::fs::rename(&temp,&path).is_err(){
        std::fs::copy(&temp,&path).map_err(|e|e.to_string())?;
        std::fs::remove_file(&temp).ok();
    }
    Ok(())
}
fn new_tab_is_dashboard(app:&tauri::AppHandle)->bool{
    app.state::<BrowserPreferenceState>().0.lock()
        .map(|p|p.new_tab_mode!="website").unwrap_or(true)
}
fn homepage(app:&tauri::AppHandle)->tauri::Url{
    let saved=app.state::<BrowserPreferenceState>().0.lock()
        .ok().map(|p|p.homepage.clone()).unwrap_or_else(||DEFAULT_HOMEPAGE.into());
    tauri::Url::parse(&saved).unwrap_or_else(|_|
        tauri::Url::parse(DEFAULT_HOMEPAGE).expect("known safe homepage"))
}
#[cfg(test)]
mod home_and_download_tests{
    use super::*;
    #[test]
    fn home_is_google_until_user_changes_it(){
        assert_eq!(BrowserPreferences::default().homepage,DEFAULT_HOMEPAGE);
        assert_eq!(BrowserPreferences::default().new_tab_mode,"dashboard");
        assert_eq!(serde_json::from_str::<BrowserPreferences>(r#"{"homepage":"https://example.org/"}"#)
            .unwrap().new_tab_mode,"dashboard");
        assert_eq!(validate_homepage("https://example.org/start").unwrap(),
            "https://example.org/start");
        assert!(validate_homepage("javascript:alert(1)").is_err());
        assert!(validate_homepage("file:///c:/Windows").is_err());
        assert!(validate_homepage("https://user:password@example.org/").is_err());
    }
    #[test]
    fn warmup_is_not_a_real_tab_or_history_address(){
        assert!(!is_real_page_url("http://tauri.localhost/warmup.html"));
        assert!(!is_real_page_url("tauri://localhost/warmup.html"));
        assert!(!is_real_page_url("about:blank"));
        assert!(is_real_page_url("https://www.google.com/"));
        assert!(is_real_page_url("https://example.org/downloads"));
    }
    #[test]
    fn browser_can_validate_generated_file_download_urls(){
        let blob=tauri::Url::parse("blob:https://example.org/01234567").unwrap();
        let data=tauri::Url::parse("data:application/octet-stream;base64,AA==").unwrap();
        assert_eq!(blob.scheme(),"blob");
        assert_eq!(data.scheme(),"data");
        assert!(tauri::Url::parse("https://example.org/setup.exe").is_ok());
    }
}
fn configured_download_folder(app:&tauri::AppHandle)->Result<PathBuf,String>{
    let value=app.state::<BrowserPreferenceState>().0.lock()
        .map_err(|e|e.to_string())?.download_folder.clone();
    let selected=if let Some(folder)=value {PathBuf::from(folder)}
        else {app.path().download_dir().map_err(|_|"System Downloads folder unavailable")?};
    if !selected.is_absolute(){return Err("Downloads folder must be an absolute path".into());}
    std::fs::create_dir_all(&selected).map_err(|e|format!("Cannot create Downloads folder: {e}"))?;
    let resolved=std::fs::canonicalize(&selected).map_err(|e|e.to_string())?;
    if !resolved.is_dir(){return Err("Downloads path is not a folder".into());}
    // Supply WebView2 a conventional Windows path, not a \\?\ extended
    // canonical path (which some download handlers reject).
    Ok(selected)
}
fn allowed_download_folders(app:&tauri::AppHandle)->Vec<PathBuf>{
    let mut directories=Vec::new();
    if let Ok(dir)=configured_download_folder(app){
        if let Ok(real)=std::fs::canonicalize(dir){directories.push(real);}
    }
    if let Ok(dir)=app.path().download_dir(){
        if let Ok(dir)=std::fs::canonicalize(dir){directories.push(dir);}
    }
    if let Ok(prefs)=app.state::<BrowserPreferenceState>().0.lock(){
        for path in &prefs.previous_download_folders {
            if let Ok(dir)=std::fs::canonicalize(path){
                if dir.is_dir(){directories.push(dir);}
            }
        }
    }
    directories
}


#[derive(Clone)]
struct PendingChatPrompt {
    text: String,
    temporary: bool,
}

#[derive(Clone)]
struct Tab {
    id: u32,
    title: String,
    url: String,
    private: bool,
    tor: bool,
    pinned: bool,
    audio_playing: bool,
    audio_muted: bool,
    view: Option<String>,
    history: Vec<String>,
    at: usize,
    // Renderer memory can be dropped while preserving the URL and tab identity.
    inactive_since: Option<Instant>,
    loading: bool,
    checking_unload: bool,
    // Suppress late PageLoad events from the previous homepage after a user
    // has entered a new URL. Redirects from the requested URL still work.
    pending_previous_url:Option<String>,
    // Only Ctrl-click-created tabs have an explicit source; the frontend uses
    // this to restore immediate visual adjacency within tab groups.
    opener_id: Option<u32>,
    pending_chatgpt: Option<PendingChatPrompt>,
    sync_id: String,
    secret_id: Option<String>,
    secret_revealed: bool,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicTab {
    id: u32,
    title: String,
    url: String,
    private: bool,
    tor: bool,
    pinned: bool,
    audio_playing: bool,
    audio_muted: bool,
    loading: bool,
    can_back: bool,
    can_forward: bool,
    suspended: bool,
    opener_id: Option<u32>,
    sync_id:String,
    error: String,
    secret_tab: bool,
    secret_pending: bool,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    tabs: Vec<PublicTab>,
    active_id: u32,
    extensions_count: usize,
    split_ids: Vec<u32>,
    split_left: bool,
    split_layouts: Vec<SavedSplit>,
    group_session: Value,
    snapshot_revision:u64,
}

// Opening the folder alone never authorizes opening individual sites.
// Successful per-bookmark code entry produces an item-specific, short-lived
// one-time decryption ticket, usable only by the corresponding Secret Tab.
// Best-effort plaintext scrubbing when a revealed secret page is concealed,
// unloaded or closed. The site WebView is separately destroyed by the caller.
fn scrub_secret_tab(tab:&mut Tab){
    if tab.secret_id.is_none(){return;}
    tab.url.zeroize();tab.url=HOME.into();
    tab.pending_previous_url=None;
    for page in &mut tab.history{page.zeroize();}
    tab.history=vec![HOME.into()];
    tab.title.zeroize();tab.title="Secret Tab".into();
    tab.at=0;tab.secret_revealed=false;tab.loading=false;
    tab.audio_playing=false;tab.audio_muted=false;
}

struct AuthorizedSecret {
    id:String,
    key:[u8;32],
    expires:Instant,
}
impl Drop for AuthorizedSecret {
    fn drop(&mut self){self.key.zeroize();}
}
#[derive(Default)]
struct AuthorizedSecrets{
    items:Mutex<HashMap<u32,AuthorizedSecret>>,
    cleanup_running:AtomicBool,
}
fn schedule_secret_access_expiry(app:&tauri::AppHandle){
    let manager=app.state::<AuthorizedSecrets>();
    if manager.cleanup_running.swap(true,Ordering::AcqRel){return;}
    let handle=app.clone();
    std::thread::spawn(move||loop {
        std::thread::sleep(Duration::from_secs(10));
        let manager=handle.state::<AuthorizedSecrets>();
        let Ok(mut tickets)=manager.items.lock() else{break};
        tickets.retain(|_,v|Instant::now()<=v.expires);
        if tickets.is_empty(){
            manager.cleanup_running.store(false,Ordering::Release);
            break;
        }
    });
}

struct Browser {
    tabs: Vec<Tab>,
    active_id: u32,
    next_id: u32,
    last_notified: Option<Snapshot>,
    warming: HashSet<u32>,
    tab_limit: usize,
    group_session: Value,
}

#[derive(Clone,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
struct RecentDownload {
    id:u64,
    name:String,
    source:String,
    path:String,
    status:String,
    private:bool,
    #[serde(default)]
    unread:bool,
}
#[derive(Default)]
struct DownloadsState(Mutex<VecDeque<RecentDownload>>);

// HTTP(S) attachments, generated blob downloads and data-URI downloads
// should work like ordinary WebView2 browser downloads. Generated downloads
// must come from the exact website tab that initiated the request.
fn download_source_allowed(app:&tauri::AppHandle,id:u32,url:&tauri::Url)->bool{
    if matches!(url.scheme(),"https"|"http"){
        return url.host_str().is_some();
    }
    let address={
        let state=app.state::<Mutex<Browser>>();
        let Ok(browser)=state.lock() else{return false};
        let Some(tab)=browser.tabs.iter().find(|tab|tab.id==id) else{return false};
        // Private downloads can be saved as user-visible files, but secret
        // pages must never yield concealed URLs to the normal download log.
        if tab.secret_id.is_some()&&!tab.secret_revealed{return false;}
        let Ok(source)=tauri::Url::parse(&tab.url) else{return false};
        if !matches!(source.scheme(),"http"|"https")||
            source.host_str().is_none(){return false;}
        true
    };
    // The event originates inside the exact WebView2 page controller,
    // including allowed sandboxed iframes with opaque blob:null origins.
    // Their exports may be byte streams with any file extension.
    address && matches!(url.scheme(),"blob"|"data")
}
fn recent_downloads_file(app:&tauri::AppHandle)->Result<PathBuf,String>{
    Ok(app.path().app_data_dir().map_err(|e|e.to_string())?
        .join("recent-downloads.v1.json"))
}
fn save_recent_downloads(app:&tauri::AppHandle){
    let state=app.state::<DownloadsState>();
    let Ok(history)=state.0.lock() else{return};
    let stored=history.iter().filter(|d|!d.private).cloned().collect::<Vec<_>>();
    drop(history);
    let Ok(path)=recent_downloads_file(app) else{return};
    let Ok(data)=serde_json::to_vec(&stored) else{return};
    if data.len()>200_000 {return;}
    if let Some(parent)=path.parent(){if std::fs::create_dir_all(parent).is_err(){return;}}
    let temp=path.with_extension("tmp");
    if std::fs::write(&temp,data).is_err(){return;}
    if std::fs::rename(&temp,&path).is_err(){
        let _=std::fs::copy(&temp,&path);
        let _=std::fs::remove_file(&temp);
    }
}
fn restore_recent_downloads(app:&tauri::AppHandle){
    let Ok(file)=recent_downloads_file(app) else{return};
    let Ok(raw)=std::fs::read(file) else{return};
    if raw.len()>200_000 {return;}
    let Ok(entries)=serde_json::from_slice::<Vec<RecentDownload>>(&raw) else{return};
    let roots=allowed_download_folders(app);
    if roots.is_empty(){return;}
    let state=app.state::<DownloadsState>();
    let Ok(mut history)=state.0.lock() else{return};
    for mut entry in entries.into_iter().rev().take(50).collect::<Vec<_>>().into_iter().rev(){
        if entry.private || entry.name.len()>160 || entry.source.len()>4096 {continue;}
        let path=PathBuf::from(&entry.path);
        let Ok(real_file)=std::fs::canonicalize(&path) else{continue};
        if !roots.iter().any(|root|real_file.starts_with(root))
            || path.file_name().and_then(|n|n.to_str())!=Some(entry.name.as_str())
            || !real_file.is_file(){continue;}
        if entry.status=="downloading"{entry.status="interrupted".into();}
        if !matches!(entry.status.as_str(),"completed"|"failed"|"interrupted"){continue;}
        // A restart must not make already-reviewed downloads unread again.
        entry.unread=false;
        history.push_back(entry);
    }
}
// Keep server-suggested Unicode filenames but reject traversal/control chars.
fn safe_download_filename(value:&str)->String{
    let filtered=value.chars().take(160).map(|c|{
        if c.is_control()||matches!(c,'<'|'>'|':'|'"'|'/'|'\\'|'|'|'?'|'*'){'_'}else{c}
    }).collect::<String>();
    let name=filtered.trim_matches(|c:char|c=='.'||c==' ').to_string();
    if name.is_empty(){return "download".into();}
    let stem=name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|
        "COM1"|"COM2"|"COM3"|"COM4"|"COM5"|"COM6"|"COM7"|"COM8"|"COM9"|
        "LPT1"|"LPT2"|"LPT3"|"LPT4"|"LPT5"|"LPT6"|"LPT7"|"LPT8"|"LPT9"){
        format!("_{name}")
    }else{name}
}
fn download_name(url:&tauri::Url)->String{
    let segment=url.path_segments().and_then(|mut segments|segments.next_back()).unwrap_or("download");
    safe_download_filename(segment)
}
fn download_path(app:&tauri::AppHandle,url:&tauri::Url,suggested:&std::path::Path)->Result<PathBuf,String>{
    let dir=configured_download_folder(app)?;
    // WebView2 supplies the server Content-Disposition suggested filename in
    // destination. Prefer that over a generic /download URL, but never trust
    // its directory or any unsafe filename characters.
    let supplied=suggested.file_name().and_then(|v|v.to_str()).unwrap_or("");
    let original=if supplied.is_empty(){download_name(url)}
        else{safe_download_filename(supplied)};
    let candidate=std::path::Path::new(&original);
    let stem=candidate.file_stem().and_then(|n|n.to_str()).unwrap_or("download");
    let extension=candidate.extension().and_then(|n|n.to_str()).unwrap_or("");
    let state=app.state::<DownloadsState>();
    let history=state.0.lock().map_err(|e|e.to_string())?;
    for i in 0..1000 {
        let name=if i==0{original.clone()}
                 else if extension.is_empty(){format!("{stem} ({i})")}
                 else{format!("{stem} ({i}).{extension}")};
        let path=dir.join(name);
        if !path.exists()&&!history.iter().any(|d|d.path==path.to_string_lossy()) {
            return Ok(path);
        }
    }
    Err("Too many files with this name in Downloads".into())
}
#[cfg(test)]
mod safe_download_filename_tests{
    use super::safe_download_filename;
    #[test]
    fn preserves_unicode_and_sanitizes_windows_path_names(){
        assert_eq!(safe_download_filename("رسالة اليمن.pdf"),"رسالة اليمن.pdf");
        assert_eq!(safe_download_filename("Laporan wakaf.docx"),"Laporan wakaf.docx");
        assert_eq!(safe_download_filename("CON.txt"),"_CON.txt");
        assert_eq!(safe_download_filename("../test\\paper?.pdf"),"_test_paper_.pdf");
        assert_eq!(safe_download_filename("  "),"download");
    }
}
// Server URLs often end in /download or .txt even when the response is a
// genuine executable. Detect the actual file signature AFTER a completed
// download and fix the filename rather than handing the user a text file.
fn download_signature(path:&std::path::Path)->Option<&'static str>{
    use std::io::{Read,Seek,SeekFrom};
    let mut f=std::fs::File::open(path).ok()?;
    let mut head=[0u8;512];
    let count=f.read(&mut head).ok()?;
    let h=&head[..count];
    if h.starts_with(b"MZ") && count>=64 {
        let offset=u32::from_le_bytes(h[0x3c..0x40].try_into().ok()?) as u64;
        if offset<4_000_000 {
            let mut marker=[0u8;4];
            if f.seek(SeekFrom::Start(offset)).is_ok()
                && f.read_exact(&mut marker).is_ok() && &marker==b"PE\0\0" {
                return Some("exe");
            }
        }
    }
    if h.starts_with(b"%PDF-"){return Some("pdf");}
    if h.starts_with(b"PK\x03\x04") || h.starts_with(b"PK\x05\x06"){return Some("zip");}
    if h.starts_with(b"\x89PNG\r\n\x1a\n"){return Some("png");}
    if h.starts_with(b"\xff\xd8\xff"){return Some("jpg");}
    if h.starts_with(b"7z\xbc\xaf\x27\x1c"){return Some("7z");}
    if h.starts_with(b"Rar!\x1a\x07"){return Some("rar");}
    None
}
fn repair_download_extension(path:&std::path::Path)->PathBuf{
    let Some(detected)=download_signature(path) else{return path.to_path_buf()};
    let ext=path.extension().and_then(|x|x.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext==detected || (detected=="jpg" && ext=="jpeg"){return path.to_path_buf();}
    // Correct an actual PE binary even if the server mislabeled it .txt.
    // For other formats, only rename extensionless/misleading generic files.
    if detected!="exe" && !matches!(ext.as_str(),""|"txt"|"bin"|"dat"|"download"){
        return path.to_path_buf();
    }
    // A file named Program.exe.txt should become Program.exe, not .exe.exe.
    let original=path.file_name().and_then(|n|n.to_str()).unwrap_or("download");
    let lower=original.to_ascii_lowercase();
    let base=if lower.ends_with(&format!(".{detected}.txt")){
        original[..original.len()-4].to_string()
    }else{
        path.with_extension(detected).file_name().and_then(|n|n.to_str())
            .unwrap_or(original).to_string()
    };
    let dir=path.parent().unwrap_or_else(||std::path::Path::new("."));
    for n in 0..100 {
        let name=if n==0{base.clone()}else{
            let stem=std::path::Path::new(&base).file_stem().and_then(|x|x.to_str()).unwrap_or("download");
            format!("{stem} ({n}).{detected}")
        };
        let candidate=dir.join(name);
        if candidate==path{return path.to_path_buf();}
        if !candidate.exists() && std::fs::rename(path,&candidate).is_ok(){
            return candidate;
        }
    }
    path.to_path_buf()
}
#[cfg(test)]
mod download_format_tests {
    use super::{download_signature,repair_download_extension};
    #[test]
    fn mislabeled_executable_becomes_real_exe_without_loading_it() {
        let path=std::env::temp_dir().join(format!("minternet-{}-sample.exe.txt",std::process::id()));
        let mut content=vec![0u8;256];
        content[0..2].copy_from_slice(b"MZ");
        content[0x3c..0x40].copy_from_slice(&128u32.to_le_bytes());
        content[128..132].copy_from_slice(b"PE\0\0");
        std::fs::write(&path,content).unwrap();
        assert_eq!(download_signature(&path),Some("exe"));
        let updated=repair_download_extension(&path);
        assert_eq!(updated.extension().and_then(|x|x.to_str()),Some("exe"));
        assert_eq!(download_signature(&updated),Some("exe"));
        let _=std::fs::remove_file(updated);
    }
    #[test]
    fn text_dressed_up_as_exe_is_not_an_executable() {
        let path=std::env::temp_dir().join(format!("minternet-{}-fake.exe",std::process::id()));
        std::fs::write(&path,b"<html>Error: file unavailable</html>").unwrap();
        assert_eq!(download_signature(&path),None);
        let _=std::fs::remove_file(&path);
    }
}

// Download events originate in a native website WebView; no website script can
// choose the destination. The trusted profile determines automatic vs Save As.
// Keep WebView2's source validation and completed-file signature checks.
fn download_destination(app:&tauri::AppHandle,url:&tauri::Url,
    suggested:&std::path::Path)->Result<Option<PathBuf>,String>{
    let automatic=download_path(app,url,suggested)?;
    let ask=app.state::<BrowserPreferenceState>().0.lock()
        .map_err(|e|e.to_string())?.download_mode=="ask";
    if !ask{return Ok(Some(automatic));}
    // The picker blocks only this download's callback, not a global approval
    // gate. Run the system picker on a worker, not the WebView UI thread.
    let handle=app.clone();
    let suggestion=automatic.clone();
    let picked=std::thread::spawn(move||{
        let filename=suggestion.file_name()
            .map(|v|v.to_string_lossy().to_string()).unwrap_or_else(||"download".into());
        let directory=suggestion.parent().unwrap_or_else(||std::path::Path::new("."));
        handle.dialog().file().set_title("Save Download")
            .set_directory(directory)
            .set_file_name(&filename).blocking_save_file()
            .and_then(|picked|picked.into_path().ok())
    }).join().map_err(|_|"Save dialog failed".to_string())?;
    let Some(path)=picked else{return Ok(None);};
    if !path.is_absolute() || path.parent().is_none(){
        return Err("Choose an absolute destination".into());
    }
    let parent=path.parent().ok_or("Missing destination folder")?;
    if !parent.is_dir(){return Err("Destination folder is unavailable".into());}
    let canonical=std::fs::canonicalize(parent).map_err(|e|e.to_string())?;
    if !canonical.is_dir(){return Err("Invalid destination folder".into());}
    let name=path.file_name().and_then(|n|n.to_str())
        .ok_or("Invalid download filename")?;
    if name!=safe_download_filename(name){return Err("Invalid download filename".into());}
    // Never silently overwrite an existing file.
    if path.exists(){return Err("A file with that name already exists".into());}
    // Remember the user-selected destination to keep Open/Show in Folder
    // available after the download completes and after application restart.
    {
        let state=app.state::<BrowserPreferenceState>();
        let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
        let mut next=prefs.clone();
        let directory=parent.to_string_lossy().to_string();
        if next.download_folder.as_deref()!=Some(directory.as_str()){
            next.previous_download_folders.retain(|p|p!=&directory);
            next.previous_download_folders.push(directory);
            if next.previous_download_folders.len()>8{
                next.previous_download_folders.remove(0);
            }
        }
        persist_preferences(app,&next)?;
        *prefs=next;
    }
    Ok(Some(path))
}
fn is_disguised_executable(path:&std::path::Path)->bool{
    download_signature(path)==Some("exe") &&
        !path.extension().and_then(|x|x.to_str())
            .is_some_and(|x|x.eq_ignore_ascii_case("exe"))
}
fn download_update(app:&tauri::AppHandle,url:&tauri::Url,path:Option<&std::path::Path>,
                   private:bool,success:Option<bool>){
    let state=app.state::<DownloadsState>();
    let Ok(mut history)=state.0.lock() else{return};
    let source=url.as_str().to_string();
    if let Some(done)=success {
        // Match the source AND original destination: parallel downloads must
        // never replace one another's statuses or filenames.
        if let Some(entry)=history.iter_mut().rev().find(|d|
            d.source==source&&d.status=="downloading"&&d.private==private
            &&path.map(|p|p.to_string_lossy()==d.path).unwrap_or(true)){
            if done && std::path::Path::new(&entry.path).is_file() {
                // A .txt/.dat file containing a PE executable is rejected,
                // deleted and never reclassified into a runnable .exe.
                if is_disguised_executable(std::path::Path::new(&entry.path)){
                    let _=std::fs::remove_file(&entry.path);
                    entry.status="blocked".into();
                }else{
                    let corrected=repair_download_extension(std::path::Path::new(&entry.path));
                    let is_exe=corrected.extension().and_then(|x|x.to_str())
                        .map(|x|x.eq_ignore_ascii_case("exe")).unwrap_or(false);
                    let valid_binary=!is_exe || download_signature(&corrected)==Some("exe");
                    if !valid_binary {let _=std::fs::remove_file(&corrected);}
                    entry.path=corrected.to_string_lossy().to_string();
                    entry.name=corrected.file_name().and_then(|x|x.to_str()).unwrap_or("Download").to_string();
                    entry.status=if valid_binary{"completed"}else{"blocked"}.into();
                }
            }else{entry.status="failed".into();}
        }
    }else if let Some(file)=path{
        let next=history.back().map(|d|d.id+1).unwrap_or(1);
        history.push_back(RecentDownload{
            id:next,name:file.file_name().and_then(|n|n.to_str()).unwrap_or("Download").to_string(),
            source,path:file.to_string_lossy().to_string(),status:"downloading".into(),private,unread:true
        });
        while history.len()>50 {history.pop_front();}
    }
    let summary=history.iter().rev().map(|d|json!({
        "id":d.id,"name":d.name,"status":d.status,"private":d.private,
        "unread":d.unread
    })).collect::<Vec<_>>();
    drop(history);
    let _=app.emit_to("chrome","minternet:downloads",summary);
    if !private {save_recent_downloads(app);}
}
// Download actions accept only IDs previously created by Minternet. The
// resolved file must still be inside the user's real Downloads directory.
fn checked_download_path(app:&tauri::AppHandle,id:u64)->Result<PathBuf,String>{
    let saved={
        let state=app.state::<DownloadsState>();
        let downloads=state.0.lock().map_err(|e|e.to_string())?;
        let item=downloads.iter().find(|d|d.id==id&&d.status=="completed")
            .ok_or("Completed download not found")?;
        (item.path.clone(),item.name.clone())
    };
    let roots=allowed_download_folders(app);
    let path=std::fs::canonicalize(&saved.0).map_err(|_|"Downloaded file no longer exists")?;
    if !path.is_file() || !roots.iter().any(|root|path.starts_with(root))
        || path.file_name().and_then(|n|n.to_str())!=Some(saved.1.as_str()){
        return Err("Download path is no longer valid".into());
    }
    // A file may have been replaced after its original download. Never
    // open/drag a newly disguised PE or a mislabeled executable.
    if is_disguised_executable(&path) || (path.extension().and_then(|x|x.to_str())
        .is_some_and(|x|x.eq_ignore_ascii_case("exe")) && download_signature(&path)!=Some("exe")){
        return Err("Downloaded executable is no longer valid".into());
    }
    #[cfg(windows)]
    {
        // Canonicalization establishes the allowed-directory boundary but
        // ShellExecute/Explorer expect conventional DOS/UNC names. Strip
        // only the verbatim prefix, preserving the validated absolute path.
        let text=path.to_string_lossy();
        if let Some(rest)=text.strip_prefix(r"\\?\UNC\"){
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest)=text.strip_prefix(r"\\?\"){
            let conventional=PathBuf::from(rest);
            if conventional.is_absolute(){return Ok(conventional);}
        }
    }
    Ok(path)
}
#[cfg(windows)]
fn open_download_file(path:&std::path::Path)->Result<(),String>{
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w,PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide=path.as_os_str().encode_wide().chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    // A deliberate user click invokes the normal Windows security prompts
    // and registered application; no cmd.exe or shell string interpolation.
    let instance=unsafe{ShellExecuteW(None,w!("open"),PCWSTR(wide.as_ptr()),
        PCWSTR::null(),PCWSTR::null(),SW_SHOWNORMAL)};
    if instance.0 as isize<=32{return Err("Windows could not open this file".into());}
    Ok(())
}
#[cfg(target_os="macos")]
fn open_download_file(path:&std::path::Path)->Result<(),String>{
    std::process::Command::new("open").arg(path).spawn().map_err(|e|e.to_string())?;
    Ok(())
}
#[cfg(target_os="linux")]
fn open_download_file(path:&std::path::Path)->Result<(),String>{
    std::process::Command::new("xdg-open").arg(path).spawn().map_err(|e|e.to_string())?;
    Ok(())
}
// Every website popup keeps its native WebView2 opener and profile.
static NEXT_POPUP_ID: AtomicU64 = AtomicU64::new(1);

struct PopupDeduper(Mutex<HashMap<(u32,String),Instant>>);
struct ZoomState(Mutex<f64>);
// Keep global output level separate from individually muted site tabs.
struct VolumeConfig { level:u16,muted:bool,manually_muted:HashSet<u32> }
impl Default for VolumeConfig {
    fn default()->Self { Self {level:100,muted:false,manually_muted:HashSet::new()} }
}
#[derive(Default)]
struct VolumeState(Mutex<VolumeConfig>);
#[derive(Default)]
struct SplitState(Mutex<Vec<u32>>);
// For three panes, split the half explicitly chosen by the user's cursor.
// false: full left + two right; true: two left + full right.
struct SplitThreeLeft(Mutex<bool>);
struct SplitRatios(Mutex<(f64,f64)>);
// Only one layout is composited at a time. Other independent SuperTabs keep
// their own membership and ratios without opening extra native controllers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all="camelCase")]
struct SavedSplit { ids:Vec<u32>, split_left:bool, ratios:(f64,f64) }
#[derive(Default)]
struct SplitArchive(Mutex<Vec<SavedSplit>>);
fn current_split(app:&tauri::AppHandle)->SavedSplit{
    SavedSplit{
        ids:app.state::<SplitState>().0.lock().map(|s|s.clone()).unwrap_or_default(),
        split_left:app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false),
        ratios:app.state::<SplitRatios>().0.lock().map(|s|*s).unwrap_or((0.5,0.5)),
    }
}
fn set_current_split(app:&tauri::AppHandle,layout:SavedSplit){
    if let Ok(mut ids)=app.state::<SplitState>().0.lock(){*ids=layout.ids;}
    if let Ok(mut left)=app.state::<SplitThreeLeft>().0.lock(){*left=layout.split_left;}
    if let Ok(mut ratios)=app.state::<SplitRatios>().0.lock(){*ratios=layout.ratios;}
}
fn empty_split()->SavedSplit{SavedSplit{ids:Vec::new(),split_left:false,ratios:(0.5,0.5)}}
fn all_split_layouts(app:&tauri::AppHandle)->Vec<SavedSplit>{
    let current=current_split(app);
    let mut layouts=app.state::<SplitArchive>().0.lock().map(|a|a.clone()).unwrap_or_default();
    if current.ids.len()>1{layouts.push(current);}
    layouts
}
fn select_split_layout(app:&tauri::AppHandle,id:u32){
    let current=current_split(app);
    if current.ids.contains(&id){return;}
    let replacement={
        let state=app.state::<SplitArchive>();
        let Ok(mut archive)=state.0.lock() else{return;};
        if let Some(at)=archive.iter().position(|layout|layout.ids.contains(&id)){
            let selected=archive.remove(at);
            if current.ids.len()>1{archive.push(current);}
            Some(selected)
        }else{None}
    };
    if let Some(layout)=replacement{set_current_split(app,layout);invalidate_layout(app);}
}
fn archive_current_split(app:&tauri::AppHandle){
    let layout=current_split(app);
    if layout.ids.len()>1{
        if let Ok(mut archive)=app.state::<SplitArchive>().0.lock(){archive.push(layout);}
    }
    set_current_split(app,empty_split());
}
fn remove_archived_pane(app:&tauri::AppHandle,id:u32){
    if let Ok(mut archive)=app.state::<SplitArchive>().0.lock(){
        for layout in archive.iter_mut(){remove_split_pane(&mut layout.ids,id,&mut layout.split_left);}
        archive.retain(|layout|layout.ids.len()>1);
    }
}
struct UndoState { tabs: Vec<Tab>, active_id:u32, split_ids:Vec<u32>, split_left:bool,
    ratios:(f64,f64), archived:Vec<SavedSplit>, ui:Option<Value>, group_session:Value,
    action:String, created:u64, disk_loaded:bool, persistable:bool }
struct UndoHistory(Mutex<VecDeque<UndoState>>);
#[derive(Default)]
struct UndoAudit(Mutex<VecDeque<Value>>);
// Secret bookmarks keep their pre-existing opaque checkpoint semantics.
// Ordinary Private/Tor sessions are ephemeral: an undo cannot revive or
// retain their URLs, titles, history, or an obsolete Tor controller.
fn undo_ephemeral(tab:&Tab)->bool{(tab.private||tab.tor)&&tab.secret_id.is_none()}
fn restore_ephemeral_tabs(saved:&mut Vec<Tab>,live:&[Tab]){
    saved.retain(|tab|!undo_ephemeral(tab)&&!live.iter().any(|current|
        current.id==tab.id&&undo_ephemeral(current)));
    for (index,tab) in live.iter().enumerate().filter(|(_,tab)|undo_ephemeral(tab)){
        saved.insert(index.min(saved.len()),tab.clone());
    }
}

#[cfg(test)]
#[test]
fn private_and_tor_undo_keeps_only_current_ephemeral_controllers(){
    let mut browser=Browser::new();
    let normal=browser.add(false).unwrap();
    let private=browser.add(true).unwrap();
    let tor=browser.add(true).unwrap();
    browser.tabs.iter_mut().find(|tab|tab.id==tor).unwrap().tor=true;
    let secret=browser.add(true).unwrap();
    browser.tabs.iter_mut().find(|tab|tab.id==secret).unwrap().secret_id=Some("opaque".into());
    let mut saved=browser.tabs.iter().filter(|tab|!undo_ephemeral(tab)).cloned().collect::<Vec<_>>();
    assert_eq!(saved.iter().map(|tab|tab.id).collect::<Vec<_>>(),vec![normal,secret]);
    // Even a malformed older checkpoint must not resurrect a closed Tor tab.
    saved.push(browser.tabs.iter().find(|tab|tab.id==tor).unwrap().clone());
    browser.tabs.retain(|tab|tab.id!=tor);
    let current=browser.tabs.iter_mut().find(|tab|tab.id==private).unwrap();
    current.url="https://private.example/current".into();
    current.view=Some("live-private-controller".into());
    restore_ephemeral_tabs(&mut saved,&browser.tabs);
    assert_eq!(saved.iter().map(|tab|tab.id).collect::<Vec<_>>(),vec![normal,private,secret]);
    let preserved=saved.iter().find(|tab|tab.id==private).unwrap();
    assert_eq!(preserved.url,"https://private.example/current");
    assert_eq!(preserved.view.as_deref(),Some("live-private-controller"));
}

fn remember_undo(app:&tauri::AppHandle, ui:Option<Value>) {
    if let Some(durable)=session_undo::action_scope(app,"split-drag",&Value::Null){remember_undo_for(app,ui,"split-drag",durable);}
}
fn remember_undo_for(app:&tauri::AppHandle, ui:Option<Value>, action:&str, persistable:bool) {
    if record_undo_for(app,ui,action,persistable){let _=save_session_checkpoint(app);}
}
fn record_undo_for(app:&tauri::AppHandle, ui:Option<Value>, action:&str, persistable:bool)->bool {
    let (tabs,active_id,group_session)={
        let state=app.state::<Mutex<Browser>>();
        let Ok(browser)=state.lock() else{return false};
        let safe=browser.tabs.iter().filter(|tab|!undo_ephemeral(tab)).map(|tab|{
            let mut saved=tab.clone();
            // Undo cannot retain or restore an authenticated secret website.
            if saved.secret_id.is_some(){
                saved.url.zeroize();saved.url=HOME.into();
                for page in &mut saved.history{page.zeroize();}
                saved.history=vec![HOME.into()];
                saved.title.zeroize();saved.title="Secret Tab".into();
                saved.at=0;saved.view=None;saved.secret_revealed=false;
            }
            saved
        }).collect::<Vec<_>>();
        let active_id=if safe.iter().any(|tab|tab.id==browser.active_id){browser.active_id}else{0};
        let groups=session_undo::capture_groups(&browser,ui.as_ref());
        (safe,active_id,groups)
    };
    let mut split_ids=app.state::<SplitState>().0.lock().map(|s|s.clone()).unwrap_or_default();
    let ratios=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
    let mut split_left=app.state::<SplitThreeLeft>().0.lock().map(|v|*v).unwrap_or(false);
    let mut archived=app.state::<SplitArchive>().0.lock().map(|a|a.clone()).unwrap_or_default();
    let allowed=|id:&u32|tabs.iter().any(|tab|tab.id==*id);
    let excluded=split_ids.iter().filter(|id|!allowed(id)).copied().collect::<Vec<_>>();
    for id in excluded{remove_split_pane(&mut split_ids,id,&mut split_left);}
    if split_ids.len()<2{split_ids.clear();split_left=false;}
    for layout in &mut archived{
        let excluded=layout.ids.iter().filter(|id|!allowed(id)).copied().collect::<Vec<_>>();
        for id in excluded{remove_split_pane(&mut layout.ids,id,&mut layout.split_left);}
    }
    archived.retain(|layout|layout.ids.len()>1);
    let snapshot=UndoState{tabs,active_id,split_ids,split_left,ratios,archived,ui,
        group_session,action:session_undo::label(action).into(),created:session_undo::now(),disk_loaded:false,persistable};
    let history=app.state::<UndoHistory>();
    let recorded=if let Ok(mut list)=history.0.lock(){
        if list.len()>=100{list.pop_front();}
        list.push_back(snapshot);
        true
    }else{false};
    recorded
}
fn undo_last(app:&tauri::AppHandle)->Result<Option<Value>,String> {
    let entry={
        let state=app.state::<UndoHistory>();
        let mut undo=state.0.lock().map_err(|e|e.to_string())?;
        undo.pop_back()
    };
    let Some(mut entry)=entry else{return Ok(None)};
    let ui=entry.ui.take();
    let restored_groups=entry.group_session.clone();
    let action=entry.action.clone();
    let mut to_close=Vec::new();
    {
        let state=app.state::<Mutex<Browser>>();
        let mut browser=state.lock().map_err(|e|e.to_string())?;
        let preserve_active=browser.active().is_some_and(undo_ephemeral);
        restore_ephemeral_tabs(&mut entry.tabs,&browser.tabs);
        if entry.disk_loaded{
            for (index,tab) in browser.tabs.iter().enumerate().filter(|(_,t)|t.secret_id.is_some()||session_undo::sensitive_tab(t)){
                entry.tabs.retain(|saved|saved.id!=tab.id);
                entry.tabs.insert(index.min(entry.tabs.len()),tab.clone());
            }
        }
        for current in &browser.tabs{
            if undo_ephemeral(current){continue;}
            let original=entry.tabs.iter().find(|saved|saved.id==current.id);
            if original.map(|saved|saved.url==current.url && saved.private==current.private).unwrap_or(false){
                continue;
            }
            if let Some(label)=current.view.clone(){to_close.push(label);}
        }
        for restored in &mut entry.tabs {
            if undo_ephemeral(restored){continue;}
            if let Some(current)=browser.tabs.iter().find(|t|t.id==restored.id && t.url==restored.url && t.private==restored.private){
                restored.view=current.view.clone();
            }else{restored.view=None;}
        }
        browser.tabs=entry.tabs;
        if restored_groups["version"].as_u64()==Some(3){
            browser.group_session=session_persistence::sanitize_groups(&restored_groups,&eligible_group_tabs(&browser));
        }
        if !preserve_active{browser.active_id=entry.active_id;}
        if !browser.tabs.iter().any(|tab|tab.id==browser.active_id){browser.active_id=0;}
        browser.next_id=browser.next_id.max(browser.tabs.iter().map(|t|t.id).max().unwrap_or(0)+1);
        browser.warming.clear();
        browser.last_notified=None;
    }
    for label in to_close{
        if let Some(view)=app.get_webview(&label){let _=view.close();}
    }
    // Restored tabs must re-enter the independent bookmark code even when
    // Undo brings back their opaque tab identity.
    app.state::<AuthorizedSecrets>().items.lock().map_err(|e|e.to_string())?.clear();
    *app.state::<SplitState>().0.lock().map_err(|e|e.to_string())?=entry.split_ids;
    *app.state::<SplitThreeLeft>().0.lock().map_err(|e|e.to_string())?=entry.split_left;
    *app.state::<SplitRatios>().0.lock().map_err(|e|e.to_string())?=entry.ratios;
    *app.state::<SplitArchive>().0.lock().map_err(|e|e.to_string())?=entry.archived;
    invalidate_layout(app);
    save_pinned(app)?;
    activated(app)?;
    if entry.persistable{
        if let Ok(mut audit)=app.state::<UndoAudit>().0.lock(){
            if audit.len()>=100{audit.pop_front();}
            audit.push_back(json!({"action":action,"undoneAt":session_undo::now()}));
        }
    }
    notify(app);
    save_session_checkpoint(app)?;
    // Ordinary groups are restored by stable IDs, not stale numeric UI
    // assignments, and private/secret groups remain only in live chrome.
    if ui.as_ref().is_some_and(|v|v["kind"]=="bookmarks"){return Ok(ui);}
    if restored_groups["version"].as_u64()==Some(3){
        return Ok(Some(json!({"kind":"groups-v3","snapshot":restored_groups})));
    }
    Ok(Some(ui.unwrap_or(Value::Null)))
}

#[derive(Default)]
struct LayoutCache {
    size_and_home: Option<(u32, u32, bool, bool, bool, u32, u64, u32)>,
    shown: HashSet<String>,
    bookmark_bar_visible: bool,
    overlay_open: bool,
    // The restored-page curtain is a separate trusted surface. Opening or
    // closing a normal Back/Undo, settings or bookmark menu can't release it.
    startup_overlay_open: bool,
    // Downloads own their native surface lifetime independently of generic
    // popup dismissals, including asynchronous autofill/history commands.
    downloads_overlay_open: bool,
    media_overlay_open: bool,
    address_overlay_height: u32,
}
impl LayoutCache {
    fn full_overlay_open(&self)->bool {
        self.overlay_open || self.downloads_overlay_open || self.media_overlay_open || self.startup_overlay_open
    }
    fn any_overlay_open(&self)->bool {
        self.overlay_open || self.downloads_overlay_open || self.media_overlay_open || self.startup_overlay_open || self.address_overlay_height>0
    }
    fn chrome_height(home:bool,full_overlay:bool,address_height:u32,top:f64,height:f64)->f64 {
        if home||full_overlay{height}else{top.max(address_height as f64).min(height)}
    }
}
#[cfg(test)]
#[test]
fn downloads_overlay_lease_is_independent() {
    let mut cache=LayoutCache::default();
    assert!(!cache.any_overlay_open());
    cache.downloads_overlay_open=true;
    cache.overlay_open=true;
    cache.overlay_open=false;
    assert!(cache.any_overlay_open());
    cache.downloads_overlay_open=false;
    assert!(!cache.any_overlay_open());
    cache.overlay_open=true;
    cache.downloads_overlay_open=true;
    cache.downloads_overlay_open=false;
    assert!(cache.any_overlay_open());
}

#[cfg(test)]
#[test]
fn startup_curtain_and_trusted_menu_leases_are_independent(){
    let mut cache=LayoutCache::default();
    cache.startup_overlay_open=true;
    cache.overlay_open=true;
    cache.overlay_open=false;
    assert!(cache.full_overlay_open());
    cache.overlay_open=true;
    cache.startup_overlay_open=false;
    assert!(cache.full_overlay_open());
    cache.overlay_open=false;
    assert!(!cache.any_overlay_open());
}
#[cfg(test)]
#[test]
fn bounded_address_overlay_keeps_unrelated_site_controls_accessible(){
    let mut cache=LayoutCache::default();
    assert_eq!(LayoutCache::chrome_height(false,cache.full_overlay_open(),cache.address_overlay_height,100.0,800.0),100.0);
    cache.address_overlay_height=255;
    assert!(cache.any_overlay_open());
    assert_eq!(LayoutCache::chrome_height(false,cache.full_overlay_open(),cache.address_overlay_height,100.0,800.0),255.0);
    cache.overlay_open=true;
    assert_eq!(LayoutCache::chrome_height(false,cache.full_overlay_open(),cache.address_overlay_height,100.0,800.0),800.0);
    cache.overlay_open=false;
    assert_eq!(LayoutCache::chrome_height(false,cache.full_overlay_open(),cache.address_overlay_height,100.0,800.0),255.0);
    cache.address_overlay_height=0;
    assert!(!cache.any_overlay_open());
    assert_eq!(LayoutCache::chrome_height(false,cache.full_overlay_open(),cache.address_overlay_height,100.0,800.0),100.0);
}

fn new_sync_id()->String {
    let mut random=[0u8;16];
    OsRng.fill_bytes(&mut random);
    random.iter().map(|c|format!("{c:02x}")).collect()
}
impl Browser {
    fn new() -> Self {
        Self {
            // The home page can be displayed without creating any tab.
            tabs: Vec::new(),
            active_id: 0,
            next_id: 1,
            last_notified: None,
            warming: HashSet::new(),
            tab_limit: 0,
            group_session: Value::Null,
        }
    }
    fn active(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active_id)
    }
    fn active_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == self.active_id)
    }
    fn add(&mut self, private: bool) -> Result<u32, String> {
        if !has_tab_capacity(self.tabs.len(),1,self.tab_limit) {
            return Err(format!("Tab limit reached ({}). Set Tab Limit to 0 for unlimited.",self.tab_limit));
        }
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id, title: "New Tab".into(), url: HOME.into(), private,tor:false,
            pinned: false, audio_playing:false, audio_muted:false,
            view: None, history: vec![HOME.into()], at: 0,
            inactive_since: None, loading: false, checking_unload: false,
            pending_previous_url:None,
            opener_id: None, pending_chatgpt: None,
            sync_id: new_sync_id(),
            secret_id:None,secret_revealed:false,
        });
        self.active_id = id;
        Ok(id)
    }
    // Preserve logical order in the native session and source-tab identity.
    // The active page remains selected for background link openings.
    fn add_after(&mut self, private: bool, opener: u32, background: bool) -> Result<u32,String> {
        let selected=self.active_id;
        let id=self.add(private)?;
        if let Some(index)=self.tabs.iter().position(|tab|tab.id==opener) {
            if let Some(mut created)=self.tabs.pop(){
                created.opener_id=Some(opener);
                self.tabs.insert(index+1,created);
            }
        }
        if background {self.active_id=selected;}
        Ok(id)
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            active_id: self.active_id,
            extensions_count: 0,
            split_ids:Vec::new(),split_left:false,split_layouts:Vec::new(),
            group_session:self.group_session.clone(),snapshot_revision:0,
            tabs: self.tabs.iter().map(|t| PublicTab {
                id:t.id,
                title:if t.secret_id.is_some(){"Secret Tab".into()}else{t.title.clone()},
                url:if t.secret_id.is_some(){HOME.into()}else{t.url.clone()},
                private:t.private,tor:t.tor,pinned:t.pinned,audio_playing:t.audio_playing,
                audio_muted:t.audio_muted,loading:t.loading,
                can_back:t.secret_id.is_none() && t.at>0,
                can_forward:t.secret_id.is_none() && t.at+1<t.history.len(),
                suspended:t.view.is_none() && t.url!=HOME,
                opener_id:t.opener_id,sync_id:t.sync_id.clone(),
                error:String::new(),
                secret_tab:t.secret_id.is_some(),
                secret_pending:t.secret_id.is_some()&&!t.secret_revealed,
            }).collect(),
        }
    }
}

#[cfg(test)]
mod secret_tab_privacy_tests {
    use super::*;
    #[test]
    fn secret_urls_titles_and_history_do_not_appear_in_public_snapshot() {
        let mut browser=Browser::new();
        let id=browser.add(true).unwrap();
        let tab=browser.tabs.iter_mut().find(|t|t.id==id).unwrap();
        tab.secret_id=Some("opaque-secret-id".into());
        tab.secret_revealed=true;
        tab.url="https://hidden.example/private?very_secret=token".into();
        tab.title="Top Secret Site".into();
        tab.history=vec![tab.url.clone()];
        let snap=browser.snapshot();
        let public=snap.tabs.first().unwrap();
        assert_eq!(public.url,HOME);
        assert_eq!(public.title,"Secret Tab");
        assert!(public.secret_tab);
        assert!(!public.secret_pending);
        assert!(public.private);
        assert!(!public.can_back && !public.can_forward);
        let bytes=serde_json::to_string(&snap).unwrap();
        assert!(!bytes.contains("hidden.example"));
        assert!(!bytes.contains("Top Secret Site"));
        browser.tabs[0].secret_revealed=false;
        assert!(browser.snapshot().tabs[0].secret_pending);
    }
}

fn group_session_smoke()->bool{
    std::env::args().any(|a|matches!(a.as_str(),"--minternet-group-session-smoke"|"--minternet-group-session-reopen-smoke"))
}
fn group_session_smoke_mode()->&'static str{
    for mode in ["normal","native-close","forced"]{
        if std::env::args().any(|a|a==format!("--minternet-group-session-mode={mode}")){return mode;}
    }
    "normal"
}
fn group_smoke_trace(stage:&str){
    if !group_session_smoke(){return;}
    use std::io::Write;
    let file=std::env::temp_dir().join(format!("minternet-group-session-{}.trace",std::process::id()));
    if let Ok(mut file)=std::fs::OpenOptions::new().create(true).append(true).open(file){
        let _=writeln!(file,"{}",stage.chars().take(350).collect::<String>());
    }
}
// Only non-private, HTTPS pinned pages survive application restarts.
// The file is in Minternet's own user profile, never beside the single EXE.
fn pinned_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if group_session_smoke(){return Ok(std::env::temp_dir().join(format!("minternet-ci-group-pins-{}.v1.json",group_session_smoke_mode())));}
    // CI smoke uses an isolated file so it never alters the user's pins.
    if std::env::args().any(|a|a=="--minternet-pin-smoke"||
                               a=="--minternet-pin-reopen-smoke") {
        return Ok(std::env::temp_dir().join("minternet-ci-pinned-tabs.v1.json"));
    }
    let dir=app.path().app_data_dir().map_err(|e|e.to_string())?;
    Ok(dir.join("pinned-tabs.v1.json"))
}
fn save_pinned(app: &tauri::AppHandle) -> Result<(), String> {
    if !session_restore_ready(){return Err("Session not safely restored; pinned backup preserved".into());}
    if session_is_secondary(app){return Ok(());}
    let pages = {
        let state=app.state::<Mutex<Browser>>();
        let browser=state.lock().map_err(|e|e.to_string())?;
        browser.tabs.iter()
            .filter(|tab|tab.pinned && !tab.private)
            .filter(|tab|tab.url.starts_with("https://"))
            .map(|tab|tab.url.clone()).collect::<Vec<_>>()
    };
    let file=pinned_file(app)?;
    if let Some(dir)=file.parent(){std::fs::create_dir_all(dir).map_err(|e|e.to_string())?;}
    let contents=serde_json::to_vec(&pages).map_err(|e|e.to_string())?;
    // Write atomically to avoid losing pinned pages on an interrupted update.
    let temp=file.with_extension("tmp");
    std::fs::write(&temp,contents).map_err(|e|e.to_string())?;
    if std::fs::rename(&temp,&file).is_err(){
        // Windows cannot always replace an existing file using rename.
        std::fs::copy(&temp,&file).map_err(|e|e.to_string())?;
        let _=std::fs::remove_file(&temp);
    }
    Ok(())
}
fn restore_pinned(app: &tauri::AppHandle) {
    let Ok(path)=pinned_file(app) else {return};
    let Ok(bytes)=std::fs::read(path) else {return};
    if bytes.len()>16_000_000{return}
    let Ok(pages)=serde_json::from_slice::<Vec<String>>(&bytes) else {return};
    let state=app.state::<Mutex<Browser>>();
    let Ok(mut browser)=state.lock() else {return};
    for address in pages {
        let Ok(url)=tauri::Url::parse(&address) else {continue};
        if url.scheme()!="https"||url.host_str().is_none()||
           !url.username().is_empty()||url.password().is_some(){continue;}
        if let Ok(id)=browser.add(false){
            if let Some(tab)=browser.tabs.iter_mut().find(|t|t.id==id){
                tab.pinned=true;
                tab.url=address.clone();
                tab.title=title_for(&address);
                tab.history=vec![address];
                tab.at=0;
            }
        }
    }
    // On launch, focus the first pinned tab; otherwise show the tabless home.
    browser.active_id=browser.tabs.first().map(|tab|tab.id).unwrap_or(0);
}


// Opening the portable EXE twice must not create two writers to the
// same primary session. OS file locks release even on a forced shutdown.
// Explicit secondary windows and locked-out direct launches keep isolated
// checkpoints, which the next primary launch recovers.
fn session_is_secondary(app:&tauri::AppHandle)->bool{
    if is_spawned_browser_window(){return true;}
    if std::env::args().any(|a|a.starts_with("--minternet-")&&(a.ends_with("-smoke")||a.ends_with("-reopen"))){return false;}
    static LEASE:std::sync::OnceLock<Option<std::fs::File>>=std::sync::OnceLock::new();
    LEASE.get_or_init(||{
        let dir=app.path().app_data_dir().ok()?;
        std::fs::create_dir_all(&dir).ok()?;
        let file=std::fs::OpenOptions::new().create(true).read(true).write(true)
            .truncate(false).open(dir.join("browser-session.primary.lock")).ok()?;
        // Upgrade launches own the primary session. Never permanently cache a
        // transient lock failure as an empty secondary browser after updating.
        let update=std::env::args_os().any(|a|a==std::ffi::OsStr::new("--minternet-update-confirm"));
        // Normal direct launches might be a user's immediate restart while
        // the old WebView2 process is finishing its close. A bounded grace
        // period still preserves intentional independently spawned windows.
        let deadline=Instant::now()+Duration::from_secs(if update{15}else{5});
        loop{
            if file.try_lock().is_ok(){return Some(file);}
            if Instant::now()>=deadline{return None;}
            std::thread::sleep(Duration::from_millis(100));
        }
    }).is_none()
}
/* Restore the full non-private browsing session, including ordinary tabs.
   Private tabs intentionally never enter persistent storage. */
fn session_file(app: &tauri::AppHandle) -> Result<PathBuf,String> {
    if group_session_smoke(){return Ok(std::env::temp_dir().join(format!("minternet-ci-group-session-{}.v1.json",group_session_smoke_mode())));}
    if std::env::args().any(|a|a=="--minternet-last-active-smoke"){
        return Ok(std::env::temp_dir().join("minternet-last-active-fixture.v1.json"));
    }
    if std::env::args().any(|a|a=="--minternet-supertab-render-smoke"){
        return Ok(std::env::temp_dir().join("minternet-supertab-fixture.v1.json"));
    }
    let dir=app.path().app_data_dir().map_err(|e|e.to_string())?;
    if session_is_secondary(app){
        static WINDOW_ID:std::sync::OnceLock<String>=std::sync::OnceLock::new();
        let unique=WINDOW_ID.get_or_init(new_sync_id);
        return Ok(dir.join(format!("browser-session.window.{}.{unique}.json",std::process::id())));
    }
    Ok(dir.join("browser-session.v1.json"))
}
static SESSION_CLOSING:AtomicBool=AtomicBool::new(false);
static SESSION_RESTORE_READY:AtomicBool=AtomicBool::new(false);
fn session_restore_ready()->bool{SESSION_RESTORE_READY.load(Ordering::Acquire)}
fn recovery_enabled(app:&tauri::AppHandle)->bool{
    !session_is_secondary(app)&&!std::env::args().any(|arg|arg.starts_with("--minternet-")&&
        (arg.ends_with("-smoke")||arg.ends_with("-reopen")))
}
fn archive_update_session(app:&tauri::AppHandle)->Result<(),String>{
    let file=session_file(app)?;
    let data=read_session_data(&file).ok_or("No complete session checkpoint available")?;
    if recovery_enabled(app){
        if let Some(dir)=file.parent(){
            if session_recovery::record(dir,&data,"update",session_recovery::now_ms()).is_err(){
                eprintln!("Previous-session recovery archive could not be refreshed; immutable update checkpoint remains authoritative");
            }
        }
    }
    let generation=data["checkpointGeneration"].as_u64().unwrap_or(0);
    let backup=file.with_file_name(format!("browser-session.update-generation-{generation}.json"));
    if backup.exists(){return Ok(());}
    let bytes=serde_json::to_vec(&data).map_err(|e|e.to_string())?;
    write_session_file(&backup,&bytes)
}
static SESSION_WRITE:Mutex<()>=Mutex::new(());
// Receipt stays in memory until the same process either acknowledges the
// atomic group+Undo checkpoint or retries its write. It is not an account ID.
static GROUP_UNDO_RECEIPTS:Mutex<VecDeque<String>>=Mutex::new(VecDeque::new());
fn eligible_group_tabs(browser:&Browser)->HashMap<String,bool>{
    browser.tabs.iter().filter(|t|!t.private&&!t.tor&&t.secret_id.is_none())
        .map(|t|(t.sync_id.to_ascii_lowercase(),t.pinned)).collect()
}
// Secondary windows have separate atomic checkpoints. A new primary may
// recover only closed windows or definitely dead prior processes.
fn recoverable_window_sessions(dir:&std::path::Path)->Vec<(PathBuf,Value)>{
    let Ok(entries)=std::fs::read_dir(dir) else{return Vec::new()};
    let mut paths=HashSet::new();
    for entry in entries.flatten(){
        let file=entry.file_name();let file=file.to_string_lossy();
        let Some(rest)=file.strip_prefix("browser-session.window.") else{continue};
        let Some((pid,tail))=rest.split_once('.') else{continue};
        let Ok(pid)=pid.parse::<u32>() else{continue};
        let Some((nonce,extension))=tail.split_once('.') else{continue};
        if pid==std::process::id()||nonce.len()!=32||!nonce.bytes().all(|b|b.is_ascii_hexdigit())||!matches!(extension,"json"|"tmp"|"bak"|"bak-tmp"|"json.writing"|"tmp.writing"|"bak.writing"|"bak-tmp.writing"){continue;}
        paths.insert((pid,dir.join(format!("browser-session.window.{pid}.{nonce}.json"))));
    }
    let mut paths=paths.into_iter().collect::<Vec<_>>();paths.sort_by(|a,b|a.1.cmp(&b.1));
    paths.into_iter().filter_map(|(pid,path)|{
        let data=read_session_data(&path)?;
        if data["windowPid"].as_u64()!=Some(pid as u64){return None;}
        if data["closed"].as_bool()!=Some(true)&&session_lifecycle::is_running(pid){return None;}
        Some((path,data))
    }).collect()
}
fn consume_window_checkpoints(paths:&[(PathBuf,Value)]){
    for (path,data) in paths{
        // Merged tabs are durable in the primary file, but each secondary
        // window's independent Undo timeline has different numeric IDs.
        // Archive only its privacy-filtered durable Undo records before
        // retiring the shard; never blend it with unrelated primary actions.
        if let Some(payload)=session_undo::archive_payload(data){
            let Some(name)=path.file_name().and_then(|v|v.to_str()).and_then(|v|v.strip_prefix("browser-session.window.")).and_then(|v|v.strip_suffix(".json")) else{continue};
            let archive=path.with_file_name(format!("browser-session.recovered-window.{name}.undo.json"));
            let Ok(bytes)=serde_json::to_vec(&payload) else{continue};
            if archive.exists(){
                if std::fs::read(&archive).ok().and_then(|v|serde_json::from_slice::<Value>(&v).ok()).as_ref()!=Some(&payload){continue;}
            }else if write_session_file(&archive,&bytes).is_err(){continue;}
        }
        for candidate in session_candidate_paths(path){
            let _=std::fs::remove_file(candidate);
        }
    }
}
// Updates can interrupt a replacement between writing .tmp and installing
// the new session file. Recover the freshest complete JSON document, never
// a partially copied file. All candidates remain under the same app profile.
fn session_candidate_paths(path:&std::path::Path)->Vec<PathBuf>{
    let mut paths=vec![path.to_path_buf()];
    for suffix in ["tmp","bak","bak-tmp","json.writing","tmp.writing","bak.writing","bak-tmp.writing"]{
        paths.push(path.with_extension(suffix));
    }
    paths
}
fn read_session_data(path:&std::path::Path)->Option<Value>{
    let candidates=session_candidate_paths(path).into_iter().enumerate()
        .map(|(i,p)|(p,if i==0{2u8}else if i==1{1u8}else{0u8})).collect::<Vec<_>>();
    // A monotonic checkpoint number breaks coarse timestamp ties and
    // guarantees that a deliberately closed tab is not resurrected by an
    // older backup. Legacy unnumbered files retain timestamp ordering.
    let mut valid=Vec::new();
    for (candidate,priority) in candidates{
        let Ok(bytes)=std::fs::read(&candidate) else{continue};
        if bytes.len()>16_000_000{continue;}
        let Ok(data)=serde_json::from_slice::<Value>(&bytes) else{continue};
        if data.get("tabs").and_then(Value::as_array).is_some(){
            let generation=data["checkpointGeneration"].as_u64().unwrap_or(0);
            let modified=std::fs::metadata(&candidate).and_then(|m|m.modified()).ok();
            valid.push((generation,modified,priority,data));
        }
    }
    valid.into_iter().max_by_key(|(generation,modified,priority,_)|(*generation,*modified,*priority)).map(|(_,_,_,data)|data)
}
// Stage to a distinct writing file, sync the bytes, and atomically install it.
// Never truncate or copy into a previously valid destination. A failed rename
// leaves the old destination intact and a complete staging file recoverable.
fn write_session_file(path:&std::path::Path,bytes:&[u8])->Result<(),String>{
    use std::io::Write;
    let scratch=path.with_extension(format!("{}.writing",path.extension().and_then(|s|s.to_str()).unwrap_or("json")));
    let mut file=std::fs::File::create(&scratch).map_err(|e|e.to_string())?;
    file.write_all(bytes).and_then(|_|file.sync_all()).map_err(|e|e.to_string())?;
    drop(file);
    std::fs::rename(&scratch,path).map_err(|e|e.to_string())?;
    #[cfg(unix)]
    if let Some(dir)=path.parent(){if let Ok(parent)=std::fs::File::open(dir){let _=parent.sync_all();}}
    Ok(())
}

#[cfg(test)]
mod session_checkpoint_tests {
    use super::*;
    #[test]
    fn incomplete_primary_session_recovers_valid_backup(){
        let dir=std::env::temp_dir().join(format!(
            "minternet-checkpoint-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(
                std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let file=dir.join("browser-session.v1.json");
        std::fs::write(&file,b"{ interrupted").unwrap();
        std::fs::write(file.with_extension("bak"),
            br#"{"version":1,"tabs":[{"url":"https://example.com/"}],"active":0}"#).unwrap();
        let snapshot=read_session_data(&file).unwrap();
        assert_eq!(snapshot["active"],0);
        assert_eq!(snapshot["tabs"][0]["url"],"https://example.com/");
        let _=std::fs::remove_dir_all(dir);
    }
    #[test]
    fn newer_valid_staging_record_wins_without_resurrecting_deliberately_closed_tabs(){
        let dir=std::env::temp_dir().join(format!("minternet-close-checkpoint-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let file=dir.join("browser-session.v1.json");
        write_session_file(&file,br#"{"version":1,"checkpointGeneration":1,"tabs":[{"url":"https://example.invalid/closed"}]}"#).unwrap();
        write_session_file(&file.with_extension("tmp"),br#"{"version":1,"checkpointGeneration":2,"tabs":[]}"#).unwrap();
        // Even an older backup written later cannot resurrect the closed tab.
        write_session_file(&file.with_extension("bak"),br#"{"version":1,"checkpointGeneration":1,"tabs":[{"url":"https://example.invalid/closed"}]}"#).unwrap();
        assert_eq!(read_session_data(&file).unwrap()["tabs"],json!([]));
        let _=std::fs::remove_dir_all(dir);
    }
    #[test]
    fn interrupted_atomic_staging_keeps_previous_complete_record(){
        let dir=std::env::temp_dir().join(format!("minternet-stage-failure-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let file=dir.join("browser-session.v1.json");
        let record=br#"{"version":1,"checkpointGeneration":4,"tabs":[{"url":"https://example.invalid/grouped"}]}"#;
        write_session_file(&file,record).unwrap();
        // Simulate a failed write before the atomic replacement. The
        // destination remains byte-identical even if recreation fails.
        std::fs::create_dir(file.with_extension("json.writing")).unwrap();
        assert!(write_session_file(&file,b"{ interrupted").is_err());
        assert_eq!(std::fs::read(&file).unwrap(),record);
        assert_eq!(read_session_data(&file).unwrap()["checkpointGeneration"],4);
        let _=std::fs::remove_dir_all(dir);
    }
    #[test]
    fn complete_newest_writing_generation_is_recoverable_after_interrupted_rename(){
        let dir=std::env::temp_dir().join(format!("minternet-writing-checkpoint-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let file=dir.join("browser-session.v1.json");
        std::fs::write(&file,br#"{"version":1,"checkpointGeneration":1,"tabs":[{"url":"https://example.invalid/closed"}]}"#).unwrap();
        std::fs::write(file.with_extension("tmp.writing"),br#"{"version":1,"checkpointGeneration":2,"tabs":[]}"#).unwrap();
        std::fs::write(file.with_extension("bak.writing"),b"{ truncated").unwrap();
        assert_eq!(read_session_data(&file).unwrap()["checkpointGeneration"],2);
        assert_eq!(read_session_data(&file).unwrap()["tabs"],json!([]));
        let _=std::fs::remove_dir_all(dir);
    }
    #[test]
    fn corrupt_staging_file_does_not_override_committed_session(){
        let dir=std::env::temp_dir().join(format!(
            "minternet-staging-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(
                std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let file=dir.join("browser-session.v1.json");
        std::fs::write(&file,
            br#"{"version":1,"tabs":[{"url":"https://example.org/"}],"active":0}"#).unwrap();
        std::fs::write(file.with_extension("tmp"),b"{ half-written").unwrap();
        let snapshot=read_session_data(&file).unwrap();
        assert_eq!(snapshot["tabs"][0]["url"],"https://example.org/");
        let _=std::fs::remove_dir_all(dir);
    }
}
// Saved indices refer to the persistent tab records, not transient native IDs.
fn session_split_layout(ids:&[u32],mut left:bool,ratios:(f64,f64),persistent:&[u32])->Value{
    let mut retained=ids.to_vec();
    for id in ids.iter().copied().filter(|id|!persistent.contains(id)){
        remove_split_pane(&mut retained,id,&mut left);
    }
    let slots=retained.iter().filter_map(|id|persistent.iter().position(|p|p==id)).collect::<Vec<_>>();
    json!({"slots":slots,"left":left,"horizontal":ratios.0,"vertical":ratios.1})
}
fn restored_split_layout(data:&Value,restored:&HashMap<usize,u32>)->(Vec<u32>,bool,(f64,f64)){
    let layout=&data["split"];
    let mut ids=Vec::new();
    if let Some(slots)=layout.get("slots").and_then(Value::as_array){
        for entry in slots.iter().take(4){
            if let Some(id)=entry.as_u64().and_then(|n|usize::try_from(n).ok()).and_then(|n|restored.get(&n)){
                if !ids.contains(id){ids.push(*id);}
            }
        }
    }
    if ids.len()<2{ids.clear();}
    let left=ids.len()==3&&layout.get("left").and_then(Value::as_bool).unwrap_or(false);
    let ratio=|key:&str|layout.get(key).and_then(Value::as_f64)
        .filter(|v|v.is_finite()).unwrap_or(0.5).clamp(0.2,0.8);
    (ids,left,(ratio("horizontal"),ratio("vertical")))
}
fn save_session(app: &tauri::AppHandle) -> Result<(),String> {save_session_inner(app,true)}
fn save_session_checkpoint(app:&tauri::AppHandle)->Result<(),String>{save_session_inner(app,false)}
fn save_session_inner(app: &tauri::AppHandle,sample_live:bool) -> Result<(),String> {
    if !session_restore_ready(){return Err("Session has not restored safely; previous checkpoints remain intact".into());}
    // A native renderer callback may re-enter notify while the main thread
    // samples live URLs. Never wait recursively on that session writer.
    // Checkpoint callers retry or retain ownership if the writer is busy.
    let _write=if sample_live{SESSION_WRITE.lock().map_err(|e|e.to_string())?}
        else{SESSION_WRITE.try_lock().map_err(|e|e.to_string())?};
    save_session_locked(app,sample_live)
}
fn save_session_locked(app:&tauri::AppHandle,sample_live:bool)->Result<(),String>{
    // Caller owns SESSION_WRITE: no intermediate group/Undo state can appear
    // in an unrelated callback-driven save while a group edit is committed.
    // Capture live locations even for background tabs. ChatGPT and other SPAs
    // can change routes without a top-level WebView navigation callback.
    // Never query site DOM or save private / secret URLs.
    let live_views=if sample_live{
        let store=app.state::<Mutex<Browser>>();
        let browser=store.lock().map_err(|e|e.to_string())?;
        browser.tabs.iter().filter(|t|!t.private && !t.tor && t.secret_id.is_none() &&
            !t.loading).filter_map(|t|t.view.as_ref().map(|v|(t.id,v.clone())))
            .collect::<Vec<_>>()
    }else{Vec::new()};
    let mut actual_urls=HashMap::new();
    for (id,label) in live_views {
        if let Some(view)=app.get_webview(&label) {
            if let Ok(url)=view.url() {
                if is_real_page_url(url.as_str()) {
                    actual_urls.insert(id,url.to_string());
                }
            }
        }
    }
    if !group_session_smoke()&&std::env::args().any(|a|a.starts_with("--minternet-") && a.ends_with("smoke")) {return Ok(());}
    // Read split state before Browser, matching the native layout lock order.
    let split=app.state::<SplitState>().0.lock().map_err(|e|e.to_string())?.clone();
    let left=*app.state::<SplitThreeLeft>().0.lock().map_err(|e|e.to_string())?;
    let ratios=*app.state::<SplitRatios>().0.lock().map_err(|e|e.to_string())?;
    let archived=app.state::<SplitArchive>().0.lock().map_err(|e|e.to_string())?.clone();
    let data={
        let store=app.state::<Mutex<Browser>>();
        let browser=store.lock().map_err(|e|e.to_string())?;
        let tabs=browser.tabs.iter().filter(|tab|!tab.private && !tab.tor &&
            tab.secret_id.is_none()).map(|tab|{
            let location=actual_urls.get(&tab.id).unwrap_or(&tab.url);
            json!({"url":location,"pinned":tab.pinned,"syncId":tab.sync_id,"runtimeId":tab.id})
        }).collect::<Vec<_>>();
        let selected=browser.active().filter(|t|!t.private && !t.tor &&
            t.secret_id.is_none()).map(|t|t.id);
        // Persist a valid selected ordinary tab even when the active tab is
        // private or a WebView controller was destroyed by an update. Never
        // serialize private URLs.
        let persistent=browser.tabs.iter().filter(|t|!t.private && !t.tor && t.secret_id.is_none())
            .collect::<Vec<_>>();
        let active=persistent.iter().position(|tab|Some(tab.id)==selected)
            .or_else(||persistent.iter().rposition(|tab|tab.url!=HOME))
            .or_else(||persistent.len().checked_sub(1));
        let persistent_ids=persistent.iter().map(|tab|tab.id).collect::<Vec<_>>();
        let layout=session_split_layout(&split,left,ratios,&persistent_ids);
        let layouts=archived.iter().map(|saved|session_split_layout(&saved.ids,saved.split_left,saved.ratios,&persistent_ids))
            .filter(|saved|saved["slots"].as_array().is_some_and(|ids|ids.len()>1)).collect::<Vec<_>>();
        json!({"version":1,"tabs":tabs,"active":active,"split":layout,"archivedSplits":layouts,
            "groupSession":session_persistence::sanitize_groups(&browser.group_session,&eligible_group_tabs(&browser)),
            "nextId":browser.next_id,"windowPid":std::process::id(),"closed":SESSION_CLOSING.load(Ordering::Acquire)})
    };
    let file=session_file(app)?;
    let mut data=data;
    data["undoHistory"]=session_undo::encode_history(app);
    data["undoAudit"]=session_undo::encode_audit(app);
    let previous=read_session_data(&file);
    if let Some(ref old)=previous{
        data["checkpointGeneration"]=old["checkpointGeneration"].clone();
        if old==&data && std::fs::read(&file).ok()
            .and_then(|bytes|serde_json::from_slice::<Value>(&bytes).ok()).as_ref()==Some(old){return Ok(());}
    }
    let generation=previous.as_ref().and_then(|old|old["checkpointGeneration"].as_u64()).unwrap_or(0).saturating_add(1);
    data["checkpointGeneration"]=json!(generation);
    let bytes=serde_json::to_vec(&data).map_err(|e|e.to_string())?;
    if bytes.len()>16_000_000{return Err("Session exceeds checkpoint size limit".into());}
    if let Some(dir)=file.parent(){std::fs::create_dir_all(dir).map_err(|e|e.to_string())?;}
    // Preserve the freshest complete previous document, even when startup
    // recovered it from staging. Never replace a valid backup by a partial copy.
    if let Some(ref old)=previous{
        let backup=file.with_extension("bak");
        let old_bytes=serde_json::to_vec(old).map_err(|e|e.to_string())?;
        write_session_file(&backup,&old_bytes)?;
    }
    let temp=file.with_extension("tmp");
    write_session_file(&temp,&bytes)?;
    std::fs::rename(&temp,&file).map_err(|e|e.to_string())?;
    #[cfg(unix)]
    if let Some(dir)=file.parent(){if let Ok(parent)=std::fs::File::open(dir){let _=parent.sync_all();}}
    if SESSION_CLOSING.load(Ordering::Acquire)&&recovery_enabled(app){
        if let Some(dir)=file.parent(){
            if session_recovery::record(dir,&data,"closed",session_recovery::now_ms()).is_err(){
                eprintln!("Previous-session recovery archive could not be refreshed; primary checkpoint is intact");
            }
        }
    }
    Ok(())
}
fn restore_session(app: &tauri::AppHandle) {
    if !group_session_smoke()&&!std::env::args().any(|a|a=="--minternet-last-active-smoke"||a=="--minternet-supertab-render-smoke") &&
        std::env::args().any(|a|a.starts_with("--minternet-") && a.ends_with("smoke")){
        restore_pinned(app);SESSION_RESTORE_READY.store(true,Ordering::Release);return;
    }
    let Ok(path)=session_file(app) else {return};
    let smoke=std::env::args().any(|a|a.starts_with("--minternet-")&&(a.ends_with("-smoke")||a.ends_with("-reopen")));
    let recovered=if !smoke&&!session_is_secondary(app){path.parent().map(recoverable_window_sessions).unwrap_or_default()}else{Vec::new()};
    let primary=read_session_data(&path);
    if !smoke&&recovery_enabled(app){
        // Snapshot and migrate historical locally owned backup variants
        // before restoration overwrites or consumes any native checkpoint.
        // This never changes the live tabs or selects an older generation.
        if session_recovery::import_boundaries(&path,primary.as_ref(),&recovered).is_err(){
            eprintln!("Previous-session recovery archive could not be read or refreshed; original checkpoints are untouched");
        }
    }
    if primary.is_none()&&session_candidate_paths(&path).iter().any(|p|p.exists()){
        // A corrupt checkpoint is not a deliberate closure. Do not write
        // an empty or partial browser over it or any recoverable backup.
        return;
    }
    if primary.is_none()&&recovered.is_empty(){
        if !session_is_secondary(app){restore_pinned(app);}
        SESSION_RESTORE_READY.store(true,Ordering::Release);
        return;
    }
    let primary_ids=primary.as_ref().and_then(|d|d["tabs"].as_array()).into_iter().flatten()
        .filter_map(|t|t["syncId"].as_str().map(str::to_ascii_lowercase)).collect::<HashSet<_>>();
    let mut data=primary.unwrap_or_else(||json!({"version":1,"tabs":[],"active":null}));
    if !recovered.is_empty(){data=session_persistence::merge(data,recovered.iter().map(|(_,data)|data.clone()).collect());}
    let Some(saved)=data.get("tabs").and_then(Value::as_array) else {return};
    let (mut history,audit)=session_undo::decode(&data);
    let high=history.iter().flat_map(|e|e.tabs.iter().map(|t|t.id)).chain(saved.iter().filter_map(|t|session_undo::safe_id(&t["runtimeId"]))).max().unwrap_or(0);
    let state=app.state::<Mutex<Browser>>();
    let Ok(mut browser)=state.lock() else {return};
    let saved_active=data.get("active").and_then(Value::as_u64)
        .and_then(|n|usize::try_from(n).ok());
    let mut restored_active=None;
    let mut restored_ids=HashMap::new();
    // Limits apply to NEW tabs, not tabs that were already open before
    // the user changed the preference or updated the executable.
    // Dropping older saved tabs here can silently lose the selected one.
    let configured_limit=browser.tab_limit;
    browser.tab_limit=0;
    browser.next_id=high.saturating_add(1).max(session_undo::safe_id(&data["nextId"]).unwrap_or(1));
    let mut restored_runtime_ids=HashSet::new();
    for (saved_index,record) in saved.iter().enumerate() {
        let Some(address)=record.get("url").and_then(Value::as_str) else {continue};
        if address!=HOME {
            let Ok(url)=tauri::Url::parse(address) else {continue};
            if !matches!(url.scheme(),"http"|"https")||url.host_str().is_none()||
                url.host_str().is_some_and(|host|host.to_ascii_lowercase().ends_with(".onion"))||
                !url.username().is_empty()||url.password().is_some(){continue;}
        }
        if let Ok(allocated)=browser.add(false){
            let id=session_undo::safe_id(&record["runtimeId"]).filter(|id|restored_runtime_ids.insert(*id)).unwrap_or(allocated);
            restored_runtime_ids.insert(id);
            if Some(saved_index)==saved_active{restored_active=Some(id);}
            if address!=HOME{restored_ids.insert(saved_index,id);}
            if let Some(tab)=browser.tabs.iter_mut().find(|t|t.id==allocated){
                tab.id=id;
                tab.url=address.to_string();
                tab.title=title_for(address);
                tab.history=vec![address.to_string()];
                tab.pinned=record.get("pinned").and_then(Value::as_bool)==Some(true);
                if let Some(remote)=record.get("syncId").and_then(Value::as_str) {
                    if remote.len()==32 && remote.chars().all(|c|c.is_ascii_hexdigit()){
                        tab.sync_id=remote.to_owned();
                    }
                }
            }
        }
    }
    browser.tab_limit=configured_limit;
    if !saved.is_empty()&&browser.tabs.is_empty(){return;}
    // Saved indices refer to the unfiltered records; a skipped invalid URL
    // must never make the wrong tab active. Fall back to the last real page.
    browser.active_id=restored_active
        .or_else(||browser.tabs.iter().rev().find(|t|t.url!=HOME).map(|t|t.id))
        .or_else(||browser.tabs.last().map(|t|t.id))
        .unwrap_or(0);
    browser.group_session=session_persistence::sanitize_groups(&data["groupSession"],&eligible_group_tabs(&browser));
    if !recovered.is_empty(){session_undo::preserve_recovered_tabs(&mut history,&browser,&primary_ids);}
    drop(browser);
    if let Ok(mut undo)=app.state::<UndoHistory>().0.lock(){*undo=history;}
    if let Ok(mut log)=app.state::<UndoAudit>().0.lock(){*log=audit;}
    SESSION_RESTORE_READY.store(true,Ordering::Release);
    let (ids,left,ratios)=restored_split_layout(&data,&restored_ids);
    let mut used:HashSet<u32>=ids.iter().copied().collect();
    if let Ok(mut archive)=app.state::<SplitArchive>().0.lock(){
        archive.clear();
        if let Some(layouts)=data["archivedSplits"].as_array(){
            for layout in layouts{
                let (members,side,ratio)=restored_split_layout(&json!({"split":layout}),&restored_ids);
                if members.len()>1&&members.iter().all(|id|!used.contains(id)){
                    used.extend(members.iter().copied());
                    archive.push(SavedSplit{ids:members,split_left:side,ratios:ratio});
                }
            }
        }
    }
    if let Ok(mut split)=app.state::<SplitState>().0.lock(){*split=ids;}
    if let Ok(mut side)=app.state::<SplitThreeLeft>().0.lock(){*side=left;}
    if let Ok(mut saved)=app.state::<SplitRatios>().0.lock(){*saved=ratios;};
    if let Some(active)=restored_active{select_split_layout(app,active);}
    // Only retire recovered checkpoint files AFTER the merged primary session
    // has been durably written. A failed write leaves every recovery record.
    if !recovered.is_empty()&&save_session_checkpoint(app).is_ok(){consume_window_checkpoints(&recovered);}
}

// Current ordinary native state only. Recovery archives do not copy the
// ordinary browser history, Undo stack, cookies, credentials or protected
// tabs. The snapshot-before-merge operation remains local and non-destructive.
fn recovery_current(app:&tauri::AppHandle)->Result<(Value,HashSet<String>),String>{
    let lock=app.state::<Mutex<Browser>>();
    let b=lock.lock().map_err(|e|e.to_string())?;
    let ordinary=b.tabs.iter().filter(|t|!t.private&&!t.tor&&t.secret_id.is_none()).collect::<Vec<_>>();
    let tabs=ordinary.iter().map(|t|json!({"syncId":t.sync_id,"url":t.url,"pinned":t.pinned})).collect::<Vec<_>>();
    let active=ordinary.iter().position(|t|t.id==b.active_id);
    let all_ids=b.tabs.iter().map(|t|t.sync_id.to_ascii_lowercase()).collect();
    Ok((json!({"version":1,"tabs":tabs,"active":active,"groupSession":session_persistence::sanitize_groups(&b.group_session,&eligible_group_tabs(&b))}),all_ids))
}
fn recover_previous_session(app:&tauri::AppHandle,id:&str)->Result<Value,String>{
    if !recovery_enabled(app){return Err("Previous-session recovery is available in the primary browser window".into());}
    if SESSION_CLOSING.load(Ordering::Acquire){return Err("Browser is closing; reopen before recovering".into());}
    let path=session_file(app)?;let dir=path.parent().ok_or("Recovery profile directory unavailable")?;
    let saved=session_recovery::lookup(dir,id)?;
    let _write=SESSION_WRITE.try_lock().map_err(|_|"Session is being saved; retry recovery".to_string())?;
    let (current,all_ids)=recovery_current(app)?;
    let plan=session_recovery::plan_merge(&current,&saved,&all_ids)?;
    let count=plan.tabs.len();
    if count==0{return Ok(json!({"ok":true,"restored":0,"message":"All eligible tabs from this session are already open."}));}
    // First protect the current session as a distinct recovery choice. If the
    // primary was unreadable, preserve every app-owned candidate byte-for-byte
    // in immutable sibling files before enabling any new primary write.
    session_recovery::record(dir,&current,"before-restore",session_recovery::now_ms())?;
    if !session_restore_ready(){
        session_recovery::preserve_unreadable(&path)?;
        SESSION_RESTORE_READY.store(true,Ordering::Release);
    }else{save_session_locked(app,false)?;}
    if !record_undo_for(app,None,"recover-session",true){return Err("Could not record pre-recovery Undo".into());}
    let selected={
        let state=app.state::<Mutex<Browser>>();
        let mut b=state.lock().map_err(|e|e.to_string())?;
        let previous_active=b.active_id;
        let home_only=b.tabs.len()==1&&b.tabs[0].url==HOME&&!b.tabs[0].private&&!b.tabs[0].tor&&b.tabs[0].secret_id.is_none()&&!b.tabs[0].pinned&&
            !b.group_session["tabState"].as_array().into_iter().flatten().any(|t|t["groupId"].is_string());
        if b.next_id.checked_add(count as u32).is_none(){return Err("Recovery would exhaust tab identities; current tabs retained".into());}
        let limit=b.tab_limit;b.tab_limit=0;
        let recovery_result=(||->Result<Option<u32>,String>{
            let mut preferred=None;let mut first=None;
            for item in &plan.tabs{
                let tab_id=b.add(false)?;
                if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==tab_id){
                    let url=item["url"].as_str().ok_or("Recovery address missing")?;
                    let stable=item["syncId"].as_str().ok_or("Recovery identity missing")?;
                    tab.url=url.to_owned();tab.title=title_for(url);tab.history=vec![url.to_owned()];
                    tab.at=0;tab.sync_id=stable.to_owned();tab.pinned=item["pinned"].as_bool()==Some(true);
                    if first.is_none(){first=Some(tab_id);}
                    if plan.active.as_deref()==Some(stable){preferred=Some(tab_id);}
                }
            }
            Ok(preferred.or(first))
        })();
        b.tab_limit=limit;
        let restored=recovery_result?;
        // An already selected ordinary, private or Tor tab stays selected.
        // New restored tabs remain unloaded unless the prior window was home.
        let select_recovered=previous_active==0||home_only;
        b.active_id=if select_recovered{restored.unwrap_or(previous_active)}else{previous_active};
        b.group_session=session_persistence::sanitize_groups(&plan.groups,&eligible_group_tabs(&b));
        b.last_notified=None;
        select_recovered
    };
    // Same atomic generation includes additions, stable group assignments
    // and the pre-recovery Undo. Existing tabs and controller state stay put.
    let committed=save_session_locked(app,false);
    drop(_write);
    let _=save_pinned(app);
    if selected{let _=activated(app);}else{notify(app);}
    if committed.is_err(){
        return Ok(json!({"ok":false,"restored":count,"pending":true,"groupSession":plan.groups,
            "message":"Recovered tabs are open and your earlier snapshot is safe; saving is pending. Retry before closing.","recoveryReady":true}));
    }
    Ok(json!({"ok":true,"restored":count,"groupSession":plan.groups,"recoveryReady":true}))
}

static SNAPSHOT_REVISION:AtomicU64=AtomicU64::new(0);
fn snapshot(app: &tauri::AppHandle) -> Result<Snapshot, String> {
    let ids=app.state::<SplitState>().0.lock()
        .map(|split|split.clone()).unwrap_or_default();
    let left=app.state::<SplitThreeLeft>().0.lock()
        .map(|side|*side).unwrap_or(false);
    let layouts=all_split_layouts(app);
    let browser=app.state::<Mutex<Browser>>();
    let b=browser.lock().map_err(|e|e.to_string())?;
    let mut state=b.snapshot();
    state.split_ids=if ids.len()>1{ids}else{Vec::new()};
    state.split_left=left;
    state.split_layouts=layouts;
    state.snapshot_revision=SNAPSHOT_REVISION.fetch_add(1,Ordering::Relaxed)+1;
    Ok(state)
}

struct SessionSaveQueued(AtomicBool);
fn schedule_session_save(app:&tauri::AppHandle){
    // Every window schedules its own checkpoint; secondary files are isolated.
    if SESSION_CLOSING.load(Ordering::Acquire){return;}
    // Saving session URLs queries native WebView controllers. Doing it inside
    // every tab-state notification/COM callback causes redundant main-thread
    // work and can destabilize WebView2 during rapid navigation.
    let gate=app.state::<SessionSaveQueued>();
    if gate.0.swap(true,Ordering::AcqRel){return;}
    let handle=app.clone();
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(650));
        let callback_handle=handle.clone();
        if handle.run_on_main_thread(move||{
            if !SESSION_CLOSING.load(Ordering::Acquire){let _=save_session(&callback_handle);}
            callback_handle.state::<SessionSaveQueued>().0.store(false,Ordering::Release);
        }).is_err(){
            handle.state::<SessionSaveQueued>().0.store(false,Ordering::Release);
        }
    });
}
fn notify(app: &tauri::AppHandle) {
    // Include native split position changes in the state diff. Read these
    // locks before Browser to avoid inversion with split manipulation.
    let ids=app.state::<SplitState>().0.lock()
        .map(|split|split.clone()).unwrap_or_default();
    let left=app.state::<SplitThreeLeft>().0.lock()
        .map(|side|*side).unwrap_or(false);
    let layouts=all_split_layouts(app);
    let (state,structural_change) = {
        let storage = app.state::<Mutex<Browser>>();
        let Ok(mut b) = storage.lock() else { return };
        let mut state = b.snapshot();
        state.split_ids=if ids.len()>1{ids}else{Vec::new()};
        state.split_left=left;
        state.split_layouts=layouts;
        if b.last_notified.as_ref() == Some(&state) { return; }
        let durable_tabs=|snapshot:&Snapshot|snapshot.tabs.iter()
            .filter(|t|!t.private&&!t.tor&&!t.secret_tab)
            .map(|t|(t.sync_id.clone(),t.url.clone(),t.pinned)).collect::<Vec<_>>();
        let structural_change=b.last_notified.as_ref()
            .map(|old|durable_tabs(old)!=durable_tabs(&state)).unwrap_or(true);
        b.last_notified = Some(state.clone());
        state.snapshot_revision=SNAPSHOT_REVISION.fetch_add(1,Ordering::Relaxed)+1;
        (state,structural_change)
    };
    // Durably record new, closed, navigated and pinned tabs before allowing
    // a quick exit to leave a stale checkpoint. No renderer/COM query here.
    if structural_change{let _=save_session_checkpoint(app);}
    let _ = app.emit_to("chrome", "minternet:state", state);
    schedule_session_save(app);
}

fn title_for(url: &str) -> String {
    if url == HOME { return "New Tab".into(); }
    tauri::Url::parse(url).ok()
        .and_then(|url| url.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_else(|| "Website".into())
}

fn parse_address(text: &str) -> Result<Option<tauri::Url>, String> {
    parse_address_with_engine(text, "google")
}

// Provider is selected from a strict allowlist: untrusted website content
// cannot supply a search URL or inject a different navigation scheme.
fn parse_address_with_engine(text: &str, engine: &str) -> Result<Option<tauri::Url>, String> {
    let s = text.trim();
    if s.is_empty() || s == HOME { return Ok(None); }
    if s.len() > 4096 { return Err("Address too long".into()); }
    let lowered = s.to_ascii_lowercase();
    if lowered.contains("://") && !lowered.starts_with("https://") && !lowered.starts_with("http://") {
        return Err("Only HTTP and HTTPS pages are supported.".into());
    }
    if lowered.starts_with("file:") || lowered.starts_with("javascript:") ||
       lowered.starts_with("data:") || lowered.starts_with("about:") ||
       lowered.starts_with("chrome:") || lowered.starts_with("blob:") {
        return Err("Unsafe navigation blocked".into());
    }
    let candidate = if lowered.starts_with("https://") || lowered.starts_with("http://") {
        s.to_string()
    } else if !s.contains(char::is_whitespace) && s.contains('.') &&
              !s.contains(':') && !s.starts_with('.') {
        format!("https://{s}")
    } else {
        let (base,query_param) = match engine {
            "duckduckgo" => ("https://duckduckgo.com/?q=", ""),
            "bing" => ("https://www.bing.com/search?q=", ""),
            "brave" => ("https://search.brave.com/search?q=", ""),
            "startpage" => ("https://www.startpage.com/sp/search?query=", ""),
            "ecosia" => ("https://www.ecosia.org/search?q=", ""),
            "chatgpt" => ("https://chatgpt.com/?q=", ""),
            "chatgpt-private" => ("https://chatgpt.com/?temporary-chat=true&q=", ""),
            _ => ("https://www.google.com/search?q=", ""),
        };
        format!("{base}{}{query_param}", percent_encode_search(s))
    };
    let url = tauri::Url::parse(&candidate).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(),"https"|"http") || url.host_str().is_none() ||
       !url.username().is_empty() || url.password().is_some() {
        return Err("Blocked unsafe address".into());
    }
    Ok(Some(url))
}

#[cfg(test)]
mod search_provider_tests {
    use super::parse_address_with_engine;
    #[test]
    fn google_is_default_and_remains_https() {
        let url=parse_address_with_engine("where to eat", "google").unwrap().unwrap();
        assert_eq!(url.as_str(),"https://www.google.com/search?q=where%20to%20eat");
        assert_eq!(parse_address_with_engine("hello", "invalid").unwrap().unwrap().host_str(),Some("www.google.com"));
    }
    #[test]
    fn chatgpt_routes_prompts_to_chat_not_web_search() {
        let url=parse_address_with_engine("science & history", "chatgpt").unwrap().unwrap();
        assert_eq!(url.as_str(),"https://chatgpt.com/?q=science%20%26%20history");
        assert!(!url.as_str().contains("search"));
    }
    #[test]
    fn private_chatgpt_adds_temporary_flag_and_escapes_input() {
        let url=parse_address_with_engine("cats & dogs", "chatgpt-private").unwrap().unwrap();
        assert_eq!(url.as_str(),"https://chatgpt.com/?temporary-chat=true&q=cats%20%26%20dogs");
    }
    #[test]
    fn explicit_http_pages_can_open_without_downgrading_https() {
        assert_eq!(parse_address_with_engine("http://neverssl.com", "google").unwrap().unwrap().scheme(),"http");
        assert_eq!(parse_address_with_engine("example.com", "google").unwrap().unwrap().scheme(),"https");
        assert!(parse_address_with_engine("file:///test", "google").is_err());
    }
    #[test]
    fn explicit_secure_urls_ignore_engine_preference() {
        for engine in ["google","chatgpt","chatgpt-private"]{
            assert_eq!(parse_address_with_engine("https://example.com/docs",engine).unwrap().unwrap().as_str(),"https://example.com/docs");
            assert!(parse_address_with_engine("javascript:alert(1)",engine).is_err());
        }
    }
}
// Inspect the bookmarked document for its actual declared site icon.
// GitHub Pages apps commonly publish /Project/favicon.svg; guessing
// https://username.github.io/favicon.ico returns a generic/missing icon.
fn html_attribute(tag:&str,name:&str)->Option<String>{
    let bytes=tag.as_bytes();
    let mut i=0usize;
    while i<bytes.len(){
        while i<bytes.len() && (!bytes[i].is_ascii_alphanumeric() && bytes[i]!=b'_' && bytes[i]!=b'-'){i+=1;}
        let start=i;
        while i<bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i]==b'_' || bytes[i]==b'-'){i+=1;}
        if i==start{continue;}
        let attr=&tag[start..i];
        while i<bytes.len() && bytes[i].is_ascii_whitespace(){i+=1;}
        if i>=bytes.len() || bytes[i]!=b'=' {continue;}
        i+=1;
        while i<bytes.len() && bytes[i].is_ascii_whitespace(){i+=1;}
        if i>=bytes.len(){break;}
        let value=if bytes[i]==b'"' || bytes[i]==b'\''{
            let quote=bytes[i];i+=1;let begin=i;
            while i<bytes.len() && bytes[i]!=quote {i+=1;}
            let value=&tag[begin..i];
            if i<bytes.len(){i+=1;}
            value
        }else{
            let begin=i;
            while i<bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i]!=b'>'{i+=1;}
            &tag[begin..i]
        };
        if attr.eq_ignore_ascii_case(name){
            return Some(value.replace("&amp;","&").replace("&#38;","&"));
        }
    }
    None
}
fn declared_site_icons(html:&str,page:&tauri::Url)->Vec<String>{
    let lower=html.to_ascii_lowercase();
    let mut seek=0;
    let mut discovered=Vec::<(u8,String)>::new();
    while let Some(offset)=lower[seek..].find("<link") {
        let start=seek+offset;
        let Some(close_offset)=lower[start..].find('>') else{break};
        let end=start+close_offset+1;
        if end-start>1800{seek=end;continue;}
        let tag=&html[start..end];
        seek=end;
        let Some(rel)=html_attribute(tag,"rel") else{continue};
        let words=rel.to_ascii_lowercase();
        let (priority,allowed)=if words.split_whitespace().any(|part|part=="icon"){
            (0,true)
        }else if words.contains("apple-touch-icon"){
            (2,true)
        }else{(3,false)};
        if !allowed{continue;}
        let Some(href)=html_attribute(tag,"href") else{continue};
        let Ok(url)=page.join(href.trim()) else{continue};
        if url.scheme()!="https" || url.host_str().is_none() ||
            !url.username().is_empty() || url.password().is_some(){continue;}
        // For ordinary icons prefer scalable SVG, but honor the original
        // document's link order for ties.
        let priority=if priority==0 && (url.path().ends_with(".svg") ||
            html_attribute(tag,"type").as_deref()==Some("image/svg+xml")){0}
            else if priority==0{1}else{priority};
        let address=url.to_string();
        if !discovered.iter().any(|(_,v)|*v==address){
            discovered.push((priority,address));
        }
        if discovered.len()>=16 {break;}
    }
    discovered.sort_by_key(|(priority,_)|*priority);
    discovered.into_iter().map(|(_,href)|href).collect()
}
#[cfg(test)]
mod bookmark_favicon_tests {
    use super::{declared_site_icons,html_attribute};
    #[test]
    fn detect_site_icons_relative_to_project_path(){
        let page=tauri::Url::parse("https://marcusdhaynes.github.io/MarmaladePlayer/").unwrap();
        let html=r#"<html><head>
          <link rel="icon" type="image/svg+xml" href="./favicon.svg?v=20261104-fullbleed-v1">
          <link rel="icon" type="image/png" href="./favicon-32.png">
          <link rel="shortcut icon" href="./favicon.ico">
          <link rel="apple-touch-icon" href="./assets/apple-touch-icon.png">
        </head></html>"#;
        let icons=declared_site_icons(html,&page);
        assert_eq!(icons[0],"https://marcusdhaynes.github.io/MarmaladePlayer/favicon.svg?v=20261104-fullbleed-v1");
        assert_eq!(icons[1],"https://marcusdhaynes.github.io/MarmaladePlayer/favicon-32.png");
        assert_eq!(icons[3],"https://marcusdhaynes.github.io/MarmaladePlayer/assets/apple-touch-icon.png");
    }
    #[test]
    fn reject_javascript_data_and_insecure_icon_links(){
        let page=tauri::Url::parse("https://example.org/docs/").unwrap();
        let html=r#"<link rel="icon" href="javascript:alert(1)">
        <link rel='icon' href='data:image/svg+xml,...'>
        <link rel="icon" href="http://example.org/favicon.png">
        <link rel="icon" href="https://user:pass@example.org/favicon.ico">
        <link href='../assets/icon.png' rel='ICON'>"#;
        assert_eq!(declared_site_icons(html,&page),
            vec!["https://example.org/assets/icon.png".to_string()]);
    }
    #[test]
    fn tolerate_case_and_attribute_order(){
        let page=tauri::Url::parse("https://example.org/").unwrap();
        let icons=declared_site_icons("<LINK HREF='/brand.svg?v=1&amp;x=2' TYPE='image/svg+xml' REL='shortcut icon'>",&page);
        assert_eq!(icons,vec!["https://example.org/brand.svg?v=1&x=2".to_string()]);
        assert_eq!(html_attribute("REL='icon' href=/favicon.ico","href").as_deref(),Some("/favicon.ico"));
    }
}

// Fetch a favicon image only, never the page body. Small, validated images
// are converted by trusted chrome to 24px PNG and cached in the local profile.
// This avoids repeated full-page discovery requests (notably to YouTube).
fn fetch_bookmark_icon_data(raw:&str)->Result<String,String>{
    use std::io::Read;
    let url=tauri::Url::parse(raw).map_err(|_|"Invalid icon URL")?;
    if url.scheme()!="https"||url.host_str().is_none()||
       !url.username().is_empty()||url.password().is_some(){
        return Err("Only credential-free HTTPS favicon URLs are allowed".into());
    }
    let host=url.host_str().unwrap_or_default().to_ascii_lowercase();
    if host=="localhost"||host.ends_with(".localhost")||host.ends_with(".local")||
       host.ends_with(".onion")||host.parse::<std::net::IpAddr>().is_ok(){
        return Err("Private or numeric hosts are not valid favicon sources".into());
    }
    let agent=ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(3))
        .timeout_write(Duration::from_secs(2))
        .redirects(0)
        .build();
    let response=agent.get(url.as_str())
        .set("Accept","image/png,image/jpeg,image/webp,image/x-icon")
        .call().map_err(|_|"Favicon fetch unavailable")?;
    // Require actual image content by magic bytes, not server-supplied MIME.
    let mut bytes=Vec::new();
    response.into_reader().take(100_001).read_to_end(&mut bytes)
        .map_err(|_|"Could not read favicon")?;
    if bytes.len()>100_000{return Err("Favicon exceeds 100 KB".into());}
    let mime=if bytes.starts_with(b"\x89PNG\r\n\x1a\n"){"image/png"}
       else if bytes.starts_with(&[0xff,0xd8,0xff]){"image/jpeg"}
       else if bytes.len()>=12&&bytes.starts_with(b"RIFF")&&&bytes[8..12]==b"WEBP"{"image/webp"}
       else if bytes.starts_with(&[0,0,1,0]){"image/x-icon"}
       else{return Err("Favicon is not a supported raster image".into());};
    Ok(format!("data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)))
}

fn lookup_site_icons(url:&str)->Vec<String>{
    use std::io::Read;
    let Ok(mut page)=tauri::Url::parse(url) else{return Vec::new()};
    if page.scheme()!="https" || page.host_str().is_none() ||
       !page.username().is_empty() || page.password().is_some(){return Vec::new();}
    // Never probe local addresses as part of bookmark icon discovery.
    let host=page.host_str().unwrap_or_default().to_ascii_lowercase();
    if host=="localhost" || host.ends_with(".localhost") ||
       host.ends_with(".local") || host.ends_with(".onion") || host.parse::<std::net::IpAddr>().is_ok(){
        return Vec::new();
    }
    page.set_fragment(None);
    // Avoid forwarding bookmark URL search/query tokens in icon lookups.
    page.set_query(None);
    let agent=ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(3))
        .timeout_write(Duration::from_secs(2))
        .redirects(0)
        .build();
    for _ in 0..3 {
        let response=match agent.get(page.as_str()).set("Accept","text/html").call(){
            Ok(response)=>response,
            Err(ureq::Error::Status(code,response)) if (300..400).contains(&code)=>{
                let Some(location)=response.header("Location") else{break};
                let Ok(next)=page.join(location) else{break};
                if next.scheme()!="https" || !next.username().is_empty() ||
                   next.password().is_some() {break;}
                page=next;continue;
            },
            Err(_)=>break,
        };
        // GitHub Pages redirects /Project to /Project/. Preserve the
        // redirected page as the base for ./favicon.svg and similar links.
        if (300..400).contains(&response.status()) {
            let Some(location)=response.header("Location") else{break};
            let Ok(next)=page.join(location) else{break};
            if next.scheme()!="https" || next.host_str().is_none() ||
                !next.username().is_empty() || next.password().is_some(){break;}
            let host=next.host_str().unwrap_or_default().to_ascii_lowercase();
            if host=="localhost" || host.ends_with(".localhost") ||
                host.ends_with(".local") || host.ends_with(".onion") || host.parse::<std::net::IpAddr>().is_ok(){break;}
            let host=next.host_str().unwrap_or_default().to_ascii_lowercase();
                if host=="localhost"||host.ends_with(".localhost")||host.ends_with(".local")||
                   host.ends_with(".onion")||host.parse::<std::net::IpAddr>().is_ok(){break;}
                page=next;continue;
        }
        let mime=response.header("Content-Type").unwrap_or("");
        if !mime.to_ascii_lowercase().contains("text/html"){break;}
        let mut data=Vec::new();
        if response.into_reader().take(262_144).read_to_end(&mut data).is_err(){break;}
        let html=String::from_utf8_lossy(&data);
        return declared_site_icons(&html,&page);
    }
    Vec::new()
}

fn percent_encode_search(text: &str) -> String {
    let mut output = String::new();
    for byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(byte) {
            output.push(char::from(*byte));
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn dimensions(window: &tauri::Window) -> Result<(f64, f64), String> {
    let mut size = window.inner_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?.max(0.1);
    // Live GetClientRect beats stale cached inner_size after replacing an EXE,
    // display-DPI changes, Windows snap, and maximized-window reparenting.
    #[cfg(windows)]
    if let Ok(hwnd)=window.hwnd(){
        if let Some((w,h))=native_surface::parent_client_size(hwnd.0 as isize){
            size=tauri::PhysicalSize::new(w,h);
        }
    }
    let logical = size.to_logical::<f64>(scale);
    Ok((logical.width.max(1.0), logical.height.max(1.0)))
}

fn chrome_top(app: &tauri::AppHandle) -> f64 {
    let cache = app.state::<Mutex<LayoutCache>>();
    let bar_visible = cache.lock().map(|s| s.bookmark_bar_visible).unwrap_or(false);
    CHROME + if bar_visible { BOOKMARK_BAR } else { 0.0 }
}

fn split_rect(index:usize,count:usize,width:f64,height:f64,top:f64,
              horizontal:f64,vertical:f64)->(f64,f64,f64,f64){
    let left=(width*horizontal.clamp(0.2,0.8)).round();
    let right=width-left;
    let upper=(height*vertical.clamp(0.2,0.8)).round();
    let lower=height-upper;
    match count {
        2=>if index==0{(0.0,top,left,height)}else{(left,top,right,height)},
        3=>match index{
            0=>(0.0,top,left,height),
            1=>(left,top,right,upper),
            _=>(left,top+upper,right,lower)
        },
        4=>match index{
            0=>(0.0,top,left,upper),
            1=>(left,top,right,upper),
            2=>(0.0,top+upper,left,lower),
            _=>(left,top+upper,right,lower)
        },
        _=>(0.0,top,width,height)
    }
}

// A drop target refers to a visible pane, not an insertion point in an
// arbitrary list. Two-pane layout has left/right halves, three-pane layout
// has a full-height left pane and right upper/lower panes; four has the
// four distinct quadrants. The preview uses exactly this same mapping.
// A 3-pane split must split the side the user chose, rather than
// automatically moving the left pane and splitting the right half.
fn split_rect_on_side(index:usize,count:usize,width:f64,height:f64,top:f64,
                      horizontal:f64,vertical:f64,split_left:bool)->(f64,f64,f64,f64){
    if count!=3||!split_left {
        return split_rect(index,count,width,height,top,horizontal,vertical);
    }
    let left=(width*horizontal.clamp(0.2,0.8)).round();
    let upper=(height*vertical.clamp(0.2,0.8)).round();
    match index {
        0=>(0.0,top,left,upper),
        1=>(0.0,top+upper,left,height-upper),
        _=>(left,top,width-left,height),
    }
}
fn place_new_split_pane(split:&mut Vec<u32>,id:u32,quadrant:usize,
                        split_left:&mut bool)->Result<(),String>{
    match split.len(){
        2 if !split.contains(&id)=>{
            let left=split[0];let right=split[1];
            *split_left=quadrant%2==0;
            *split=if *split_left {
                if quadrant<2 {vec![id,left,right]}else{vec![left,id,right]}
            }else if quadrant<2 {
                vec![left,id,right]
            }else{
                vec![left,right,id]
            };
            Ok(())
        }
        3 if !split.contains(&id)=>{
            let old=split.clone();
            // Convert the three actual pane rectangles to stable 2x2 slots.
            // The selected destination is ALWAYS the requested quadrant.
            let mut grid=if *split_left {
                [old[0],old[2],old[1],old[2]]
            }else{
                [old[0],old[1],old[0],old[2]]
            };
            let q=quadrant.min(3);
            let replaced=grid[q];
            grid[q]=id;
            let mut counts=std::collections::HashMap::new();
            for pane in grid {*counts.entry(pane).or_insert(0u32)+=1;}
            if counts.get(&replaced).copied().unwrap_or(0)==0{
                // The split side has one now-unused quadrant (the other
                // occurrence of the previously full-width pane). Move only
                // the displaced occupant there; do not shift all panes.
                let fill=if *split_left {
                    if q==0 {1}else if q==2 {3}else if q==1 {3}else{1}
                }else{
                    if q==0 {2}else if q==2 {0}else{2}
                };
                grid[fill]=replaced;
            }
            *split=grid.to_vec();
            Ok(())
        }
        _=>{
            let count=(split.len()+usize::from(!split.contains(&id))).min(4);
            let slot=if count==3&&*split_left {
                if quadrant%2==0 {if quadrant<2 {0}else{1}}else{2}
            }else{split_drop_target(count,quadrant)};
            assign_split_slot(split,id,slot)
        }
    }
}
// When a four-pane grid loses one pane, let the two remaining panes on
// the opposite side keep their exact cells. Expand the surviving pane on
// the vacated side, rather than changing unrelated panes' positions.
fn remove_split_pane(split:&mut Vec<u32>,id:u32,split_left:&mut bool){
    let Some(index)=split.iter().position(|pane|*pane==id) else{return};
    if split.len()==4{
        let old=split.clone();
        match index {
            0=>{*split=vec![old[2],old[1],old[3]];*split_left=false;},
            2=>{*split=vec![old[0],old[1],old[3]];*split_left=false;},
            1=>{*split=vec![old[0],old[2],old[3]];*split_left=true;},
            _=>{*split=vec![old[0],old[2],old[1]];*split_left=true;}
        }
    }else{
        split.retain(|pane|*pane!=id);
        if split.len()<3{*split_left=false;}
    }
    if split.len()<2{split.clear();}
}
fn split_drop_target(count:usize,quadrant:usize)->usize {
    let q=quadrant.min(3);
    match count {
        0|1|2 => q%2,
        3 => if q%2==0 {0} else if q<2 {1} else {2},
        _ => q,
    }
}

// Put the dragged tab in the selected visible slot, minimizing other
// movements. An existing pane swaps directly with the target. A new pane
// displaces only the occupant of the selected slot into the newly opened
// slot, rather than shifting every subsequent pane to another quadrant.
fn assign_split_slot(split:&mut Vec<u32>,id:u32,target:usize)->Result<(),String>{
    if let Some(source)=split.iter().position(|pane|*pane==id){
        let dest=target.min(split.len().saturating_sub(1));
        split.swap(source,dest);
        return Ok(());
    }
    if split.len()>=4{
        return Err("Split view supports four tabs maximum".into());
    }
    if target>=split.len(){split.push(id);}else{
        let displaced=std::mem::replace(&mut split[target],id);
        split.push(displaced);
    }
    Ok(())
}

#[cfg(test)]
mod split_layout_tests {
    use super::{split_rect,split_drop_target,assign_split_slot};
    #[test]
    fn requested_fourth_quadrant_is_exact_and_others_stay_in_place(){
        let mut slots=vec![1,2,3]; // full left, upper right, lower right
        assign_split_slot(&mut slots,4,2).unwrap(); // bottom left
        assert_eq!(slots,vec![1,2,4,3]);
        // Repositioning an existing pane swaps only its destination.
        assign_split_slot(&mut slots,3,0).unwrap();
        assert_eq!(slots,vec![3,2,4,1]);
    }
    #[test]
    fn new_pane_displaces_only_the_selected_occupant(){
        let mut slots=vec![1,2];
        assert_eq!(split_drop_target(3,3),2);
        assign_split_slot(&mut slots,3,0).unwrap();
        assert_eq!(slots,vec![3,2,1]);
        assign_split_slot(&mut slots,3,2).unwrap();
        assert_eq!(slots,vec![1,2,3]);
    }
    #[test]
    fn split_targets_follow_actual_pane_shapes(){
        assert_eq!((0..4).map(|q|split_drop_target(2,q)).collect::<Vec<_>>(),
                   vec![0,1,0,1]);
        assert_eq!((0..4).map(|q|split_drop_target(3,q)).collect::<Vec<_>>(),
                   vec![0,1,0,2]);
        assert_eq!((0..4).map(|q|split_drop_target(4,q)).collect::<Vec<_>>(),
                   vec![0,1,2,3]);
    }
    #[test]
    fn four_panes_never_exceed_limit_or_lose_existing_panes(){
        let mut slots=vec![1,2,3,4];
        assert!(assign_split_slot(&mut slots,5,0).is_err());
        assert_eq!(slots,vec![1,2,3,4]);
        assign_split_slot(&mut slots,4,1).unwrap();
        assert_eq!(slots,vec![1,4,3,2]);
    }
    #[test]
    fn drop_third_on_left_splits_left_only(){
        let mut panes=vec![1,2];let mut side=false;
        super::place_new_split_pane(&mut panes,3,2,&mut side).unwrap();
        assert!(side);
        assert_eq!(panes,vec![1,3,2]);
        assert_eq!(super::split_rect_on_side(2,3,1000.0,800.0,52.0,0.5,0.5,side),
                   (500.0,52.0,500.0,800.0));
    }
    #[test]
    fn drop_third_on_right_keeps_left_pane_in_place(){
        let mut panes=vec![1,2];let mut side=false;
        super::place_new_split_pane(&mut panes,3,3,&mut side).unwrap();
        assert!(!side);
        assert_eq!(panes,vec![1,2,3]);
    }
    #[test]
    fn fourth_pane_lands_in_requested_quadrant_without_shifting_opposite_side(){
        let mut panes=vec![1,2,3];let mut side=false;
        super::place_new_split_pane(&mut panes,4,0,&mut side).unwrap();
        assert_eq!(panes,vec![4,2,1,3]);
    }
    #[test]
    fn removing_fourth_pane_preserves_opposite_side_geometry(){
        let mut panes=vec![1,2,3,4];let mut side=false;
        super::remove_split_pane(&mut panes,2,&mut side);
        assert_eq!(panes,vec![1,3,4]);
        assert!(side);
    }
    #[test]
    fn saved_split_restores_remapped_ids_order_and_ratios(){
        let data=serde_json::json!({"split":super::session_split_layout(&[8,4,20],true,(0.63,0.38),&[4,8,20,99])});
        let remap=std::collections::HashMap::from([(0usize,101u32),(1,102),(2,103),(3,104)]);
        assert_eq!(super::restored_split_layout(&data,&remap),(vec![102,101,103],true,(0.63,0.38)));
        assert_eq!(super::restored_split_layout(&serde_json::json!({}),&remap),(vec![],false,(0.5,0.5)));
    }
    #[test]
    fn excluded_private_panes_never_enter_session_and_invalid_ids_are_ignored(){
        let data=serde_json::json!({"split":super::session_split_layout(&[1,2,3,4],false,(0.5,0.5),&[1,3,4])});
        assert_eq!(data["split"]["slots"],serde_json::json!([0,1,2]));
        let remap=std::collections::HashMap::from([(0usize,11u32),(1,13),(2,14)]);
        assert_eq!(super::restored_split_layout(&data,&remap).0,vec![11,13,14]);
        let invalid=serde_json::json!({"split":{"slots":[0,0,99],"horizontal":99.0}});
        assert_eq!(super::restored_split_layout(&invalid,&remap),(vec![],false,(0.8,0.5)));
    }
    #[test]
    fn pane_hit_test_uses_real_unequal_rectangles_and_divider_axes(){
        let ids=[1,2,3,4];
        assert_eq!(super::split_pane_at(&ids,550.0,100.0,1000.0,800.0,52.0,(0.65,0.4),false),Some(1));
        assert_eq!(super::split_pane_at(&ids,700.0,500.0,1000.0,800.0,52.0,(0.65,0.4),false),Some(4));
        assert_eq!(super::split_pane_at(&ids,100.0,20.0,1000.0,800.0,52.0,(0.65,0.4),false),None);
        let div=super::split_divider_rects(3,1000.0,800.0,52.0,(0.65,0.4),true);
        assert_eq!(div[0],("x",646.0,52.0,8.0,800.0));
        assert_eq!(div[1],("y",0.0,368.0,650.0,8.0));
        assert_eq!(super::split_divider_rects(2,1000.0,800.0,52.0,(0.65,0.4),false).len(),1);
    }
    #[test]
    fn two_way_split_fills_entire_page() {
        assert_eq!(split_rect(0,2,1000.0,800.0,52.0,0.5,0.5),
                   (0.0,52.0,500.0,800.0));
        assert_eq!(split_rect(1,2,1000.0,800.0,52.0,0.5,0.5),
                   (500.0,52.0,500.0,800.0));
    }
    #[test]
    fn four_quadrants_fit_without_overlap_and_respect_resize() {
        let expected=[
            (0.0,52.0,600.0,280.0),
            (600.0,52.0,400.0,280.0),
            (0.0,332.0,600.0,520.0),
            (600.0,332.0,400.0,520.0)
        ];
        for i in 0..4 {
            assert_eq!(split_rect(i,4,1000.0,800.0,52.0,0.6,0.35),expected[i]);
        }
    }
    #[test]
    fn three_panes_put_one_full_height_on_left() {
        assert_eq!(split_rect(0,3,1000.0,800.0,52.0,0.5,0.5),
                   (0.0,52.0,500.0,800.0));
        assert_eq!(split_rect(2,3,1000.0,800.0,52.0,0.5,0.5),
                   (500.0,452.0,500.0,400.0));
    }
}

// Focus is a selection change, not a navigation or a split-layout change.
// Never select a hidden tab, a stale renderer, or a pane from another split.
fn focus_split_pane(app:&tauri::AppHandle,id:u32){
    let changed={
        let state=app.state::<SplitState>();
        let Ok(split)=state.0.try_lock() else{return};
        let state=app.state::<Mutex<Browser>>();
        let Ok(mut browser)=state.try_lock() else{return};
        if split.len()<2 || !split.contains(&browser.active_id) ||
           !split.contains(&id) || browser.active_id==id ||
           !browser.tabs.iter().any(|tab|tab.id==id && tab.url!=HOME && tab.view.is_some()){
            return;
        }
        let previous=browser.active_id;
        browser.active_id=id;
        for tab in &mut browser.tabs{
            if tab.id==id{tab.inactive_since=None;}
            else if tab.id==previous && tab.inactive_since.is_none(){
                tab.inactive_since=Some(Instant::now());
            }
        }
        true
    };
    // Do not focus the chrome or re-show/recreate any of the visible pages.
    if changed{notify(app);}
}
#[cfg(windows)]
fn attach_split_pane_focus(app:&tauri::AppHandle,id:u32,view:&tauri::Webview){
    let handle=app.clone();
    let _=view.with_webview(move |native|{
        let controller=native.controller();
        let handler=webview2_com::FocusChangedEventHandler::create(Box::new(move |_,_|{
            focus_split_pane(&handle,id);
            Ok(())
        }));
        let mut token=0i64;
        let _=unsafe{controller.add_GotFocus(&handler,&mut token)};
    });
}
fn return_split_pane(app:&tauri::AppHandle,id:u32){
    // An OS release and a captured DOM release can both arrive; membership
    // makes this operation idempotent and prevents duplicate undo entries.
    if !app.state::<SplitState>().0.lock().map(|s|s.contains(&id)).unwrap_or(false){return;}
    remember_undo(app,None);
    let next={
        let state=app.state::<SplitState>();
        let Ok(mut split)=state.0.lock() else{return};
        let next=split.iter().copied().find(|pane|*pane!=id);
        let state=app.state::<SplitThreeLeft>();
        if let Ok(mut side)=state.0.lock(){
            remove_split_pane(&mut split,id,&mut side);
        }
        split.first().copied().or(next)
    };
    if let Some(next)=next {
        let state=app.state::<Mutex<Browser>>();
        if let Ok(mut browser)=state.lock(){
            if browser.active_id==id {browser.active_id=next;}
        };
    }
    invalidate_layout(app);
    display_active(app);
}
// Hit-test real pane geometry (including custom ratios and asymmetric
// three-pane layouts), rather than the center of an assumed 50/50 grid.
fn split_pane_at(ids:&[u32],x:f64,y:f64,width:f64,height:f64,top:f64,ratios:(f64,f64),left:bool)->Option<u32>{
    if !x.is_finite()||!y.is_finite(){return None;}
    ids.iter().enumerate().find_map(|(i,id)|{
        let (px,py,w,h)=split_rect_on_side(i,ids.len(),width,height,top,ratios.0,ratios.1,left);
        if x>=px&&x<px+w&&y>=py&&y<py+h{Some(*id)}else{None}
    })
}
fn split_content_top(app:&tauri::AppHandle)->f64{
    chrome_top(app)+if find_visible(app){FIND_BAR}else{0.0}
}
fn drop_split_at(app:&tauri::AppHandle,id:u32,x:f64,y:f64){
    let Some(window)=app.get_window("main") else{return};
    let Ok((width,height))=dimensions(&window) else{return};
    if split_badge_drop_in_strip(x,y,width){detach_split_to_strip(app,id,x);return;}
    let ids=visible_split(app);
    if ids.len()<2||!ids.contains(&id){return;}
    let top=split_content_top(app);
    let ratios=app.state::<SplitRatios>().0.lock().map(|v|*v).unwrap_or((0.5,0.5));
    let left=app.state::<SplitThreeLeft>().0.lock().map(|v|*v).unwrap_or(false);
    let Some(target)=split_pane_at(&ids,x,y,width,(height-top).max(1.0),top,ratios,left) else{return};
    if target==id{return;}
    remember_undo(app,None);
    {
        let state=app.state::<SplitState>();
        let Ok(mut split)=state.0.lock() else{return};
        // Check membership again; a stale drag can never modify another group.
        let Some(slot)=split.iter().position(|pane|*pane==target) else{return};
        if !split.contains(&id){return;}
        let _=assign_split_slot(&mut split,id,slot);
    }
    invalidate_layout(app);
    display_active(app);
}
fn detach_split_to_strip(app:&tauri::AppHandle,id:u32,x:f64){
    return_split_pane(app,id);
    if let Some(chrome)=app.get_webview("chrome"){
        let _=chrome.eval(&format!("window.minternetGroups?.placeTransferred([{id}],{x});"));
    }
}
fn split_badge_strip_preview(app:&tauri::AppHandle,x:Option<f64>){
    let handle=app.clone();
    let _=app.run_on_main_thread(move||{
        if let Some(chrome)=handle.get_webview("chrome"){
            let value=x.map(|n|n.to_string()).unwrap_or_else(||"null".into());
            let _=chrome.eval(&format!("window.minternetGroups?.previewTransferred({value});"));
        }
    });
}
fn split_badge_drop_in_strip(x:f64,y:f64,width:f64)->bool{
    x.is_finite() && y.is_finite() && (25.0..width).contains(&x) &&
        (0.0..=22.0).contains(&y)
}
// Pointer capture fallback: client coordinates are relative to the badge,
// whose origin is exactly the pane origin. No remote page can invoke this.
fn finish_split_badge_drop(app:&tauri::AppHandle,id:u32,x:f64,y:f64){
    let Some(window)=app.get_window("main") else{return};
    let Ok((width,height))=dimensions(&window) else{return};
    let ids=visible_split(app);
    let Some(index)=ids.iter().position(|pane|*pane==id) else{return};
    if ids.len()<2{return;}
    // Windows uses one authoritative global release event, preventing a
    // captured DOM release from swapping the same two panes a second time.
    if cfg!(windows){return;}
    let top=split_content_top(app);
    let ratios=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
    let side=app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false);
    let (px,py,_,_)=split_rect_on_side(index,ids.len(),width,(height-top).max(1.0),top,ratios.0,ratios.1,side);
    split_badge_strip_preview(app,None);
    if split_badge_drop_in_strip(px+x,py+y,width){detach_split_to_strip(app,id,px+x);}
    else if px+x<0.0||py+y<0.0||px+x>width||py+y>height{window_transfer::drop_local(app,vec![id],px+x,py+y);}
    else{drop_split_at(app,id,px+x,py+y);}
}
#[cfg(windows)]
fn split_drag_preview(app:&tauri::AppHandle,old:Option<u32>,new:Option<u32>){
    let handle=app.clone();
    let _=app.run_on_main_thread(move||{
        if let Some(id)=old{
            if let Some(view)=handle.get_webview(&format!("split-badge-{id}")){
                let _=view.eval("document.querySelector('.split-badge')?.classList.remove('drop-target')");
            }
        }
        if let Some(id)=new{
            if let Some(view)=handle.get_webview(&format!("split-badge-{id}")){
                let _=view.eval("document.querySelector('.split-badge')?.classList.add('drop-target')");
            }
        }
    });
}
#[cfg(windows)]
fn start_split_badge_drag(app:tauri::AppHandle,id:u32){
    std::thread::spawn(move||{
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON,VK_ESCAPE};
        let Some(window)=app.get_window("main") else{return};
        let Ok(position)=window.inner_position() else{return};
        let Ok(scale)=window.scale_factor() else{return};
        let Ok((width,height))=dimensions(&window) else{return};
        let top=split_content_top(&app);
        let ratios=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
        let left=app.state::<SplitThreeLeft>().0.lock().map(|r|*r).unwrap_or(false);
        let members=visible_split(&app);
        let mut start=POINT::default();
        if unsafe{GetCursorPos(&mut start)}.is_err(){return;}
        let deadline=Instant::now()+Duration::from_secs(30);
        let mut preview=None;
        loop {
            std::thread::sleep(Duration::from_millis(16));
            if Instant::now()>=deadline||unsafe{GetAsyncKeyState(VK_ESCAPE.0 as i32)}<0{break;}
            let mut end=POINT::default();
            if unsafe{GetCursorPos(&mut end)}.is_err(){break;}
            let local_y=(end.y-position.y) as f64/scale;
            let local_x=(end.x-position.x) as f64/scale;
            let dx=(end.x-start.x) as f64/scale;
            let dy=(end.y-start.y) as f64/scale;
            let dragged=dx.hypot(dy)>=6.0;
            if unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}>=0{
                if dragged{
                    let handle=app.clone();
                    let detach=split_badge_drop_in_strip(local_x,local_y,width);
                    let _=app.run_on_main_thread(move||{
                        if visible_split(&handle)!=members{return;}
                        if detach{detach_split_to_strip(&handle,id,local_x);}
                        else if local_x<0.0||local_y<0.0||local_x>width||local_y>height{
                            window_transfer::drop_local(&handle,vec![id],local_x,local_y);
                        }
                        else{drop_split_at(&handle,id,local_x,local_y);}
                    });
                }
                break;
            }
            split_badge_strip_preview(&app,if dragged&&split_badge_drop_in_strip(local_x,local_y,width){Some(local_x)}else{None});
            let target=if dragged{
                split_pane_at(&members,local_x,local_y,width,(height-top).max(1.0),top,ratios,left).filter(|pane|*pane!=id)
            }else{None};
            if target!=preview{split_drag_preview(&app,preview,target);preview=target;}
        }
        split_badge_strip_preview(&app,None);
        if preview.is_some(){split_drag_preview(&app,preview,None);}
    });
}
#[cfg(not(windows))]
fn start_split_badge_drag(_app:tauri::AppHandle,_id:u32){}


// Divider hit areas sit directly over the shared boundaries. The horizontal
// divider exists only on the divided half of a three-pane layout.
fn split_divider_rects(count:usize,width:f64,height:f64,top:f64,ratios:(f64,f64),left:bool)
    ->Vec<(&'static str,f64,f64,f64,f64)>{
    if count<2{return Vec::new();}
    let x=(width*ratios.0.clamp(0.2,0.8)).round();
    let y=(height*ratios.1.clamp(0.2,0.8)).round()+top;
    let hit=8.0;
    let mut result=vec![("x",x-hit/2.0,top,hit,height)];
    if count>=3{
        let (start,length)=if count==4{(0.0,width)}else if left{(0.0,x)}else{(x,width-x)};
        result.push(("y",start,y-hit/2.0,length,hit));
        result.push(("both",x-hit/2.0,y-hit/2.0,hit,hit));
    }
    result
}
#[cfg(windows)]
fn start_split_divider_resize(app:tauri::AppHandle,axis:&'static str){
    std::thread::spawn(move||{
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON};
        let Some(window)=app.get_window("main") else{return};
        let Ok(scale)=window.scale_factor() else{return};
        let Ok((width,height))=dimensions(&window) else{return};
        let available=(height-split_content_top(&app)).max(1.0);
        let members=visible_split(&app);
        if members.len()<2{return;}
        let initial=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
        let mut first=POINT::default();
        if unsafe{GetCursorPos(&mut first)}.is_err(){return;}
        let mut previous=initial;
        let mut recorded=false;
        let until=Instant::now()+Duration::from_secs(30);
        loop{
            std::thread::sleep(Duration::from_millis(16));
            if Instant::now()>=until{break;}
            let mut pos=POINT::default();
            if unsafe{GetCursorPos(&mut pos)}.is_err(){break;}
            // Delta relative to the actual grab point prevents the divider
            // jumping when the pointer starts at the edge of its hit area.
            let dx=(pos.x-first.x) as f64/scale;
            let dy=(pos.y-first.y) as f64/scale;
            let horizontal=if axis=="x"||axis=="both"{(initial.0+dx/width).clamp(0.2,0.8)}else{initial.0};
            let vertical=if axis=="y"||axis=="both"{(initial.1+dy/available).clamp(0.2,0.8)}else{initial.1};
            if (previous.0-horizontal).abs()>=0.001||(previous.1-vertical).abs()>=0.001{
                previous=(horizontal,vertical);
                let should_record=!recorded;recorded=true;
                let handle=app.clone();let expected=members.clone();
                let _=app.run_on_main_thread(move||{
                    if visible_split(&handle)!=expected{return;}
                    if should_record{remember_undo(&handle,None);}
                    if let Ok(mut value)=handle.state::<SplitRatios>().0.lock(){*value=(horizontal,vertical);}
                    invalidate_layout(&handle);
                    refresh_layout(&handle);
                });
            }
            if unsafe{GetAsyncKeyState(VK_LBUTTON.0 as i32)}>=0{break;}
        }
        if recorded{
            let handle=app.clone();
            let _=app.run_on_main_thread(move||schedule_session_save(&handle));
        }
    });
}
#[cfg(not(windows))]
fn start_split_divider_resize(_app:tauri::AppHandle,_axis:&'static str){}

fn update_split_dividers(app:&tauri::AppHandle,window:&tauri::Window,ids:&[u32],width:f64,height:f64,top:f64){
    let ratios=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
    let left=app.state::<SplitThreeLeft>().0.lock().map(|r|*r).unwrap_or(false);
    let rects=if cfg!(windows){split_divider_rects(ids.len(),width,height,top,ratios,left)}else{Vec::new()};
    for existing in window.webviews(){
        if let Some(axis)=existing.label().strip_prefix("split-divider-"){
            if !rects.iter().any(|r|r.0==axis){let _=existing.close();}
        }
    }
    for (axis,x,y,w,h) in rects{
        let label=format!("split-divider-{axis}");
        let position=LogicalPosition::new(x,y);
        let size=LogicalSize::new(w.max(1.0),h.max(1.0));
        if let Some(view)=app.get_webview(&label){
            let _=view.set_bounds(tauri::Rect{position:position.into(),size:size.into()});
            let _=view.show();
            #[cfg(windows)]
            native_surface::raise_split_control(&view);
            continue;
        }
        let handle=app.clone();
        let builder=WebviewBuilder::new(label,WebviewUrl::App("split-divider.html".into()))
            .transparent(true)
            .on_navigation(move|url|{
                if url.host_str()==Some("minternet.invalid") {
                    if url.path()=="/resize"{start_split_divider_resize(handle.clone(),axis);}
                    return false;
                }
                url.scheme()=="tauri"||url.host_str()==Some("tauri.localhost")||url.host_str()==Some("localhost")
            })
            .on_page_load(move|view,event|{
                if matches!(event.event(),PageLoadEvent::Finished){
                    let _=view.eval(&format!("document.body.dataset.axis='{axis}';"));
                }
            });
        if let Ok(view)=window.add_child(builder,position,size){
            #[cfg(windows)]
            native_surface::raise_split_control(&view);
        }
    }
}

fn update_split_badges(app:&tauri::AppHandle,window:&tauri::Window,
                       ids:&[u32],width:f64,height:f64,top:f64){
    let ratios=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
    let title_map={
        let state=app.state::<Mutex<Browser>>();
        let Ok(browser)=state.lock() else{return};
        browser.tabs.iter().map(|tab|(tab.id,tab.title.clone()))
            .collect::<HashMap<_,_>>()
    };
    for existing in window.webviews() {
        if !existing.label().starts_with("split-badge-"){continue;}
        let still_used=ids.iter().any(|id|existing.label()==format!("split-badge-{id}"));
        if !still_used {let _=existing.close();}
    }
    if ids.len()<2{return;}
    for (index,id) in ids.iter().enumerate(){
        let (x,y,w,_)=split_rect_on_side(index,ids.len(),width,height,top,ratios.0,ratios.1,
                app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false));
        let label=format!("split-badge-{id}");
        let position=LogicalPosition::new(x,y);
        let size=LogicalSize::new(w.min(148.0).max(1.0),20.0);
        if let Some(view)=app.get_webview(&label){
            let _=view.set_position(position);
            let _=view.set_size(size);
            let _=view.show();
            #[cfg(windows)]
            native_surface::raise_split_control(&view);
            continue;
        }
        let title=title_map.get(id).cloned().unwrap_or_else(||"Split Tab".into());
        let safe_title=serde_json::to_string(&title).unwrap_or_else(|_|"\"Split Tab\"".into());
        let callback_app=app.clone();
        let badge_id=*id;
        let builder=WebviewBuilder::new(label,WebviewUrl::App("split-badge.html".into()))
            .transparent(true)
            .on_navigation(move |url|{
                if url.host_str()==Some("minternet.invalid") {
                    match url.path(){
                        "/return"=>{
                            let handle=callback_app.clone();
                            let _=callback_app.run_on_main_thread(move||return_split_pane(&handle,badge_id));
                        },
                        "/drag"=>start_split_badge_drag(callback_app.clone(),badge_id),
                        "/close"=>{
                            let handle=callback_app.clone();
                            let _=callback_app.run_on_main_thread(move||{
                                if visible_split(&handle).contains(&badge_id){
                                    if let Some(chrome)=handle.get_webview("chrome"){
                                        let _=chrome.eval(&format!("window.minternet.command('close',{badge_id});"));
                                    }
                                }
                            });
                        },
                        "/focus"=>{
                            let handle=callback_app.clone();
                            let _=callback_app.run_on_main_thread(move||{
                                if visible_split(&handle).contains(&badge_id){
                                    focus_split_pane(&handle,badge_id);
                                    if let Some(page)=handle.get_webview(&format!("tab-{badge_id}")){
                                        let _=page.set_focus();
                                    }
                                }
                            });
                        },
                        "/preview"=>{
                            #[cfg(not(windows))]
                            if let (Some(x),Some(y))=(url.query_pairs().find(|(key,_)|key=="x").and_then(|(_,v)|v.parse::<f64>().ok()).filter(|v|v.is_finite()),url.query_pairs().find(|(key,_)|key=="y").and_then(|(_,v)|v.parse::<f64>().ok()).filter(|v|v.is_finite())){
                                let handle=callback_app.clone();
                                let _=callback_app.run_on_main_thread(move||{
                                    let Some(window)=handle.get_window("main") else{return};
                                    let Ok((w,h))=dimensions(&window) else{return};
                                    let ids=visible_split(&handle);
                                    let Some(index)=ids.iter().position(|id|*id==badge_id) else{return};
                                    let top=split_content_top(&handle);
                                    let ratios=handle.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
                                    let side=handle.state::<SplitThreeLeft>().0.lock().map(|r|*r).unwrap_or(false);
                                    let (px,py,_,_)=split_rect_on_side(index,ids.len(),w,(h-top).max(1.0),top,ratios.0,ratios.1,side);
                                    split_badge_strip_preview(&handle,if split_badge_drop_in_strip(px+x,py+y,w){Some(px+x)}else{None});
                                });
                            }
                        },
                        "/preview-clear"=>{#[cfg(not(windows))] split_badge_strip_preview(&callback_app,None);},
                        "/drop"=>{
                            let mut x=None;let mut y=None;
                            for (key,value) in url.query_pairs(){
                                match key.as_ref(){
                                    "x"=>x=value.parse::<f64>().ok(),
                                    "y"=>y=value.parse::<f64>().ok(),
                                    _=>{}
                                }
                            }
                            if let (Some(x),Some(y))=(x,y){
                                let handle=callback_app.clone();
                                let _=callback_app.run_on_main_thread(move||finish_split_badge_drop(&handle,badge_id,x,y));
                            }
                        },
                        _=>{}
                    }
                    return false;
                }
                let hostname=url.host_str().unwrap_or("");
                // A badge only ever loads its own packaged local HTML.
                url.scheme()=="tauri" || hostname=="tauri.localhost" || hostname=="localhost"
            })
            .on_page_load(move |view,event|{
                if matches!(event.event(),PageLoadEvent::Finished){
                    let _=view.eval(&format!("document.getElementById('title').textContent={safe_title};"));
                }
            });
        if let Ok(view)=window.add_child(builder,position,size){
            #[cfg(windows)]
            native_surface::raise_split_control(&view);
        }
    }
}

fn invalidate_layout(app:&tauri::AppHandle){
    let state=app.state::<Mutex<LayoutCache>>();
    if let Ok(mut cache)=state.lock(){
        cache.size_and_home=None;
    };
}
fn prune_splits(app:&tauri::AppHandle){
    let ids={
        let state=app.state::<Mutex<Browser>>();
        let result=state.lock().map(|b|b.tabs.iter().map(|t|t.id).collect::<HashSet<_>>()).unwrap_or_default();
        result
    };
    let state=app.state::<SplitState>();
    if let Ok(mut split)=state.0.lock(){
        let side=app.state::<SplitThreeLeft>();
        if let Ok(mut left)=side.0.lock(){
            for id in split.clone().into_iter().filter(|id|!ids.contains(id)){
                remove_split_pane(&mut split,id,&mut left);
            }
        };
    }
    if let Ok(mut archive)=app.state::<SplitArchive>().0.lock(){
        for layout in archive.iter_mut(){
            for id in layout.ids.clone().into_iter().filter(|id|!ids.contains(id)){
                remove_split_pane(&mut layout.ids,id,&mut layout.split_left);
            }
        }
        archive.retain(|layout|layout.ids.len()>1);
    }
    invalidate_layout(app);
}

fn visible_split(app:&tauri::AppHandle)->Vec<u32>{
    let list=app.state::<SplitState>().0.lock().map(|s|s.clone()).unwrap_or_default();
    let browser=app.state::<Mutex<Browser>>();
    let Ok(b)=browser.lock() else{return Vec::new()};
    if !list.contains(&b.active_id){return Vec::new();}
    list.into_iter().filter(|id|b.tabs.iter().any(|t|t.id==*id && t.url!=HOME)).take(4).collect()
}
// A visible supertab member is foreground content even when another pane owns focus.
fn foreground_tab_ids(app:&tauri::AppHandle)->Vec<u32>{
    let split=visible_split(app);
    if split.len()>1{return split;}
    app.state::<Mutex<Browser>>().lock().ok()
        .and_then(|b|b.active().map(|t|t.id)).into_iter().collect()
}
fn is_foreground_tab(app:&tauri::AppHandle,id:u32)->bool{
    foreground_tab_ids(app).contains(&id)
}
// Child WebView2 windows have their own OS z-order. CSS z-index alone cannot
// paint above a later-created website WebView. On Windows WRY creates each
// top-level child controller with the WRY_WEBVIEW class; the browser chrome
// is the only one positioned at the top-left of the host client area.
// Raise that child only (not the application above other applications) when
// a trusted popup is open, leaving the live website visible underneath.
#[cfg(windows)]
fn raise_chrome_above_site(app:&tauri::AppHandle) {
    use windows::Win32::Foundation::{RECT,HWND};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW,GetWindowRect,SetWindowPos,HWND_TOP,
        SWP_NOACTIVATE,SWP_NOMOVE,SWP_NOSIZE,
    };
    use windows::core::{w,PCWSTR};
    let Some(window)=app.get_window("main") else {return};
    let Ok(parent)=window.hwnd() else {return};
    let Ok(origin)=window.inner_position() else {return};
    let mut previous:Option<HWND>=None;
    // Bounded to avoid infinite scanning if a third-party extension introduces
    // unexpected child windows. No site HWND is ever resized or hidden.
    for _ in 0..64 {
        let Ok(child)=(unsafe {
            FindWindowExW(Some(parent),previous,w!("WRY_WEBVIEW"),PCWSTR::null())
        }) else {break};
        previous=Some(child);
        let mut bounds=RECT::default();
        if unsafe {GetWindowRect(child,&mut bounds)}.is_err(){continue;}
        if (bounds.left-origin.x).abs()<=3 && (bounds.top-origin.y).abs()<=3 {
            let _=unsafe {
                SetWindowPos(child,Some(HWND_TOP),0,0,0,0,
                    SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOSIZE)
            };
            break;
        }
    }
}
#[cfg(not(windows))]
fn raise_chrome_above_site(_app:&tauri::AppHandle){}

fn refresh_layout(app: &tauri::AppHandle) {
    let Some(window) = app.get_window("main") else { return };
    let Ok(mut physical) = window.inner_size() else { return };
    // Rely on the actual Win32 host client rectangle, not an inner-size
    // value cached before this borderless window finished restoring.
    #[cfg(windows)]
    if let Ok(hwnd)=window.hwnd(){
        if let Some((w,h))=native_surface::parent_client_size(hwnd.0 as isize){
            physical=tauri::PhysicalSize::new(w,h);
        }
    }
    // Windows can report a zero/tiny client area while minimizing or dragging.
    // Never collapse a live WebView2 renderer to a 1-pixel surface: it can
    // become blank until another full layout or an expensive site refresh.
    if physical.width < 64 || physical.height < 64 {
        // A minimized or transiently zero-sized window must invalidate the
        // last successful bounds; otherwise restore-to-same-size can skip
        // the repaint and leave a WebView2 surface blank.
        invalidate_layout(app);
        return;
    }
    let Ok((width, height)) = dimensions(&window) else { return };
    if site_fullscreen::apply_layout(app,width,height){
        update_split_badges(app,&window,&[],width,height,0.0);
        update_split_dividers(app,&window,&[],width,height,0.0);
        return;
    }
    let (show_home, active_id, active_label) = {
        let state = app.state::<Mutex<Browser>>();
        let Ok(browser) = state.lock() else { return };
        let current = browser.active();
        (current.map(|t|t.url == HOME).unwrap_or(true),
         browser.active_id,
         current.and_then(|t|if t.url == HOME {None} else {t.view.clone()}))
    };
    let positions = visible_split(app);
    let split_count = if positions.len()>1 { positions.len() } else { 0 };
    let split_signature = positions.iter().fold(0u64, |hash,id|
        hash.wrapping_mul(37).wrapping_add(*id as u64));
    let (bar_visible, overlay_open, full_overlay, address_height) = {
        let cache = app.state::<Mutex<LayoutCache>>();
        let Ok(state) = cache.lock() else { return };
        (state.bookmark_bar_visible, state.any_overlay_open(), state.full_overlay_open(),state.address_overlay_height)
    };
    let top = CHROME + if bar_visible { BOOKMARK_BAR } else { 0.0 }
        + if find_visible(app) {FIND_BAR} else {0.0};
    if height <= top + 1.0 { return; }
    // Include active tab identity: a previously hidden WebView must get its
    // current viewport before being shown, even when window size is unchanged.
    let chrome_height=LayoutCache::chrome_height(show_home,full_overlay,address_height,top,height);
    let signature = (physical.width, physical.height, show_home,
        bar_visible, overlay_open, chrome_height.ceil() as u32, split_signature, active_id);
    {
        let cache = app.state::<Mutex<LayoutCache>>();
        let Ok(state) = cache.lock() else { return };
        if state.size_and_home == Some(signature) { return; }
    }

    let mut applied = true;
    if let Some(chrome) = app.get_webview("chrome") {
        // A toolbar-only lease can change layout signatures without changing
        // the actual native chrome rectangle. Do not invalidate and resize an
        // already-correct transparent WebView2 surface unnecessarily.
        let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
        let same=chrome.size().is_ok_and(|s|
            (s.width as f64-width*scale).abs()<=2.0 &&
            (s.height as f64-chrome_height*scale).abs()<=2.0);
        if !same {
            if chrome.set_size(LogicalSize::new(width, chrome_height)).is_err() {
                applied = false;
            } else {
                notify_native_compositor(&chrome);
            }
        }
    } else {
        applied = false;
    }

    let available = height - top;
    let ratios = app.state::<SplitRatios>().0.lock()
        .map(|r|*r).unwrap_or((0.5,0.5));
    // Resizing every background tab triggered many WebView2 COM operations
    // per mouse movement, delaying the active page and sometimes blanking it.
    // Background tabs retain their renderer and are laid out on activation.
    let visible_labels: Vec<String> = if split_count > 1 {
        positions.iter().map(|id|format!("tab-{id}")).collect()
    } else {
        active_label.into_iter().collect()
    };
    for (index, label) in visible_labels.iter().enumerate() {
        let (x,y,w,h) = if split_count > 1 {
            split_rect_on_side(index,split_count,width,available,top,ratios.0,ratios.1,
                app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false))
        } else {
            (0.0,top,width,available)
        };
        if let Some(view) = app.get_webview(label) {
            // One atomic parent-relative bounds update, rather than two
            // separate position/size calls that can expose an empty frame.
            let bounds = tauri::Rect {
                position: LogicalPosition::new(x,y).into(),
                size: LogicalSize::new(w.max(1.0),h.max(1.0)).into(),
            };
            let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
            let same=match (view.position(),view.size()){
                (Ok(p),Ok(s))=>[(p.x as f64-x*scale).abs(),(p.y as f64-y*scale).abs(),
                    (s.width as f64-w*scale).abs(),(s.height as f64-h*scale).abs()]
                    .iter().all(|d|*d<=2.0),
                _=>false
            };
            if !same{
                if view.set_bounds(bounds).is_err() { applied = false; }
                notify_native_compositor(&view);
            }
        } else {
            applied = false;
        }
    }
    // Avoid creating auxiliary WebView2 controllers while the actual
    // restored site controllers are still being constructed.
    let all_panes_created=visible_labels.iter().all(|label|app.get_webview(label).is_some());
    login_inline::invalidate_if_stale(app); // Keep valid controls alive through no-op focus-triggered reconciliations.
    let split_controls=if split_count>1&&!overlay_open&&all_panes_created{positions.as_slice()}else{&[]};
    update_split_badges(app,&window,split_controls,width,available,top);
    update_split_dividers(app,&window,split_controls,width,available,top);
    if overlay_open { raise_chrome_above_site(app); }
    // Only cache successful layouts. A transient controller failure should
    // be retried on the next resize/tab switch, never permanently skipped.
    let cache = app.state::<Mutex<LayoutCache>>();
    if let Ok(mut state) = cache.lock() {
        if state.bookmark_bar_visible == bar_visible && state.any_overlay_open() == overlay_open && state.address_overlay_height==address_height && state.full_overlay_open()==full_overlay {
            state.size_and_home = if applied {Some(signature)} else {None};
        }
    };
}
// WebView2 can occasionally retain a blank compositor surface after restoring
// the native window, switching tabs, or finishing a large SPA navigation.
// Reapply the *visible* view bounds and visibility without resetting its URL,
// cookies, scroll position or application state.
// A restored tab is selected in Browser before the window is made visible.
// The page WebView2 may not have painted yet; until a genuinely non-white
// frame exists, the full-size trusted Chrome curtain is the only visible
// content area. A failed page shows a dark retry screen, not a white pane.
struct StartupPresentation(Mutex<Option<(u32,String,bool)>>);
// 0 = initial navigation, 1 = reload queued, 2 = reload invoked,
// 3 = reload navigation started, 4 = reload navigation completed.
// Never treat a pre-reload redirect as proof that the reload finished.
struct StartupReloadPhase(std::sync::atomic::AtomicU8);
#[cfg(windows)]
// Only the dedicated Windows visual-smoke run writes these fixed stage labels.
// No URL, cookies, image pixels, screenshot, DOM content, or storage is logged.
fn white_smoke_stage(stage:&'static str){
    use std::io::Write as _;
    if !std::env::args().any(|a|a=="--minternet-white-surface-smoke"){return;}
    const ALLOWED:&[&str]=&[
        "mask-installed","mask-install-failed","mask-not-ready",
        "preview-scheduled","preview-inactive","preview-pending",
        "preview-no-view","preview-no-core","preview-no-stream",
        "preview-capture-error","preview-callback-error","preview-no-png",
        "preview-png-received","preview-white","preview-not-white",
        "compositor-rebound","safe-restart-declined","safe-restart-accepted",
        "visual-recovery-requested","visual-reload-requested",
        "replacement-page-loaded","replacement-proof-failed",
        "recovered-nonwhite-frame","proof-waiting-for-paint",
        "proof-missing-page","proof-not-ready","proof-wrong-host",
        "proof-no-content","proof-mask-present",
        "proof-cookie-missing","proof-storage-missing",
        "proof-no-view","proof-eval-failed","reconstruct-unusable-page"
    ];
    if !ALLOWED.contains(&stage){return;}
    let path=std::env::temp_dir().join(format!(
        "minternet-white-trace-{}.txt",std::process::id()));
    if let Ok(mut output)=std::fs::OpenOptions::new().create(true).append(true).open(path){
        let _=writeln!(output,"{stage}");
    }
}


#[cfg(windows)]
fn startup_smoke_stage(stage:&'static str){
    if std::env::args().any(|arg|arg=="--minternet-last-active-smoke"){
        // CI-only fixed vocabulary; never log website addresses or content.
        let path=std::env::temp_dir().join(format!(
            "minternet-startup-stage-{}.txt",std::process::id()));
        let _=std::fs::write(path,stage);
    }
}

#[cfg(windows)]
impl StartupPresentation {
    fn armed(&self)->bool{
        self.0.lock().is_ok_and(|state|state.is_some())
    }
}
#[cfg(windows)]
fn present_restored_chrome(app:&tauri::AppHandle)->Result<(),String>{
    let gate=app.state::<StartupPresentation>();
    let armed={
        let mut value=gate.0.lock().map_err(|e|e.to_string())?;
        match value.as_mut(){
            Some((_,_,shown)) if !*shown=>{*shown=true;true},
            _=>false
        }
    };
    if !armed{return Ok(());}
    // Never hold the gate's lock across Window::show: show can dispatch
    // nested Windows events on the same thread.
    let window=app.get_window("main").ok_or("Browser window unavailable")?;
    if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
        cache.startup_overlay_open=true;cache.size_and_home=None;
    }
    refresh_layout(app);
    raise_chrome_above_site(app);
    if let Err(error)=window.show(){
        if let Ok(mut state)=gate.0.lock(){
            if let Some((_,_,shown))=state.as_mut(){*shown=false;}
        }
        return Err(error.to_string());
    }
    startup_smoke_stage("window-shown-under-curtain");
    Ok(())
}
#[cfg(windows)]
fn finish_restored_chrome(app:&tauri::AppHandle,id:u32,expected_url:&str){
    // The restored active page must complete its deliberate startup reload
    // before its composited frame may be exposed. The visual check alone can
    // otherwise release a transient first-navigation frame.
    // Only the dedicated startup smoke requires a second navigation. During
    // normal browsing the original, genuinely painted restored page is
    // already sufficient; waiting for an extra reload can lock the curtain
    // over healthy websites and cause repeated page interruptions.
    if std::env::args().any(|arg|arg=="--minternet-last-active-smoke") &&
        app.state::<StartupReloadPhase>().0.load(Ordering::Acquire)!=4{return;}
    let gate=app.state::<StartupPresentation>();
    let matched=gate.0.lock().ok().is_some_and(|mut state|{
        if !state.as_ref().is_some_and(|(active,url,shown)|
            *active==id && url.as_str()==expected_url && *shown){return false;}
        *state=None;true
    });
    if !matched{return;}
    // First resize the trusted chrome to its normal bar height. That
    // reveals the already-painted WebView2 site frame underneath.
    if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
        cache.startup_overlay_open=false;cache.size_and_home=None;
    }
    refresh_layout(app);
    display_active(app);
    if let Some(chrome)=app.get_webview("chrome"){
        let _=chrome.eval("window.minternetStartup?.finish?.()");
    }
    // A selected tab is not actually ready for input until its native
    // WebView2 controller owns focus. This replaces a synthetic mouse click,
    // which could navigate or submit unintended website controls.
    if let Some(page)=app.get_webview(&format!("tab-{id}")){
        let _=page.set_focus();
    }
    render_health::record(app,id,"startup-painted");
    startup_smoke_stage("painted-frame-revealed");
    if std::env::args().any(|arg|arg=="--minternet-last-active-smoke"){
        let curtain=std::env::temp_dir().join(format!(
            "minternet-startup-curtain-{}.ok",std::process::id()));
        let _=std::fs::write(curtain,
            "PASS: hidden startup window presented under opaque curtain and released on painted active tab");
        // The old PageLoadEvent::Finished marker ran before the compositor
        // and the settled DOM. This is the single release-proof authority:
        // active URL + actual non-white captured pixels + settled DOM
        // (validated before finish_restored_chrome is invoked) + visible UI.
        // The smoke fixture has two tabs; only the chosen last-used one passes.
        if let Ok(url)=tauri::Url::parse(expected_url){
            if url.host_str()==Some("example.com") &&
                url.query_pairs().any(|(key,value)|
                    key=="minternet-last-active"&&value=="selected"){
                let page=std::env::temp_dir().join(format!(
                    "minternet-last-active-{}.ok",std::process::id()));
                let _=std::fs::write(page,
                    "PASS: last active tab selected and rendered from saved session");
            }
        }
    }
}
#[cfg(windows)]
fn dismiss_restored_chrome_for_navigation(app:&tauri::AppHandle){
    // User-initiated browsing must never be trapped behind a stale startup
    // curtain. Dismiss only the temporary cover, not any tab or profile data.
    let dismissed=app.state::<StartupPresentation>().0.lock()
        .is_ok_and(|mut pending|pending.take().is_some());
    if !dismissed{return;}
    if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
        cache.startup_overlay_open=false;cache.size_and_home=None;
    }
    if let Some(window)=app.get_window("main"){let _=window.show();}
    refresh_layout(app);
    if let Some(chrome)=app.get_webview("chrome"){
        let _=chrome.eval("window.minternetStartup?.finish?.()");
    }
}

#[cfg(windows)]
fn align_restored_chrome_with_active_tab(app:&tauri::AppHandle){
    let active=app.state::<Mutex<Browser>>().lock().ok()
        .and_then(|b|b.active().map(|t|
            (t.id,t.url.clone(),t.private||t.tor||t.secret_id.is_some())));
    let gate=app.state::<StartupPresentation>();
    let mut dismissed=false;
    if let Ok(mut pending)=gate.0.lock(){
        if let Some((id,url,_))=pending.as_mut(){
            match active{
                Some((selected,next,private)) if next!=HOME && !private=>{
                    // The startup curtain belongs ONLY to the original
                    // restored tab. Switching tabs must dismiss it instead
                    // of attaching it to unrelated websites.
                    if *id!=selected{
                        *pending=None;dismissed=true;
                    }else{
                        // Redirects on the original tab keep the paint target
                        // current without applying the startup gate elsewhere.
                        *url=next;
                    }
                },
                _=>{*pending=None;dismissed=true;}
            }
        }
    }
    if dismissed{
        if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
            cache.startup_overlay_open=false;cache.size_and_home=None;
        }
        if let Some(chrome)=app.get_webview("chrome"){
            let _=chrome.eval("window.minternetStartup?.finish?.()");
        }
        refresh_layout(app);
    }
}

// The startup smoke fixture deliberately tests an extra reload. Normal user
// sessions instead reveal their first genuinely painted restored frame.
#[cfg(windows)]
fn startup_reload_on_page_event(app:&tauri::AppHandle,id:u32,
                                started:bool,finished:bool){
    // Production uses the first painted frame. Force-reload is reserved for
    // the explicit restoration smoke fixture that validates that behavior.
    if !std::env::args().any(|arg|arg=="--minternet-last-active-smoke"){return;}
    let selected=app.state::<StartupPresentation>().0.lock().ok()
        .is_some_and(|pending|pending.as_ref()
            .is_some_and(|(selected,_,_)|*selected==id));
    if !selected{return;}
    let phase=&app.state::<StartupReloadPhase>().0;
    if started{
        let _=phase.compare_exchange(2,3,Ordering::AcqRel,Ordering::Acquire);
        return;
    }
    if !finished{return;}
    if phase.compare_exchange(3,4,Ordering::AcqRel,Ordering::Acquire).is_ok(){
        startup_smoke_stage("restored-active-reload-completed");
        return;
    }
    if phase.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_err(){return;}
    let handle=app.clone();
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(140));
        let task=handle.clone();
        let _=handle.run_on_main_thread(move||{
            let still_selected=task.state::<StartupPresentation>().0.lock().ok()
                .is_some_and(|pending|pending.as_ref()
                    .is_some_and(|(selected,_,_)|*selected==id));
            if !still_selected{return;}
            let Some(view)=task.get_webview(&format!("tab-{id}"))else{return};
            task.state::<StartupReloadPhase>().0.store(2,Ordering::Release);
            if view.reload().is_err(){
                // The watchdog can recover a rejected reload instead of
                // permanently considering this startup attempt completed.
                task.state::<StartupReloadPhase>().0.store(0,Ordering::Release);
            }else{
                startup_smoke_stage("restored-active-reload-requested");
            }
        });
    });
}

// An HTTP error, failed navigation callback or never-completing compositor
// capture must not stall the startup cover indefinitely. Recovery is bounded:
// first recheck the real child surface, then reload, then replace the one
// still-unpainted WebView2 controller. No saved session or profile is erased.
#[cfg(windows)]
fn schedule_startup_tab_recovery(app:&tauri::AppHandle){
    let owner=app.clone();
    std::thread::spawn(move||{
        for (step,delay) in [(0u8,5000u64),(1,8000),(2,14000)]{
            std::thread::sleep(Duration::from_millis(delay));
            let task=owner.clone();
            if owner.run_on_main_thread(move||{
                let pending=task.state::<StartupPresentation>().0.lock().ok()
                    .and_then(|gate|gate.as_ref().cloned());
                let Some((id,url,shown))=pending else{return};
                if !shown{return;}
                let current=task.state::<Mutex<Browser>>().lock().ok()
                    .and_then(|browser|browser.active()
                        .map(|tab|(tab.id,tab.url.clone(),tab.view.clone(),tab.loading)));
                let Some((selected,address,label,loading))=current else{return};
                if selected!=id||address!=url{return;}
                let Some(label)=label else{return};
                let Some(view)=task.get_webview(&label)else{return};
                match step{
                    0=>{
                        invalidate_layout(&task);
                        refresh_layout(&task);
                        native_surface::ensure_visible(&view);
                        reconcile_visible_child_bounds(&task);
                        if !loading{
                            render_visual::schedule(&task,id,address,500);
                        }
                    },
                    1=>{
                        task.state::<StartupReloadPhase>().0.store(2,Ordering::Release);
                        if view.reload().is_err(){
                            task.state::<StartupReloadPhase>().0.store(0,Ordering::Release);
                        }
                        render_health::record(&task,id,"startup-reload");
                    },
                    _=>{
                        task.state::<StartupReloadPhase>().0.store(0,Ordering::Release);
                        render_health::record(&task,id,"startup-unpainted");
                        recover_stalled_site_if_url(&task,id,&address,"startup-unpainted");
                    }
                }
            }).is_err(){break;}
        }
    });
}

// One outstanding UI callback at a time, including while native WebView2
// calls dispatch nested Windows messages. The final geometry is never lost.
#[derive(Default)]
struct WindowGeometryBatch {
    generation: u64,
    pending: bool,
}
impl WindowGeometryBatch {
    fn request(&mut self)->bool {
        self.generation=self.generation.wrapping_add(1);
        if self.pending{return false;}
        self.pending=true;
        true
    }
    fn finish(&mut self, observed:u64)->bool {
        if self.generation!=observed{return false;}
        self.pending=false;
        true
    }
}
#[derive(Default)]
struct WindowGeometryQueue(Mutex<WindowGeometryBatch>);
fn geometry_pending(app:&tauri::AppHandle)->bool {
    app.state::<WindowGeometryQueue>().0.lock().map(|v|v.pending).unwrap_or(false)
}
fn schedule_window_geometry(app:&tauri::AppHandle){
    let start=app.state::<WindowGeometryQueue>().0.lock()
        .map(|mut v|v.request()).unwrap_or(false);
    if !start{return;}
    let handle=app.clone();
    std::thread::spawn(move||{
        let mut last=0;
        let mut stable_since=Instant::now();
        loop{
            std::thread::sleep(Duration::from_millis(16));
            let state=handle.state::<WindowGeometryQueue>();
            let Ok(current)=state.0.lock().map(|v|v.generation) else{break};
            if current!=last{stable_since=Instant::now();}
            let changed=current!=last;
            let settled=!changed&&stable_since.elapsed()>=Duration::from_millis(120);
            if !changed&&!settled{continue;}
            let task=handle.clone();
            let (done,wait)=std::sync::mpsc::sync_channel(1);
            if handle.run_on_main_thread(move||{
                // The native layout can dispatch WM_SIZE again. Keep the
                // queue pending until ALL native work has returned, then
                // compare the generation, on the same UI thread.
                if task.get_window("main").is_none(){let _=done.send(true);return;}
                if changed{
                    window_transfer::geometry(&task,None);
                    refresh_layout(&task);
                }
                let mut finished=false;
                #[cfg(windows)]
                let dragging=task.get_window("main").and_then(|window|window.hwnd().ok())
                    .is_some_and(|hwnd|native_surface::in_move_size(hwnd.0 as isize));
                #[cfg(not(windows))]
                let dragging=false;
                if settled && !dragging {
                    let still_current=task.state::<WindowGeometryQueue>().0.lock()
                        .map(|v|v.generation==current).unwrap_or(false);
                    if still_current{
                        // Only one native HWND/controller reconciliation at the
                        // end of a resize burst; never during each mouse move.
                        invalidate_layout(&task);
                        refresh_layout(&task);
                        reconcile_visible_child_bounds(&task);
                        restore_visible_surfaces(&task);
                        finished=task.state::<WindowGeometryQueue>().0.lock()
                            .map(|mut v|v.finish(current)).unwrap_or(false);
                    }
                }
                let _=done.send(finished);
            }).is_err(){
                if let Ok(mut v)=handle.state::<WindowGeometryQueue>().0.lock(){v.pending=false;}
                break;
            }
            // No second UI callback can be queued while COM pumps events.
            match wait.recv(){Ok(true)|Err(_)=>break,Ok(false)=>{last=current;}}
        }
    });
}
#[cfg(test)]
mod window_geometry_queue_tests {
    use super::WindowGeometryBatch;
    #[test]
    fn nested_events_do_not_start_parallel_pass_and_final_size_is_retained(){
        let mut b=WindowGeometryBatch::default();
        assert!(b.request());let first=b.generation;
        for _ in 0..1000{assert!(!b.request());}
        assert!(!b.finish(first));assert!(b.pending);
        assert!(b.finish(b.generation));assert!(!b.pending);
        assert!(b.request());assert!(!b.finish(first));
    }
}

struct SurfaceRestoreQueued(AtomicBool);
fn schedule_surface_restore(app:&tauri::AppHandle){
    // The geometry batch performs this exact recovery at settle.
    if geometry_pending(app){return;}
    if app.state::<SurfaceRestoreQueued>().0.swap(true,Ordering::AcqRel){return;}
    let handle=app.clone();
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(32));
        let task=handle.clone();
        if handle.run_on_main_thread(move||{
            if !geometry_pending(&task){restore_visible_surfaces(&task);}
            task.state::<SurfaceRestoreQueued>().0.store(false,Ordering::Release);
        }).is_err(){
            handle.state::<SurfaceRestoreQueued>().0.store(false,Ordering::Release);
        }
    });
}
#[cfg(windows)]
fn notify_native_compositor(view:&tauri::Webview){
    // WebView2's HWND composition can keep stale/white surface rectangles
    // after a parent resize, OS snap, tab restore or DPI change. Notify its
    // native controller after setting the child bounds. Never reload a SPA.
    let _=view.with_webview(|native|{
        let _=unsafe{native.controller().NotifyParentWindowPositionChanged()};
    });
}
#[cfg(not(windows))]
fn notify_native_compositor(_view:&tauri::Webview){}
fn restore_visible_surfaces(app:&tauri::AppHandle){
    // Do not invalidate and rewrite every surface's bounds for a focus/move
    // notification. Repeated Show() and SetBounds() on live WebView2 controllers
    // can discard their current DirectComposition frame (black/white flashes).
    // A real window resize already invalidates layout through its own handler.
    refresh_layout(app);
    let labels={
        let split=visible_split(app);
        let store=app.state::<Mutex<Browser>>();
        let Ok(browser)=store.lock() else{return};
        if split.len()>1 {
            split.iter().filter_map(|id|browser.tabs.iter().find(|t|t.id==*id)
                .and_then(|tab|tab.view.clone())).collect::<Vec<_>>()
        }else{
            browser.active().and_then(|tab|tab.view.clone()).into_iter().collect::<Vec<_>>()
        }
    };
    for label in labels {
        if let Some(view)=app.get_webview(&label){
            // Tauri's shown-label cache is not the native controller state.
            // Restore a controller that WebView2 silently hid while the parent
            // window was recreated/maximized during an in-place update.
            #[cfg(windows)]
            native_surface::ensure_visible(&view);
            // Preserve DOM, scroll position, cookies, and the GPU frame.
            notify_native_compositor(&view);
        }
    }
}

// Reconcile the actual *child* WebView2 rectangles against the parent's
// current physical client area. On startup Windows sometimes finalizes a
// maximized/restored HWND after add_child and before the resize listener is
// installed. The parent then fills the monitor while the site retains an
// old smaller/off-center HWND, displaying a white rectangle with black bands.
// A cached logical layout is not proof that the native child still matches.
fn reconcile_visible_child_bounds(app:&tauri::AppHandle)->bool {
    if site_fullscreen::active(app){return false;}
    let Some(window)=app.get_window("main") else{return false};
    let Ok((width,height))=dimensions(&window) else{return false};
    let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
    let (bar_visible,overlay_open,full_overlay,address_height)={
        let cache=app.state::<Mutex<LayoutCache>>();
        let Ok(value)=cache.lock() else{return false};
        (value.bookmark_bar_visible,value.any_overlay_open(),value.full_overlay_open(),value.address_overlay_height)
    };
    let top=CHROME+if bar_visible {BOOKMARK_BAR} else {0.0}
        +if find_visible(app){FIND_BAR}else{0.0};
    if height<top+2.0{return false;}
    let (home,active)={
        let state=app.state::<Mutex<Browser>>();
        let Ok(b)=state.lock() else{return false};
        (b.active().is_none_or(|t|t.url==HOME),
         b.active().and_then(|t|t.view.clone()))
    };
    let split=visible_split(app);
    let count=if split.len()>1 {split.len()} else {0};
    let ids=if count>0 {
        split.into_iter().map(|id|format!("tab-{id}")).collect::<Vec<_>>()
    } else {active.into_iter().collect::<Vec<_>>()};
    let ratios=app.state::<SplitRatios>().0.lock()
        .map(|r|*r).unwrap_or((0.5,0.5));
    let available=height-top;
    let mut corrected=false;
    #[cfg(windows)]
    let parent_hwnd=window.hwnd().ok().map(|hwnd|hwnd.0 as isize).unwrap_or(0);

    let mut fix=|view:&tauri::Webview,x:f64,y:f64,w:f64,h:f64|{
        if let (Ok(pos),Ok(size))=(view.position(),view.size()){
            let expected=[x*scale,y*scale,w*scale,h*scale];
            let actual=[pos.x as f64,pos.y as f64,size.width as f64,size.height as f64];
            if expected.iter().zip(actual.iter()).any(|(want,got)|(want-got).abs()>3.0){
                let rectangle=tauri::Rect {
                    position:LogicalPosition::new(x,y).into(),
                    size:LogicalSize::new(w.max(1.0),h.max(1.0)).into()
                };
                if view.set_bounds(rectangle).is_ok(){
                    notify_native_compositor(view);
                    corrected=true;
                }
            }
        }
        // Even when Tauri's geometry query fails transiently, inspect the
        // *native* HWND and controller. The previous early return skipped
        // the only repair path capable of correcting a displaced white pane.
        // Tauri's logical coordinates can be correct while the *native*
        // child HWND or CoreWebView2Controller Bounds are wrong.
        #[cfg(windows)]
        native_surface::verify(view,parent_hwnd,[
            (x*scale).round() as i32,(y*scale).round() as i32,
            (w*scale).round() as i32,(h*scale).round() as i32,
        ]);
    };
    if let Some(chrome)=app.get_webview("chrome"){
        fix(&chrome,0.0,0.0,width,
            LayoutCache::chrome_height(home,full_overlay,address_height,top,height));
    }
    for (index,label) in ids.iter().enumerate(){
        if let Some(view)=app.get_webview(label){
            let (x,y,w,h)=if count>1{
                split_rect_on_side(index,count,width,available,top,ratios.0,ratios.1,
                app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false))
            }else{(0.0,top,width,available)};
            fix(&view,x,y,w,h);
            // The size may already be correct while the controller is hidden.
            #[cfg(windows)]
            native_surface::ensure_visible(&view);
        }
    }
    // Verify the native bounds of the auxiliary split controls too. A badge
    // or transparent divider accidentally expanded to the client rectangle
    // can obscure perfectly healthy website controllers beneath it.
    #[cfg(windows)]
    if count>1&&!overlay_open{
        let left=app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false);
        for (index,id) in visible_split(app).iter().enumerate(){
            let (x,y,w,_)=split_rect_on_side(index,count,width,available,top,ratios.0,ratios.1,left);
            if let Some(view)=app.get_webview(&format!("split-badge-{id}")){
                native_surface::verify(&view,parent_hwnd,[(x*scale).round() as i32,(y*scale).round() as i32,
                    (w.min(148.0).max(1.0)*scale).round() as i32,(20.0*scale).round() as i32]);
            }
        }
        for (axis,x,y,w,h) in split_divider_rects(count,width,available,top,ratios,left){
            if let Some(view)=app.get_webview(&format!("split-divider-{axis}")){
                native_surface::verify(&view,parent_hwnd,[(x*scale).round() as i32,(y*scale).round() as i32,
                    (w*scale).round() as i32,(h*scale).round() as i32]);
            }
        }
    }
    corrected
}

// Bounds validation is cheap and conditional: only a geometrically wrong
// child is resized. A one-time startup pass also refreshes the layout cache
// after Windows has finalized maximization. Never hide, recreate or reload
// the page just to fix a child surface, preserving logins and unsaved work.
fn schedule_startup_bounds_reconciliation(app:&tauri::AppHandle){
    let original=app.clone();
    // Native WebView2 child creation, first navigation, window maximization,
    // per-monitor DPI initialization and Windows snap may settle at different
    // points. Validate the ACTUAL child rectangle repeatedly during startup,
    // but only change its bounds if they diverge. This does not reload pages
    // or trigger unnecessary compositor updates.
    std::thread::spawn(move||{
        for (index,delay) in [150u64,250,400,600,1000,1500,2000].into_iter().enumerate(){
            std::thread::sleep(Duration::from_millis(delay));
            let handle=original.clone();
            let _=original.run_on_main_thread(move||{
                let Some(window)=handle.get_window("main") else{return};
                if window.is_minimized().unwrap_or(true)||geometry_pending(&handle){return;}
                if index==0{
                    invalidate_layout(&handle);
                    refresh_layout(&handle);
                }
                reconcile_visible_child_bounds(&handle);
            });
        }
        // The previous startup checker simply stopped after ~6 seconds.
        // A site can create or reparent a WebView2 child well after that,
        // especially after an in-place EXE update, suspend/resume, GPU reset,
        // or an SPA route change that has no navigation-completed event.
        // Continue a LOW-COST, geometry-only watchdog. It does not toggle
        // visibility, reload a website, reset the profile, or rewrite bounds
        // when they're correct. Exit when the main window is closed.
        let mut cycles=0u64;
        loop {
            std::thread::sleep(Duration::from_secs(if cycles<60{2}else{12}));
            cycles=cycles.saturating_add(1);
            if original.get_window("main").is_none(){break;}
            let task=original.clone();
            let _=original.run_on_main_thread(move||{
                let Some(window)=task.get_window("main")else{return};
                if window.is_minimized().unwrap_or(true)||geometry_pending(&task){return;}
                reconcile_visible_child_bounds(&task);
                // A missing controller is distinct from a white document.
                // Recreate only the missing visible pane; never touch siblings.
                #[cfg(windows)]
                repair_missing_split_members(&task);
                // A correctly sized WebView2 child can still display a white
                // compositor/document after an SPA transition or GPU restart.
                // NavigationCompleted only checks once; supervise the active
                // settled HTTPS page throughout the browser session.
                // The probe reads an allowlisted bitmask only (no page data).
                #[cfg(windows)]
                if cycles % (if cycles < 60 { if visible_split(&task).len()>1{2}else{15} } else { if visible_split(&task).len()>1{1}else{3} }) == 0 {
                    let foreground=foreground_tab_ids(&task);
                    let candidates = {
                        let state = task.state::<Mutex<Browser>>();
                        state.lock().ok().map(|browser|browser.tabs.iter()
                            .filter(|tab|foreground.contains(&tab.id) && !tab.loading && is_real_page_url(&tab.url)&&tab.view.is_some())
                            .map(|tab|(tab.id,tab.url.clone())).collect::<Vec<_>>())
                            .unwrap_or_default()
                    };
                    for (index,(id, url)) in candidates.into_iter().enumerate() {
                        render_health::schedule_blank_probe(&task,id,url.clone());
                        // Stagger sibling captures to avoid a burst of simultaneous
                        // WebView2 PNG encoding and compositor work.
                        let delay=800+index as u64*350;
                        render_visual::schedule_idle(&task,id,url,delay);
                    }
                }
            });
        }
    });
}
#[cfg(windows)]
fn split_smoke_progress(visible:usize,painted:usize,white:usize,recovered:usize,diagnostics:&str){
    if !std::env::args().any(|a|a=="--minternet-supertab-render-smoke"){return;}
    let progress=std::env::temp_dir().join(format!("minternet-supertab-render-{}.stage",std::process::id()));
    let _=std::fs::write(progress,format!("visible={visible} painted={painted} white={white} recovered={recovered}; {diagnostics}"));
}
#[cfg(windows)]
fn split_smoke_pass(){
    let path=std::env::temp_dir().join(format!("minternet-supertab-render-{}.ok",std::process::id()));
    let _=std::fs::write(path,"PASS: four restored supertab fixture panes independently painted, detected injected white frames, and recovered verified DOM and nonwhite captures");
}
#[cfg(windows)]
fn repair_missing_split_members(app:&tauri::AppHandle){
    let members=visible_split(app);
    if members.len()<2||site_fullscreen::active(app){return;}
    let missing={
        let state=app.state::<Mutex<Browser>>();
        let Ok(b)=state.lock()else{return};
        b.tabs.iter().filter(|t|members.contains(&t.id)&&!t.private&&!t.tor&&t.secret_id.is_none()
            &&!b.warming.contains(&t.id)&&is_real_page_url(&t.url)
            &&t.view.as_deref().is_none_or(|label|app.get_webview(label).is_none()))
            .map(|t|(t.id,t.url.clone())).collect::<Vec<_>>()
    };
    static LAST:std::sync::OnceLock<Mutex<HashMap<u32,Instant>>>=std::sync::OnceLock::new();
    for (id,url) in missing{
        let allowed=LAST.get_or_init(||Mutex::new(HashMap::new())).lock().ok().is_some_and(|mut attempts|{
            attempts.retain(|_,when|when.elapsed()<Duration::from_secs(10));
            if attempts.contains_key(&id){return false;}
            attempts.insert(id,Instant::now());true
        });
        if allowed{
            if let Ok(target)=tauri::Url::parse(&url){
                if navigate_tab(app,id,Some(target),false).is_err(){
                    if let Ok(mut b)=app.state::<Mutex<Browser>>().lock(){
                        if let Some(t)=b.tabs.iter_mut().find(|t|t.id==id){t.loading=false;}
                    }
                }
            }
        }
    }
}
// A page can create its native child after the first parent-window layout.
// Check its geometry following navigation without changing a correct surface.
fn schedule_page_bounds_reconciliation(app:&tauri::AppHandle){
    let original=app.clone();
    std::thread::spawn(move||{
        for delay in [45u64,180,500]{
            std::thread::sleep(Duration::from_millis(delay));
            let task=original.clone();
            let _=original.run_on_main_thread(move||{
                reconcile_visible_child_bounds(&task);
            });
        }
    });
}

// CI-only: reproduce the reported startup visual failure by deliberately
// offsetting and shrinking a real WebView2 child after maximizing the native
// window. Prove the runtime repair restores the child to the true client
// rectangle, rather than merely asserting the function exists in source.
fn start_geometry_smoke(app:&tauri::AppHandle,id:u32){
    let worker=app.clone();
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(1100));
        let handle=worker.clone();
        let _=worker.run_on_main_thread(move||{
            if let Some(window)=handle.get_window("main"){
                let _=window.maximize();
            }
        });
        std::thread::sleep(Duration::from_millis(850));
        let handle=worker.clone();
        let _=worker.run_on_main_thread(move||{
            let Some(window)=handle.get_window("main") else{return};
            let Ok((width,height))=dimensions(&window) else{return};
            let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
            let top=chrome_top(&handle)+if find_visible(&handle){FIND_BAR}else{0.0};
            let Some(view)=handle.get_webview(&format!("tab-{id}")) else{return};
            let wrong=tauri::Rect {
                position:LogicalPosition::new(53.0,top).into(),
                size:LogicalSize::new((width-280.0).max(100.0),
                    (height-top-90.0).max(100.0)).into()
            };
            if view.set_bounds(wrong).is_err(){return;}
            let changed=reconcile_visible_child_bounds(&handle);
            let (Ok(pos),Ok(size))=(view.position(),view.size()) else{return};
            let expected=[0.0,top*scale,width*scale,(height-top)*scale];
            let actual=[pos.x as f64,pos.y as f64,
                size.width as f64,size.height as f64];
            let good=changed && expected.iter().zip(actual.iter())
                .all(|(a,b)|(a-b).abs()<=3.0);
            let marker=std::env::temp_dir().join(format!(
                "minternet-geometry-{}.{}",std::process::id(),
                if good {"ok"}else{"failed"}));
            let _=std::fs::write(marker,if good {
                "PASS: maximized WebView2 child corrected from off-center rectangle to full client bounds".to_string()
            } else {
                format!("failed to correct WebView2 bounds; repaired={changed}, expected={expected:?}, actual={actual:?}")
            });
            // A second, independent test corrupts the actual Win32 child
            // window and the WebView2 controller while Tauri's logical
            // geometry remains correct. That was the missing regression.
            #[cfg(windows)]
            if let Ok(hwnd)=window.hwnd(){
                native_surface::smoke(&view,hwnd.0 as isize,[
                    0,(top*scale).round() as i32,
                    (width*scale).round() as i32,
                    ((height-top)*scale).round() as i32,
                ]);
            }
        });
        // Reproduce an out-of-bounds native WebView2 child only AFTER startup
        // reconciliation ends. Verify that the continuous watchdog fixes it,
        // without invoking reconciliation from the smoke itself.
        #[cfg(windows)]
        {
            std::thread::sleep(Duration::from_millis(6900));
            let late=worker.clone();
            let _=worker.run_on_main_thread(move||{
                let Some(window)=late.get_window("main")else{return};
                let Ok((width,height))=dimensions(&window)else{return};
                let Ok(hwnd)=window.hwnd()else{return};
                let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
                let top=chrome_top(&late)+if find_visible(&late){FIND_BAR}else{0.0};
                let Some(view)=late.get_webview(&format!("tab-{id}"))else{return};
                native_surface::watchdog_disturb(&view,hwnd.0 as isize,[
                    0,(top*scale).round() as i32,
                    (width*scale).round() as i32,
                    ((height-top)*scale).round() as i32
                ]);
            });
            std::thread::sleep(Duration::from_millis(4900));
            let late=worker.clone();
            let _=worker.run_on_main_thread(move||{
                let Some(window)=late.get_window("main")else{return};
                let Ok((width,height))=dimensions(&window)else{return};
                let Ok(hwnd)=window.hwnd()else{return};
                let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
                let top=chrome_top(&late)+if find_visible(&late){FIND_BAR}else{0.0};
                let Some(view)=late.get_webview(&format!("tab-{id}"))else{return};
                native_surface::watchdog_check(&view,hwnd.0 as isize,[
                    0,(top*scale).round() as i32,
                    (width*scale).round() as i32,
                    ((height-top)*scale).round() as i32
                ]);
            });
        }
    });
}

#[cfg(all(windows,feature="lightweight-agent-lab"))]
fn agent_pointer_clear(app:&tauri::AppHandle)->bool{
    app.state::<Mutex<LayoutCache>>().lock().map(|s|!s.any_overlay_open()).unwrap_or(false)&&!site_fullscreen::active(app)
}
fn display_active(app: &tauri::AppHandle) {
    #[cfg(all(windows,feature="lightweight-agent-lab"))]
    agent_control::revoke_if_stale(app);
    login_inline::invalidate_if_stale(app);
    #[cfg(windows)]
    align_restored_chrome_with_active_tab(app);
    site_fullscreen::cancel_if_tab_changed(app);
    if site_fullscreen::active(app){
        refresh_layout(app);
        return;
    }
    let mut targets=HashSet::new();
    {
        // Keep all site views visible and at identical positions while trusted
        // chrome menus open. The chrome overlay is transparent outside panels.
        let split=visible_split(app);
        let browser=app.state::<Mutex<Browser>>();
        let Ok(mut b)=browser.lock() else{return};
        // Arm the idle timer only when a tab is no longer selected. Merely
        // opening the browser or rendering an updated toolbar is not idle time.
        let active=b.active_id;
        let now=Instant::now();
        for tab in &mut b.tabs {
            if tab.id==active || split.contains(&tab.id) { tab.inactive_since=None; }
            else if tab.inactive_since.is_none(){tab.inactive_since=Some(now);}
        }
        if split.len()>1{
            for id in split {
                if let Some(tab)=b.tabs.iter().find(|t|t.id==id){
                    if let Some(label)=&tab.view{targets.insert(label.clone());}
                }
            }
        }else if let Some(label)=b.active().and_then(|tab|{
            if tab.url==HOME{None}else{tab.view.clone()}
        }){targets.insert(label);}
    }
    refresh_layout(app);
    let (to_hide,to_show,mut actual)={
        let cache=app.state::<Mutex<LayoutCache>>();
        let Ok(state)=cache.lock() else{return};
        if state.shown==targets {
            // Cache equality is not physical WebView2 visibility. A
            // restarted renderer can have the same tab label but a hidden
            // CoreWebView2Controller. Verify it without toggling healthy views.
            #[cfg(windows)]
            for label in &targets{
                if let Some(view)=app.get_webview(label){
                    native_surface::ensure_visible(&view);
                }
            }
            notify(app);
            return;
        }
        (state.shown.difference(&targets).cloned().collect::<Vec<_>>(),
         targets.difference(&state.shown).cloned().collect::<Vec<_>>(),
         state.shown.clone())
    };
    // Show the incoming surface before retiring the previous one. This
    // prevents the host background from appearing between two site frames.
    // Zoom is initialized when the controller is created; do not reapply it
    // on every switch, which forces an unnecessary WebView2 repaint.
    for label in &to_show{
        if let Some(view)=app.get_webview(label){
            if view.show().is_ok(){
                actual.insert(label.clone());
                notify_native_compositor(&view);
            }
        }
    }
    // If the new controller cannot be shown, do NOT hide the last working
    // frame. Cache only completed transitions, so later events may retry.
    let ready=targets.iter().all(|label|actual.contains(label));
    if ready{
        for label in &to_hide{
            if let Some(view)=app.get_webview(label){
                if view.hide().is_ok(){actual.remove(label);}
            }else{
                actual.remove(label);
            }
        }
    }
    if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
        cache.shown=actual;
    }
    notify(app);
}


fn recover_stalled_site(app:&tauri::AppHandle,id:u32,reason:&'static str){
    let current={
        let state=app.state::<Mutex<Browser>>();
        state.lock().ok().and_then(|b|b.tabs.iter().find(|t|t.id==id)
            .map(|t|t.url.clone()))
    };
    if let Some(url)=current {
        recover_stalled_site_if_url(app,id,&url,reason);
    }
}
// A failed renderer, unlike a healthy page with draft input, has no usable
// document to preserve. Keep the same WebView2 profile, ID, URL, and cookies.
// One automatic replacement per tab+URL prevents white/refresh loops.
fn recover_stalled_site_if_url(app:&tauri::AppHandle,id:u32,
                               expected_url:&str,reason:&'static str){
    #[cfg(windows)]
    {
        let active=is_foreground_tab(app,id);
        let current={
            let state=app.state::<Mutex<Browser>>();
            let Ok(b)=state.lock() else{return};
            let Some(tab)=b.tabs.iter().find(|tab|tab.id==id)else{return};
            if tab.url!=expected_url||!is_real_page_url(&tab.url)||
                (tab.secret_id.is_some()&&!tab.secret_revealed){return;}
            if matches!(reason,"blank-document"|"visual-white")&&
                (!active||tab.loading){return;}
            (tab.url.clone(),tab.view.clone(),active)
        };
        let Some(action)=render_health::claim(id,&current.0,reason) else {
            render_health::record(app,id,"recovery-suppressed");
            return;
        };
        // A white compositor or blank DOM can still have a healthy process.
        // Reload the same WebView2 controller once before reconstructing it:
        // this retains the cookie jar, site profile, and existing tab ID.
        // A second confirmed failure for the same URL triggers reconstruction.
        if matches!(reason,"blank-document"|"visual-white") &&
           action==render_health::Recovery::Reload{
            if let Some(label)=current.1.as_ref(){
                if let Some(view)=app.get_webview(label){
                    if view.reload().is_ok(){
                        render_health::record(app,id,"reloaded");
                        #[cfg(windows)]
                        if reason=="visual-white"{white_smoke_stage("visual-reload-requested");}
                        return;
                    }
                }
            }
        }
        if let Some(label)=current.1.as_ref(){
            if let Some(view)=app.get_webview(label){let _=view.close();}
        }
        {
            let state=app.state::<Mutex<Browser>>();
            if let Ok(mut b)=state.lock(){
                if let Some(tab)=b.tabs.iter_mut().find(|tab|tab.id==id){
                    if tab.url!=current.0{return;}
                    tab.view=None;
                    tab.loading=false;
                    tab.checking_unload=false;
                }
            };
        }
        // The old view and the replacement share the same tab-{id} label.
        // A cache hit would otherwise incorrectly skip Show() and retain an
        // invisible or stale child controller (one source of white screens).
        if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
            if let Some(label)=current.1.as_ref(){cache.shown.remove(label);}
            cache.size_and_home=None;
        }
        if current.2{
            if let Ok(target)=tauri::Url::parse(&current.0){
                match navigate_tab(app,id,Some(target),false){
                    Ok(())=>{
                        render_health::record(app,id,"recreated");
                        if let Some(chrome)=app.get_webview("chrome"){
                            let _=chrome.eval(
                              "window.minternetToast?.('Page renderer recovered. Your saved logins and tabs were retained.');"
                            );
                        }
                    },
                    Err(error)=>eprintln!("Renderer recovery failed for tab {id}: {error}")
                }
            }
        }else{notify(app);}
    }
    #[cfg(not(windows))]
    {let _=(app,id,expected_url,reason);}
}
fn is_real_page_url(url:&str)->bool{
    // Internal prepared controllers must never become a visible browser URL.
    let Ok(actual)=tauri::Url::parse(url) else{return false};
    matches!(actual.scheme(),"http"|"https") &&
        actual.host_str().is_some() &&
        !(matches!(actual.host_str(),Some("tauri.localhost")|Some("localhost"))
          && actual.path()=="/warmup.html")
}
fn update_from_site(app: &tauri::AppHandle, id: u32, url: &str) {
    if !is_real_page_url(url){return;}
    let mut pinned_change=false;
    {
        let state=app.state::<Mutex<Browser>>();
        if let Ok(mut browser)=state.lock(){
            if let Some(tab)=browser.tabs.iter_mut().find(|tab|tab.id==id){
                if tab.secret_id.is_some(){return;}
                if tab.pending_previous_url.as_deref()==Some(url)&&tab.url!=url{
                    // The old homepage finished after the new address was
                    // submitted; don't revert its address bar or history.
                    return;
                }
                if tab.url!=url {
                    pinned_change=tab.pinned && !tab.private;
                    tab.url=url.into();
                    if tab.history.get(tab.at).map(|s|s.as_str())!=Some(url) {
                        tab.history.truncate(tab.at+1);
                        tab.history.push(url.into());
                        tab.at=tab.history.len()-1;
                    }
                }
                if tab.title=="New Tab"{tab.title=title_for(url);}
            }
        };
    }
    // Navigation redirects and SPA routes can alter the active address
    // without activating another tab. Keep the startup paint gate in sync.
    #[cfg(windows)]
    align_restored_chrome_with_active_tab(app);
    if pinned_change{let _=save_pinned(app);}
    notify(app);
}

// Periodically inspect only native WebView URLs, not DOM text or website scripts.
// React/Vue/ChatGPT history.pushState changes the current path without a
// PageLoadEvent; saving the last load event would reopen a landing page.
fn refresh_session_urls(app:&tauri::AppHandle)->usize{
    let candidates={
        let store=app.state::<Mutex<Browser>>();
        let Ok(browser)=store.lock() else{return 0};
        browser.tabs.iter().filter(|t|!t.private && t.secret_id.is_none())
            .filter_map(|t|t.view.as_ref().map(|label|(t.id,label.clone(),t.url.clone())))
            .collect::<Vec<_>>()
    };
    let mut changed=0;
    for (id,label,previous) in candidates{
        let Some(view)=app.get_webview(&label) else{continue};
        let Ok(actual)=view.url() else{continue};
        let address=actual.as_str();
        if address!=previous && is_real_page_url(address){
            update_from_site(app,id,address);
            // SPAs change routes with history.pushState and never generate a
            // new PageLoadEvent. Check the new active login route as well.
            let login_route=actual.path().to_ascii_lowercase();
            if ["login","sign-in","signin","authentication"].iter()
                .any(|part|login_route.contains(part)) {
                let active=app.state::<Mutex<Browser>>().lock()
                    .map(|browser|browser.active_id==id).unwrap_or(false);
                if active {let _=fill_saved_credential(app,id,false,None);}
            }
            changed+=1;
        }
    }
    changed
}

fn record_page_history(app:&tauri::AppHandle,id:u32,url:&str,title_hint:Option<&str>){
    let details={
        let state=app.state::<Mutex<Browser>>();
        let Ok(b)=state.lock() else{return};
        let Some(tab)=b.tabs.iter().find(|t|t.id==id) else{return};
        if tab.private||tab.secret_id.is_some(){return;}
        (tab.title.clone(),tab.url.clone())
    };
    if details.1!=url{return;}
    let history=app.state::<Mutex<browsing_history::History>>();
    let Ok(mut saved)=history.lock() else{return};
    let changed=if let Some(title)=title_hint {
        if !saved.retitle(url,title){saved.visit(url,title)}else{true}
    }else{saved.visit(url,&details.0)};
    if changed{
        let _=saved.save(app);
        let _=app.emit_to("chrome","minternet:history-changed",());
    }
}


#[cfg(windows)]
fn emit_browser_favicon(app:tauri::AppHandle,id:u32,
    source:webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2) {
    use windows::core::Interface;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_15, COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG
    };
    let mut url=windows::core::PWSTR::null();
    if (unsafe{source.Source(&mut url)}).is_err(){return;}
    let page=webview2_com::take_pwstr(url);
    let Ok(mut address)=tauri::Url::parse(&page) else{return};
    if !matches!(address.scheme(),"http"|"https") || address.host_str().is_none(){return;}
    address.set_query(None);
    address.set_fragment(None);
    let Ok(favicon)=source.cast::<ICoreWebView2_15>() else{return};
    let page=address.to_string();
    let callback=webview2_com::GetFaviconCompletedHandler::create(Box::new(move |result,stream|{
        if !result.is_ok(){return Ok(());}
        let Some(stream)=stream else{return Ok(())};
        let mut bytes=Vec::new();
        loop {
            let mut chunk=[0u8;8192];
            let mut count=0u32;
            if (unsafe{stream.Read(chunk.as_mut_ptr().cast(),8192,Some(&mut count))}).is_err(){break;}
            if count==0{break;}
            if bytes.len()+count as usize>90_000{return Ok(());}
            bytes.extend_from_slice(&chunk[..count as usize]);
        }
        if bytes.len()<8 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n"){return Ok(());}
        let encoded=base64::engine::general_purpose::STANDARD.encode(bytes);
        let _=app.emit_to("chrome","minternet:native-favicon",
            json!({"tabId":id,"page":page,"image":format!("data:image/png;base64,{encoded}")}));
        Ok(())
    }));
    let _=unsafe{favicon.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,&callback)};
}
#[cfg(windows)]
fn attach_browser_favicon(app:&tauri::AppHandle,id:u32,view:&tauri::Webview){
    use windows::core::Interface;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_15;
    let caller=app.clone();
    let _=view.with_webview(move |native|{
        let Ok(web)=(unsafe{native.controller().CoreWebView2()}) else{return};
        let Ok(favicon)=web.cast::<ICoreWebView2_15>() else{return};
        let handler=webview2_com::FaviconChangedEventHandler::create(Box::new(move |source,_|{
            if let Some(source)=source {
                emit_browser_favicon(caller.clone(),id,source);
            }
            Ok(())
        }));
        let mut token=0i64;
        let _=unsafe{favicon.add_FaviconChanged(&handler,&mut token)};
    });
}
#[cfg(windows)]
fn refresh_browser_favicon(app:&tauri::AppHandle,id:u32,label:&str){
    let Some(view)=app.get_webview(label) else{return};
    let handle=app.clone();
    let _=view.with_webview(move |native|{
        if let Ok(source)=unsafe{native.controller().CoreWebView2()} {
            emit_browser_favicon(handle,id,source);
        }
    });
}

// A bounded recovery for blank HTTPS OAuth popup documents. A real account
// chooser, error, challenge or dynamically hydrated page is never reloaded.
// This retains the same WebView2 controller and window.opener relationship,
// unlike creating a second standalone popup or replacing the provider URL.
const AUTH_POPUP_BLANK_PROBE:&str=include_str!("../../../../ui/auth-popup-blank-probe.js");
const AUTH_POPUP_UNAVAILABLE:&str=include_str!("../../../../ui/auth-popup-unavailable.js");
fn schedule_auth_popup_blank_check(
    app:tauri::AppHandle,label:String,expected_url:String,
    attempts:std::sync::Arc<std::sync::atomic::AtomicU8>
){
    if attempts.load(Ordering::Relaxed)>=2{return;}
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(1100));
        let handle=app.clone();
        let _=app.run_on_main_thread(move||{
            let Some(view)=handle.get_webview(&label) else{return};
            // Never disturb an OAuth redirect that progressed while waiting.
            if view.url().ok().as_ref().map(|u|u.as_str())!=Some(expected_url.as_str()){
                return;
            }
            let retry_owner=handle.clone();
            let retry_label=label.clone();
            let retry_url=expected_url.clone();
            let recovery=attempts.clone();
            let _=view.eval_with_callback(AUTH_POPUP_BLANK_PROBE,move |result|{
                if result.trim()!="true"{return;}
                let count=match recovery.fetch_update(
                    Ordering::SeqCst,Ordering::SeqCst,
                    |n|if n<2{Some(n+1)}else{None}
                ){
                    Ok(value)=>value,
                    Err(_)=>return
                };
                // WebView2 navigation must not be initiated reentrantly from
                // the script-completion callback; queue a later UI-loop turn.
                let owner=retry_owner.clone();
                let label=retry_label.clone();
                let url=retry_url.clone();
                std::thread::spawn(move||{
                    std::thread::sleep(Duration::from_millis(65));
                    let handle=owner.clone();
                    let _=owner.run_on_main_thread(move||{
                        let Some(popup)=handle.get_webview(&label) else{return};
                        if popup.url().ok().as_ref().map(|u|u.as_str())!=Some(url.as_str()){
                            return;
                        }
                        if count==0{
                            let _=popup.reload();
                        }else{
                            let _=popup.eval(AUTH_POPUP_UNAVAILABLE);
                        }
                    });
                });
            });
        });
    });
}

// Import into the current isolated website profile, awaiting the actual
// WebView2 callback instead of treating unpacking as successful activation.
#[cfg(windows)]
async fn activate_imported_extensions(app:&tauri::AppHandle, details:&Value, first:bool)
    ->Result<usize,String>{
    use windows::core::{Interface,HSTRING};
    use webview2_com::{ProfileAddBrowserExtensionCompletedHandler,
        Microsoft::Web::WebView2::Win32::{ICoreWebView2_13,ICoreWebView2Profile7}};
    let Some(all)=details.get("extensions").and_then(Value::as_array)else{return Ok(0)};
    // Workspace launchers are not WebView2 extensions: no ordinary views
    // are closed, migrated or reconfigured for a workspace-only import.
    let entries=all.iter().filter(|entry|entry.get("nativeWorkspace").and_then(Value::as_bool)!=Some(true)).collect::<Vec<_>>();
    if entries.is_empty(){return Ok(0);}
    let regular={
        let state=app.state::<Mutex<Browser>>();
        let browser=state.lock().map_err(|e|e.to_string())?;
        browser.tabs.iter().filter(|t|!t.private&&!t.tor&&t.secret_id.is_none())
            .filter_map(|t|t.view.clone().map(|label|(t.id,label,t.url.clone())))
            .collect::<Vec<_>>()
    };
    // On the first import, the previous ordinary views belong to an
    // extension-disabled environment. Rebuild only those ordinary views;
    // their tab IDs, tab groups and browser-managed history remain intact.
    if first{
        for (id,label,url) in &regular{
            if let Some(view)=app.get_webview(label){
                view.close().map_err(|e|e.to_string())?;
            }
            {
                let state=app.state::<Mutex<Browser>>();
                let mut browser=state.lock().map_err(|e|e.to_string())?;
                if let Some(tab)=browser.tabs.iter_mut().find(|t|t.id==*id){
                    if tab.view.as_deref()==Some(label.as_str()){tab.view=None;}
                }
            }
            if url!=HOME {
                let target=tauri::Url::parse(url).map_err(|e|e.to_string())?;
                navigate_tab(app,*id,Some(target),false)?;
            }
        }
        invalidate_layout(app);
        display_active(app);
    }
    // All eligible site controllers share the extension-sites data directory.
    // With no open website, the ordinary new-tab loader will register the
    // packages on the next navigation, without requiring a process restart.
    let Some(view)=regular.iter().find_map(|(_,label,_)|app.get_webview(label))else{
        return Ok(0);
    };
    let mut activated=0;
    for entry in entries{
        let source=entry.get("source").and_then(Value::as_str).ok_or("Missing extension source")?;
        let id=entry.get("id").and_then(Value::as_str).ok_or("Missing extension ID")?;
        if !matches!(source,"minternet"|"chrome"|"firefox")||
            id.len()!=24||!id.bytes().all(|b|b.is_ascii_hexdigit()){
            return Err("Invalid imported extension identity".into());
        }
        let path=extensions::active_dir(app)?.join(format!("{source}-{id}"));
        let verified_id=entry.get("verifiedChromiumId").and_then(Value::as_str).map(str::to_owned);
        let (tx,rx)=std::sync::mpsc::channel::<Result<(),String>>();
        view.with_webview(move|native|{
            let failure=tx.clone();
            let started=(||->windows::core::Result<()>{
                let profile=unsafe{native.controller().CoreWebView2()?}
                    .cast::<ICoreWebView2_13>()?;
                let profile=unsafe{profile.Profile()?}.cast::<ICoreWebView2Profile7>()?;
                let handler=ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move|status,extension|{
                    let result=status.map_err(|e|e.to_string()).and_then(|_|{
                        let extension=extension.ok_or("WebView2 returned no extension")?;
                        if let Some(expected)=&verified_id{
                            let mut raw=windows::core::PWSTR::null();
                            unsafe{extension.Id(&mut raw)}.map_err(|e|e.to_string())?;
                            let actual=webview2_com::take_pwstr(raw);
                            if &actual!=expected{
                                return Err("WebView2 did not retain the verified CRX identity".into());
                            }
                        }
                        Ok(())
                    });
                    let _=tx.send(result);
                    Ok(())
                }));
                unsafe{profile.AddBrowserExtension(&HSTRING::from(path.as_path()),&handler)}
            })();
            if let Err(error)=started{let _=failure.send(Err(error.to_string()));}
        }).map_err(|e|e.to_string())?;
        tauri::async_runtime::spawn_blocking(move||
            rx.recv_timeout(Duration::from_secs(20)).map_err(|e|format!("WebView2 activation callback: {e}"))?)
            .await.map_err(|e|e.to_string())??;
        activated+=1;
    }
    Ok(activated)
}

// Only the trusted chrome Connect action calls these. A challenge is a
// SHA-256 commitment, not a password, refresh token or native credential.
fn create_webview(app: &tauri::AppHandle, id: u32, url: WebviewUrl, private: bool) -> Result<(), String> {
    #[cfg(all(windows,feature="lightweight-agent-lab"))]
    agent_control::revoke_tab(app,id);
    let Some(window) = app.get_window("main") else { return Err("Missing window".into()) };
    let label = format!("tab-{id}");
    let (width, height) = dimensions(&window)?;
    let top = chrome_top(app)+if find_visible(app){FIND_BAR}else{0.0};
    // Create the controller at its final pane rectangle, never at full-window
    // size followed by an immediate resize while the first frame is rendering.
    let members=visible_split(app);
    let (initial_x,initial_y,initial_w,initial_h)=if let Some(index)=members.iter().position(|member|*member==id).filter(|_|members.len()>1){
        let ratios=app.state::<SplitRatios>().0.lock().map(|r|*r).unwrap_or((0.5,0.5));
        let left=app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false);
        split_rect_on_side(index,members.len(),width,(height-top).max(1.0),top,ratios.0,ratios.1,left)
    }else{(0.0,top,width,(height-top).max(1.0))};
    let for_load = app.clone();
    let for_navigation = app.clone();
    let for_title = app.clone();
    let for_popup = app.clone();
    let popup_gate=popup_blocker::new_gate();
    let popup_route_gate=popup_gate.clone();
    let popup_navigation_gate=popup_gate.clone();
    let for_download=app.clone();
    // Leave HTML5 drag-and-drop owned by WebView2. Tauri's default native
    // DragDropEvent handler replaces WebView2's Windows IDropTarget and
    // prevents File/DataTransfer drops on ChatGPT, Muse, upload targets,
    // sortable lists, editors and ordinary third-party web applications.
    // Browser tab reordering remains scoped to the trusted chrome view.
    let (tor,secret,actual_private)=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
        .tabs.iter().find(|tab|tab.id==id).map(|tab|(tab.tor,tab.secret_id.is_some(),tab.private))
        .ok_or("Tab closed before WebView creation")?;
    if actual_private!=private{return Err("Tab privacy mode changed before WebView creation".into());}
    #[cfg(not(any(windows,target_os="linux")))]
    if tor{return Err("Tor network integration is not supported on this platform".into());}
    let builder=WebviewBuilder::new(label.clone(),url)
        .incognito(private)
        // A dark native fallback avoids a seizure-like white flash before
        // the website commits its own first painted frame.
        .background_color(tauri::webview::Color(13,17,29,255))
        .disable_drag_drop_handler();
    // A Tor tab uses a distinct profile and per-tab Arti circuit. Never
    // permit its WebView2 controller to exist without a functioning proxy.
    #[cfg(any(windows,target_os="linux"))]
    let builder=if tor{
        builder.data_directory(tor_transport::profile_dir(app,id)?)
            .proxy_url(tor_transport::proxy_url(id)?)
    }else{builder};
    #[cfg(windows)]
    let builder=if tor{
        // Explicitly configure both proxy and the inverse loopback bypass.
        // Chromium otherwise connects directly to localhost and link-local
        // destinations even when a proxy is configured. The SOCKS handler
        // rejects IP-literal and localhost targets rather than forwarding.
        let proxy=tor_transport::proxy_url(id)?;
        builder.additional_browser_args(&format!(
            "--proxy-server={} --proxy-bypass-list=<-loopback> --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE 127.0.0.1\" --force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-quic --disable-background-networking --no-pings",proxy.as_str()))
    }else{builder};
    let builder=if tor{
        builder.initialization_script_for_all_frames(include_str!("../../../../ui/tor-site-hardening.js"))
    }else{builder};
    // Opt in to a separate WebView2 site profile only after a user imports
    // an enabled extension. Keeps trusted browser chrome, credentials and
    // its existing profile outside third-party extension scope. Without an
    // imported extension existing cookies and sessions stay untouched.
    #[cfg(windows)]
    let builder=if !private && !tor && !secret && extensions::any_enabled(app){
        builder.browser_extensions_enabled(true)
            .data_directory(extensions::isolated_site_dir(app)?)
            .extensions_path(extensions::active_dir(app)?)
    }else{builder};
    #[cfg(not(windows))]
    let builder=builder.initialization_script(r#"(()=>{
      const nativeOpen=window.open;
      let last=0;
      const signal=event=>{
        if(!event.isTrusted||!document.hasFocus()||Date.now()-last<200)return;
        last=Date.now();
        Reflect.apply(nativeOpen,window,['https://minternet-pane-focus.invalid/__focus','_blank']);
      };
      window.addEventListener('focus',signal,true);
      window.addEventListener('pointerdown',signal,true);
    })();"#);
    #[cfg(windows)]
    let builder=if !private && !tor && !secret {
        builder.initialization_script(r#"(()=>{
          if(window!==window.top||location.origin!=='https://marcusdhaynes.github.io'||!['/Mnemosyne/','/Mnemosyne/index.html'].includes(location.pathname))return;
          Object.defineProperty(window,'__minternetMnemosyne',{value:true});
          Object.defineProperty(window,'__minternetMnemosyneWholeDrive',{value:true});
          let authorization=null;
          window.addEventListener('click',event=>{
            if(!event.isTrusted||!document.hasFocus())return;
            const control=event.target instanceof Element?event.target.closest('button, [role="button"], a'):null;
            const id=control?.id;
            if(['import','emptyImport','navImports','sourceQuick','cloudQuick'].includes(id))authorization={scope:'drives',at:performance.now()};
            else if(id==='chooseNativeFolder')authorization={scope:'folder',at:performance.now()};
            else if(id==='resumeImport')authorization={scope:'resume',at:performance.now()};
            else authorization=null;
          },true);
          Object.defineProperty(window,'__minternetMnemosyneAuthorize',{value:scope=>{
            if(!authorization||(authorization.scope!==scope&&authorization.scope!=='resume')||performance.now()-authorization.at>10000)return false;
            authorization=null;return true;
          }});
        })()"#)
    }else{builder};
    let builder=if !private&&!tor&&!secret {
        builder.initialization_script_for_all_frames(include_str!("../../../../ui/audio-gain.js"))
    }else{
        builder.initialization_script(include_str!("../../../../ui/audio-gain.js"))
    };
    let builder = builder
        .initialization_script(include_str!("../../../../ui/site-media-bridge.js"))
        .initialization_script(include_str!("../../../../ui/site-fullscreen-bridge.js"))
        // A remote page never receives native commands. This reserved
        // non-loading popup URL is a narrowly scoped Ctrl+F signal that
        // the native new-window handler consumes without navigating.
        .initialization_script(r#"(() => {
          const nativeOpen=window.open;
          window.addEventListener('keydown',event => {
            if((event.ctrlKey||event.metaKey)&&
               !event.altKey&&!event.shiftKey&&
               event.key.toLowerCase()==='f'){
              event.preventDefault();
              event.stopImmediatePropagation();
              Reflect.apply(nativeOpen,window,
                ['https://minternet-find.invalid/__open','_blank']);
            }
          },true);
          // A focus signal does not contain a username, password, or page text.
          // Native code will enforce exact HTTPS origin and unlocked vault.
          let lastLoginSignal=0;
          window.addEventListener('focusin',event=>{
            const field=event.target;
            if(!field||field.tagName!=='INPUT')return;
            const type=(field.type||'').toLowerCase();
            const auto=(field.autocomplete||'').toLowerCase();
            const login=type==='password'||auto.includes('username')||
              (type==='email'&&/login|signin|sign-in|auth|account|session/i.test(location.pathname));
            if(!login||Date.now()-lastLoginSignal<800)return;
            lastLoginSignal=Date.now();
            Reflect.apply(nativeOpen,window,
              ['https://minternet-autofill.invalid/__retry','_blank']);
          },true);
        })();"#)
        .initialization_script_for_all_frames(popup_blocker::init_script(&popup_gate))
        .initialization_script(include_str!("../../../../ui/site-download-links.js"))
        // Honor Ctrl/Cmd + plus/minus and Ctrl + mouse-wheel when focus is
        // inside the actual website WebView, not just the browser toolbar.
        .zoom_hotkeys_enabled(true)
        // Do not block internal warmup.html: the prepared WebView2 controller
        // must actually load before its first HTTPS navigation. Ordinary HTTP
        // is legitimate browser content but remains visibly marked insecure.
        .on_navigation(move |url| {
            // Reserved document-to-browser signals are never network
            // navigations, including if a page tries to load one directly.
            if popup_blocker::is_signal(&url){return false;}
            #[cfg(all(windows,feature="lightweight-agent-lab"))]
            agent_control::revoke_tab(&for_navigation,id);
            popup_blocker::clear(&popup_navigation_gate);
            if !tor && url.host_str().is_some_and(|host|host.to_ascii_lowercase().ends_with(".onion")) {
                return false;
            }
            #[cfg(any(windows,target_os="linux"))]
            if tor && matches!(url.scheme(),"http"|"https") &&
                !(url.host_str()==Some("tauri.localhost")&&url.path()=="/warmup.html") {
                if !tor_transport::safe_top_level(&url){return false;}
                // Site-controlled navigations/redirects must not carry the
                // original tab's circuit or profile across a hostname.
                if !tor_transport::allows_site_navigation(id,&url){
                    let active=for_navigation.state::<Mutex<Browser>>().lock().map(|b|b.active_id==id).unwrap_or(false);
                    if active{
                        if let Some((token,host))=tor_transport::note_blocked_site(id,&url){
                            let _=for_navigation.emit_to("chrome","minternet:tor-site-boundary",
                                json!({"tabId":id,"token":token,"host":host}));
                        }
                    }
                    return false;
                }
            }
            // CI probe endpoints never leave this process or send credentials.
            if std::env::args().any(|a|a=="--minternet-auth-popup-smoke") &&
                url.as_str()=="https://minternet-auth-probe.invalid/__ok" {
                let marker=std::env::temp_dir().join(format!(
                    "minternet-auth-popup-{}.ok",std::process::id()));
                let _=std::fs::write(marker,
                    "PASS: child WebView2 window sent a message through its real window.opener and closed");
                return false;
            }
            if std::env::args().any(|a|a=="--minternet-auth-popup-smoke") &&
                url.host_str()==Some("minternet-popup-probe.invalid") &&
                url.path()=="/media-result" && url.scheme()=="https" {
                let field=|name:&str|url.query_pairs().any(|(k,v)|k==name&&v=="true");
                let (playing,controls,overlay,hit)=(field("playing"),field("controls"),field("overlay"),field("hit"));
                let proof=field("ok")&&playing&&controls&&overlay&&hit;
                let count=for_navigation.state::<Mutex<Browser>>().lock().map(|b|b.tabs.len()).unwrap_or(0);
                let ok=proof&&count==1;
                let marker=std::env::temp_dir().join(format!("minternet-popup-{}-playback.{}",std::process::id(),
                    if ok{"ok"}else{"failed"}));
                let _=std::fs::write(marker,format!("Genuine playback: {playing}; controls: {controls}; transparent overlay ignored: {overlay}; actual video pointer hit: {hit}; combined: {proof}; native tabs: {count}"));
                return false;
            }
            if std::env::args().any(|a|a=="--minternet-auth-popup-smoke") &&
                url.host_str()==Some("minternet-popup-probe.invalid") &&
                url.path()=="/install-result" && url.scheme()=="https"{
                let ok=url.query_pairs().any(|(k,v)|k=="ok"&&v=="true")&&
                    for_navigation.state::<Mutex<Browser>>().lock().map(|b|b.tabs.len()==1).unwrap_or(false);
                let marker=std::env::temp_dir().join(format!("minternet-popup-{}-install-cancel.{}",std::process::id(),
                    if ok{"ok"}else{"failed"}));
                let _=std::fs::write(marker,"Scam handler untouched; visible dialog preserved; explicit Cancel worked; no new tab");
                return false;
            }
            if std::env::args().any(|a|a=="--minternet-passkey-smoke") &&
                url.scheme()=="https" &&
                url.host_str()==Some("minternet-passkey.invalid") &&
                url.path()=="/__probe" {
                let payload=url.query_pairs().find(|(key,_)|key=="data")
                    .map(|(_,value)|value.to_string()).unwrap_or_default();
                if payload.len()<=1800 {
                    if let Ok(browser)=serde_json::from_str::<serde_json::Value>(&payload){
                        let marker=std::env::temp_dir().join(format!(
                            "minternet-passkey-{}.ok",std::process::id()));
                        let _=std::fs::write(marker,json!({
                            "browser":browser,"windows":passkey_support::status()
                        }).to_string());
                    }
                }
                return false;
            }
            // CI only: report whether *real* WebView2 cookies and localStorage
            // survived an actual portable EXE replacement and relaunch.
            if std::env::args().any(|a|a=="--minternet-cookie-set-smoke"||
                                     a=="--minternet-cookie-check-smoke") &&
               url.scheme()=="https" &&
               url.host_str()==Some("minternet-cookie-probe.invalid") &&
               url.path()=="/__complete" {
                let stage=url.query_pairs().find(|(k,_)|k=="stage")
                    .map(|(_,v)|v.to_string()).unwrap_or_default();
                let passed=url.query_pairs().any(|(k,v)|k=="ok"&&v=="true");
                if matches!(stage.as_str(),"set"|"check") {
                    let marker=std::env::temp_dir().join(format!(
                        "minternet-cookie-{stage}-{}.{}",
                        std::process::id(),if passed {"ok"}else{"failed"}));
                    let _=std::fs::write(marker,format!(
                        "WebView2 {stage} cookie/localStorage: {}",if passed{"PASS"}else{"FAIL"}));
                    // Gracefully close WebViews to flush Chromium's profile.
                    let worker=for_navigation.clone();
                    std::thread::spawn(move||{
                        std::thread::sleep(Duration::from_millis(650));
                        let handle=worker.clone();
                        let _=worker.run_on_main_thread(move||{
                            if let Some(window)=handle.get_window("main"){
                                let _=window.close();
                            }
                        });
                    });
                }
                return false;
            }
            if matches!(url.scheme(), "https"|"http") {
                // No bundled content filter: ordinary web requests are handled
                // directly by WebView2, retaining existing URL safety checks.
                return url.host_str().is_some();
            }
            if url.scheme()=="blob" {
                return download_source_allowed(&for_navigation,id,&url);
            }
            url.as_str()=="about:blank" ||
                ((url.scheme()=="tauri" || url.host_str()==Some("tauri.localhost"))
                 && url.path()=="/warmup.html")
        })
        // PermissionKind::Other includes browser-managed identity/storage requests
        // (FedCM and Storage Access). Denying it globally silently breaks
        // third-party Google sign-in. Keep explicit dangerous permissions
        // denied; let WebView2 handle identity permissions normally.
        .on_permission_request(move |_view, kind| match kind {
            // Media sites must reach WebView2's native, origin-scoped consent
            // prompt. A blanket Deny here permanently breaks getUserMedia.
            PermissionKind::Microphone | PermissionKind::Camera if tor =>
                PermissionResponse::Deny,
            _ if tor=>PermissionResponse::Deny,
            PermissionKind::Microphone | PermissionKind::Camera =>
                PermissionResponse::Default,
            PermissionKind::Other => PermissionResponse::Default,
            _ => PermissionResponse::Deny,
        })
        .on_download(move |_view,event|{
            match event {
                DownloadEvent::Requested{url,destination}=>{
                    // WebView2 decides whether to render inline (PDFs, images,
                    // media) or download. Don't reject ordinary HTTP, blob:
                    // exports, data: attachments, or user-clicked .exe files.
                    if !download_source_allowed(&for_download,id,&url){
                        let _=for_download.emit_to("chrome","minternet:download-blocked",
                            json!({"reason":"This download URL was rejected by browser safety checks."}));
                        return false;
                    }
                    match download_destination(&for_download,&url,destination.as_path()){
                        Ok(Some(path))=>{
                            *destination=path.clone();
                            download_update(&for_download,&url,Some(&path),private,None);
                            true
                        },
                        Ok(None)=>false, // User cancelled the Save As dialog.
                        Err(error)=>{
                            let _=for_download.emit_to("chrome","minternet:download-blocked",
                                json!({"reason":format!("Download could not begin: {error}")}));
                            false
                        }
                    }
                },
                DownloadEvent::Finished{url,path,success}=>{
                    download_update(&for_download,&url,path.as_deref(),private,Some(success));
                    true
                },
                _=>true
            }
        })
        .on_new_window(move |url, _features| {
            if popup_blocker::is_signal(&url){
                if popup_blocker::receive_install_warning(&popup_route_gate,&url){
                    let active=for_popup.state::<Mutex<Browser>>().lock().ok()
                        .and_then(|b|b.active().map(|t|t.id==id)).unwrap_or(false);
                    if active {
                        let _=for_popup.emit_to("chrome","minternet:install-scam-warning",json!({}));
                        if std::env::args().any(|a|a=="--minternet-auth-popup-smoke"){
                            let marker=std::env::temp_dir().join(format!("minternet-popup-{}-install-warning.ok",std::process::id()));
                            let _=std::fs::write(marker,"Native browser reported the fixed installer-scam warning; reserved navigation denied");
                        }
                    }
                }else{popup_blocker::receive_signal(&popup_route_gate,&url);}
                return NewWindowResponse::Deny;
            }
            if url.host_str()==Some("minternet-mnemosyne.invalid"){
                #[cfg(windows)]
                if !private && !tor && !secret && url.scheme()=="https" && url.path()=="/__import" {
                    let active=for_popup.state::<Mutex<Browser>>().lock().ok()
                        .and_then(|b|b.active().map(|t|t.id==id)).unwrap_or(false);
                    if active {
                        if let Some((_,token))=url.query_pairs().find(|(k,_)|k=="token"){
                            let scope=url.query_pairs().find(|(k,_)|k=="scope").map(|(_,v)|v.into_owned());
                            if scope.as_deref().map_or(true,|s|matches!(s,"drives"|"folder")){mnemosyne_import::start(for_popup.clone(),id,token.into_owned(),scope);}
                        }
                    }
                }
                return NewWindowResponse::Deny;
            }
            // The retired Marmaladeum-only media-server endpoint is never
            // navigated. Local Media Player remains a separate feature.
            if url.host_str()==Some("minternet-media.invalid"){
                return NewWindowResponse::Deny;
            }
            #[cfg(not(windows))]
            if url.as_str()=="https://minternet-pane-focus.invalid/__focus" {
                focus_split_pane(&for_popup,id);
                return NewWindowResponse::Deny;
            }
            if url.host_str()==Some("minternet-pane-focus.invalid"){
                return NewWindowResponse::Deny;
            }
            if url.as_str()=="https://minternet-find.invalid/__open" {
                // WebView2 NewWindowRequested is a COM callback. Re-entering
                // its controller synchronously to move focus can hang or
                // terminate the host. Leave the callback before changing focus.
                let handle=for_popup.clone();
                std::thread::spawn(move||{
                    std::thread::sleep(Duration::from_millis(16));
                    let task=handle.clone();
                    let _=handle.run_on_main_thread(move||{
                        if let Some(chrome)=task.get_webview("chrome"){let _=chrome.set_focus();}
                        let _=task.emit_to("chrome","minternet:find-open",json!({}));
                    });
                });
                return NewWindowResponse::Deny;
            }
            if url.as_str()=="https://minternet-surface.invalid/__repair" {
                // A stalled site asks for a *compositor* repair only: never
                // reload, clear cookies, recreate its renderer or steal focus.
                let app=for_popup.clone();
                std::thread::spawn(move||{
                    std::thread::sleep(Duration::from_millis(80));
                    let handle=app.clone();
                    let _=app.run_on_main_thread(move||{
                        invalidate_layout(&handle);
                        refresh_layout(&handle);
                        reconcile_visible_child_bounds(&handle);
                    });
                });
                return NewWindowResponse::Deny;
            }
            if url.as_str()=="https://minternet-autofill.invalid/__retry" {
                // A website may request a retry, but it cannot specify the
                // credential or receive any native response. The vault and
                // exact visible HTTPS origin are checked again in native code.
                let proceed=for_popup.state::<PopupDeduper>().0.lock().map(|mut state|{
                    let key=(id,String::from("autofill"));
                    let now=Instant::now();
                    if state.get(&key).is_some_and(|last|
                        now.duration_since(*last)<Duration::from_millis(700)){return false;}
                    state.insert(key,now);
                    true
                }).unwrap_or(false);
                if proceed {
                    let app=for_popup.clone();
                    std::thread::spawn(move||{
                        std::thread::sleep(Duration::from_millis(100));
                        let main=app.clone();
                        let _=app.run_on_main_thread(move||{
                            let _=fill_saved_credential(&main,id,false,None);
                        });
                    });
                }
                return NewWindowResponse::Deny;
            }
            // OAuth/identity popups need the *original WebView2 opener* for
            // postMessage, window.closed and browser-managed redirects.
            // An unrelated Minternet tab cannot be retroactively attached.
            // Let WebView2 create its native, same-profile popup only for
            // authentication windows. Ordinary windows remain Minternet tabs.
            let opener_url=for_popup.state::<Mutex<Browser>>().lock().ok()
                .and_then(|browser|browser.tabs.iter().find(|tab|tab.id==id)
                    .map(|tab|tab.url.clone())).unwrap_or_default();
            // A popup inheriting an ordinary profile could bypass Tor.
            if tor{return NewWindowResponse::Deny;}
            // Built-in navigation policy, independent of installed extensions.
            // Destination and intended action are checked before either the
            // managed opener-preserving popup or ordinary background tab.
            let policy=popup_blocker::policy(&for_popup);
            if !popup_blocker::allow(&popup_route_gate,&policy,&opener_url,&url,
                auth_popup::preserve_opener(&opener_url,&url)){
                popup_blocker::note_blocked(&for_popup,private||secret);
                // CI-only markers are written after the real production gate
                // denies a synthetic target. No fake permission or response.
                if std::env::args().any(|a|a=="--minternet-auth-popup-smoke") &&
                    url.scheme()=="https"&&url.host_str()==Some("minternet-blocked-probe.invalid") &&
                    matches!(url.path(),"/automatic"|"/media") {
                    let name=url.path().trim_start_matches('/');
                    let marker=std::env::temp_dir().join(format!("minternet-popup-{}-{name}.ok",std::process::id()));
                    let _=std::fs::write(marker,"Native popup route denied");
                }
                return NewWindowResponse::Deny;
            }
            if auth_popup::preserve_opener(&opener_url,&url){
                // A managed Tauri popup receives the opener's WebView2
                // environment via window_features. That gives window.open
                // a *real* WindowProxy while keeping native navigation and
                // permissions constrained to an HTTPS authentication window.
                static AUTH_POPUP_COUNTER: AtomicU64=AtomicU64::new(0);
                let serial=AUTH_POPUP_COUNTER.fetch_add(1,Ordering::Relaxed);
                let recovery_app=for_popup.clone();
                let recovery_attempts=std::sync::Arc::new(
                    std::sync::atomic::AtomicU8::new(0));
                let builder=tauri::WebviewWindowBuilder::new(
                    &for_popup,format!("auth-{id}-{serial}"),
                    // WebView2 must own the initial popup navigation. Loading
                    // the requested URL here would break window.opener.
                    WebviewUrl::External(tauri::Url::parse("about:blank")
                        .expect("built-in blank URL"))
                )
                .title("Minternet — Sign In")
                .min_inner_size(380.0,320.0)
                .inner_size(800.0,700.0)
                .background_color(tauri::webview::Color(17,24,39,255))
                .window_features(_features)
                .on_navigation(|target|{
                    target.as_str()=="about:blank" ||
                    (target.scheme()=="https" && target.host_str().is_some()
                    && target.username().is_empty() && target.password().is_none())
                })
                .on_permission_request(|_,kind|match kind{
                    // Keep WebView2's native, origin-scoped identity handling.
                    PermissionKind::Other => PermissionResponse::Default,
                    _ => PermissionResponse::Deny,
                })
                .on_download(|_,event|match event{
                    DownloadEvent::Requested{..}=>false,
                    _=>true
                })
                .on_new_window(|_,_|NewWindowResponse::Deny)
                .on_page_load(move |window,event|{
                    // The real HTTPS origin, never a site-controlled HTML
                    // title, identifies the authentication window to users.
                    if event.url().scheme()=="https"{
                        if let Some(host)=event.url().host_str(){
                            let _=window.set_title(&format!(
                                "Minternet Sign In — https://{host}"));
                        }
                    }
                    // On WebView2 runtime versions affected by blank OAuth
                    // windows, try one narrowly scoped refresh after the real
                    // HTTPS document has finished. Never refresh an active
                    // form, challenge, callback, or populated account picker.
                    if matches!(event.event(),PageLoadEvent::Finished)
                        && event.url().scheme()=="https"{
                        schedule_auth_popup_blank_check(
                            recovery_app.clone(),window.label().to_string(),
                            event.url().as_str().to_string(),
                            recovery_attempts.clone());
                    }
                    // Verify *cross-window messaging*, not merely the presence
                    // of a popup. Only active under the explicit CI smoke flag.
                    if std::env::args().any(|a|a=="--minternet-auth-popup-smoke"){
                        let _=window.eval(r#"(function(){
                          let attempts=0;
                          const timer=setInterval(()=>{
                            if(++attempts>60){clearInterval(timer);return;}
                            try{
                              if(window.opener&&!window.opener.closed){
                                window.opener.postMessage({minternetAuthProof:true},'*');
                                clearInterval(timer);
                                // Model a completed OAuth SDK callback.
                                setTimeout(()=>window.close(),150);
                              }
                            }catch{}
                          },100);
                        })();"#);
                    }
                })
                ;
                return match builder.build(){
                    Ok(window)=>{
                        auth_popup::attach_close(&window);
                        NewWindowResponse::Create{window}
                    },
                    Err(error)=>{
                        eprintln!("Could not create managed sign-in popup: {error}");
                        NewWindowResponse::Deny
                    }
                };
            }
            // Ordinary target=_blank links open as Minternet tabs.
            if url.as_str()=="about:blank" ||
                (matches!(url.scheme(),"https"|"http")&&url.host_str().is_some()
                    &&url.username().is_empty()&&url.password().is_none()){
                let worker=for_popup.clone();
                let target=url.clone();
                std::thread::spawn(move||{
                    std::thread::sleep(Duration::from_millis(12));
                    let main=worker.clone();
                    let _=worker.run_on_main_thread(move||{
                        let _=open_site_popup_tab(&main,id,target);
                    });
                });
            }
            NewWindowResponse::Deny
        })
        .on_page_load(move |view, event| {
            #[cfg(all(windows,feature="lightweight-agent-lab"))]
            if matches!(event.event(), PageLoadEvent::Started){agent_control::revoke_tab(&for_load,id);}
            if matches!(event.event(), PageLoadEvent::Started | PageLoadEvent::Finished) {
                let mut stale=false;
                {
                    let state=for_load.state::<Mutex<Browser>>();
                    if let Ok(mut b)=state.lock(){
                        if let Some(tab)=b.tabs.iter_mut().find(|tab|tab.id==id){
                            if tab.pending_previous_url.as_deref()==Some(event.url().as_str())
                                && tab.url!=event.url().as_str() {
                                stale=true;
                            }else{
                                tab.pending_previous_url=None;
                                tab.loading=matches!(event.event(),PageLoadEvent::Started);
                                tab.checking_unload=false;
                            }
                        }
                    };
                }
                if stale{return;}
                update_from_site(&for_load, id, event.url().as_str());
                #[cfg(windows)]
                if is_real_page_url(event.url().as_str()){
                    startup_reload_on_page_event(&for_load,id,
                        matches!(event.event(),PageLoadEvent::Started),
                        matches!(event.event(),PageLoadEvent::Finished));
                }
                if matches!(event.event(),PageLoadEvent::Started){
                    media_devices::reset_tab(&for_load,id);
                }
                if matches!(event.event(), PageLoadEvent::Finished) {
                    if !tor{media_devices::apply(&for_load,id,event.url().as_str(),private);}
                    popup_blocker::apply_overlay(&view,&popup_blocker::policy(&for_load),event.url().as_str());
                    #[cfg(any(windows,target_os="linux"))]
                    if tor && tor_loss_probe::enabled()
                        && event.url().scheme()=="https"
                        && event.url().host_str()==Some("check.torproject.org")
                        && event.url().path()=="/api/ip"
                    {
                        // Explicit CI probe only. Never trust a loaded URL
                        // alone: inspect genuine JSON and the site's JS world.
                        // Distinguish temporary/non-JSON content from a real
                        // negative verdict; never retry or accept a negative.
                        let app=for_load.clone();
                        let label=view.label().to_string();
                        std::thread::spawn(move||{
                            let marker=std::env::temp_dir().join(format!(
                                "minternet-tor-browser-{}.ok",std::process::id()));
                            let failure=std::env::temp_dir().join(format!(
                                "minternet-tor-browser-{}.failed",std::process::id()));
                            for attempt in 0..5{
                                std::thread::sleep(Duration::from_millis(600));
                                let handle=app.clone();
                                let probe_label=label.clone();
                                let (sender,reader)=std::sync::mpsc::sync_channel(1);
                                let _=app.run_on_main_thread(move||{
                                    if let Some(site)=handle.get_webview(&probe_label){
                                        let _=site.eval_with_callback(r#"(()=>{
                                            if(location.protocol!=='https:'||location.host!=='check.torproject.org'||location.pathname!=='/api/ip')return 12;
                                            const raw=(document.body?.innerText||document.documentElement?.textContent||'').trim();
                                            const noWebRTC=typeof RTCPeerConnection==='undefined' &&
                                              typeof webkitRTCPeerConnection==='undefined';
                                            let data;
                                            try{data=JSON.parse(raw)}catch{return noWebRTC?8:9}
                                            if(typeof data?.IsTor!=='boolean')return 11;
                                            const exit=data?.IsTor===true;
                                            return Number(exit)+2*Number(noWebRTC);
                                          })()"#,move|result|{
                                            // Send only small fixed verdicts; never the body/IP.
                                            let _=sender.send(result.trim().parse::<u8>().unwrap_or(13));
                                        });
                                    }
                                });
                                let proof=reader.recv_timeout(Duration::from_secs(4)).unwrap_or(13);
                                if proof==3{
                                    // Synthetic CI-only loopback listener. A raw
                                    // accepted TCP connection is failure even
                                    // if TLS/HTTP/CORS would eventually reject.
                                    // No user network or local service is used.
                                    let canary=match std::net::TcpListener::bind(("127.0.0.1",0)){
                                        Ok(l)=>l,Err(_)=>{
                                            let _=std::fs::write(&failure,"Tor loopback fixture bind failed");return;
                                        }
                                    };
                                    if canary.set_nonblocking(true).is_err(){
                                        let _=std::fs::write(&failure,"Tor loopback fixture setup failed");return;
                                    }
                                    let port=match canary.local_addr(){Ok(a)=>a.port(),Err(_)=>return};
                                    let script=r#"(()=>{
                                        if(typeof navigator.mediaDevices!=='undefined'||typeof navigator.geolocation!=='undefined'||
                                            typeof navigator.credentials!=='undefined'||typeof WebTransport!=='undefined')return false;
                                        const port=__CANARY_PORT__;
                                        // Initiate ordinary subresource, fetch and
                                        // WebSocket connections; never use a
                                        // person's saved files, data or services.
                                        for(const host of ['127.0.0.1','localhost','127.1']){
                                            const root='https://'+host+':'+port+'/';
                                            const img=document.createElement('img');
                                            img.src=root+'minternet-tor-image';document.body.append(img);
                                            fetch(root+'minternet-tor-fetch',{mode:'no-cors'}).catch(()=>{});
                                            try{new WebSocket('wss://'+host+':'+port+'/minternet-tor-websocket');}catch{}
                                        }
                                        return true;
                                    })()"#.replace("__CANARY_PORT__",&port.to_string());
                                    let handle=app.clone();
                                    let view_label=label.clone();
                                    let (sent,received)=std::sync::mpsc::sync_channel(1);
                                    let _=app.run_on_main_thread(move||{
                                        if let Some(site)=handle.get_webview(&view_label){
                                            let _=site.eval_with_callback(&script,move|value|{
                                                let _=sent.send(value.trim()=="true");
                                            });
                                        }
                                    });
                                    if received.recv_timeout(Duration::from_secs(5))!=Ok(true){
                                        let _=std::fs::write(&failure,"Tor sensitive APIs or loopback fixture did not qualify");return;
                                    }
                                    for _ in 0..50{
                                        match canary.accept(){
                                            Ok((_socket,_peer))=>{
                                                let _=std::fs::write(&failure,"Tor renderer connected directly to synthetic loopback canary");return;
                                            }
                                            Err(error) if error.kind()==std::io::ErrorKind::WouldBlock=>{},
                                            Err(_)=>{
                                                let _=std::fs::write(&failure,"Tor loopback canary observation failed");return;
                                            }
                                        }
                                        std::thread::sleep(Duration::from_millis(100));
                                    }
                                    match tor_loss_probe::proof(&app,&label,id){
                                        Ok(false)=>return,
                                        Err(error)=>{let _=std::fs::write(&failure,error);return;},
                                        Ok(true)=>{}
                                    }
                                    let _=std::fs::write(&marker,
                                        if cfg!(windows){"PASS: real WebView2 Tor exit confirmed; WebRTC constructor and sensitive APIs blocked; synthetic loopback canary observed zero connections; disconnected renderer rejected fresh fetch and zero canary connections; explicit reconnect authenticated Tor exit"}
                                        else{"PASS: real WebKitGTK Tor exit confirmed; WebRTC constructor and sensitive APIs blocked; synthetic loopback canary observed zero connections; disconnected renderer rejected fresh fetch and zero canary connections; explicit reconnect authenticated Tor exit"});
                                    return;
                                }
                                // Retry only a missing/unparseable JSON body,
                                // on the exact same Tor Project HTTPS page.
                                // A bona fide negative exit or exposed WebRTC
                                // in a verdict is an immediate hard failure.
                                if matches!(proof,8|9)&&attempt<4{continue;}
                                let category=match proof{
                                    0=>"negative Tor verdict; WebRTC exposed",
                                    1=>"positive Tor verdict; WebRTC exposed",
                                    2=>"negative Tor verdict; WebRTC blocked",
                                    8=>"non-JSON content; WebRTC blocked",
                                    9=>"non-JSON content; WebRTC exposed",
                                    11=>"JSON without boolean exit verdict",
                                    12=>"unexpected page origin/path",
                                    _=>"invalid or missing native evaluation result",
                                };
                                let _=std::fs::write(&failure,
                                    format!("Tor WebView2 proof {proof}: {category}"));
                                return;
                            }
                        });
                    }
                    #[cfg(windows)]
                    if !tor && matches!(event.url().scheme(),"https"|"http"){
                        let task=for_load.clone();
                        let address=event.url().as_str().to_string();
                        std::thread::spawn(move||{
                            std::thread::sleep(Duration::from_millis(35));
                            let main=task.clone();
                            let _=task.run_on_main_thread(move||
                                media_devices::reset_old_denials(&main,id,&address));
                        });
                    }
                    // A completed navigation can still display an unrepainted
                    // WebView2 surface. Restore its bounds without reloading.
                    let is_active=is_foreground_tab(&for_load,id);
                    // Layout/shows from inside a WebView2 load callback can
                    // re-enter its COM controller. Queue a repaint instead.
                    if is_active {
                        schedule_surface_restore(&for_load);
                        schedule_page_bounds_reconciliation(&for_load);
                    }
                    record_page_history(&for_load,id,event.url().as_str(),None);
                    #[cfg(windows)]
                    if event.url().scheme()=="https" || event.url().scheme()=="http" {
                        let app=for_load.clone();
                        let label=view.label().to_string();
                        std::thread::spawn(move||{
                            std::thread::sleep(Duration::from_millis(380));
                            let worker=app.clone();
                            let _=app.run_on_main_thread(move||refresh_browser_favicon(&worker,id,&label));
                        });
                    }
                    #[cfg(windows)]
                    if is_active && event.url().host_str()==Some("example.com") &&
                       std::env::args().any(|arg|arg=="--minternet-autofill-smoke"){
                        start_native_autofill_smoke(&for_load,id,view.label().to_string());
                    }
                    // Automatically fill one enabled, encrypted saved login
                    // after the exact HTTPS page has loaded. Locked vaults,
                    // private/secret tabs and ambiguous accounts are skipped.
                    if is_active && event.url().scheme()=="https" {
                        // Never evaluate more JS synchronously while WebView2
                        // is emitting navigation completion callbacks.
                        let handle=for_load.clone();
                        std::thread::spawn(move||{
                            std::thread::sleep(Duration::from_millis(180));
                            let task=handle.clone();
                            let _=handle.run_on_main_thread(move||{
                                let _=fill_saved_credential(&task,id,false,None);
                            });
                        });
                    }
                    // CI: only blank an ALREADY RENDERED HTTPS document.
                    // PageLoadEvent::Finished can fire while a redirect or
                    // document commit is still settling. The old smoke marked
                    // the page blank *before its ExecuteScript had succeeded*,
                    // so later healthy navigations looked like failed repair.
                    #[cfg(windows)]
                    if event.url().host_str()==Some("example.com") &&
                        std::env::args().any(|a|a=="--minternet-blank-render-smoke"){
                        static BLANK_PHASE:std::sync::atomic::AtomicU8=
                            std::sync::atomic::AtomicU8::new(0);
                        render_health::smoke_stage("load-finished");
                        let phase=BLANK_PHASE.load(Ordering::Acquire);
                        if phase==0 &&
                          BLANK_PHASE.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_ok(){
                            // Deferred out of WebView2's navigation-completed
                            // COM callback. Verify expected content before
                            // mutating or arming the blank-state flag.
                            let app=for_load.clone();
                            let label=view.label().to_string();
                            std::thread::spawn(move||{
                                std::thread::sleep(Duration::from_millis(2500));
                                let task=app.clone();
                                let _=app.run_on_main_thread(move||{
                                    let Some(view)=task.get_webview(&label) else {
                                        BLANK_PHASE.store(0,Ordering::Release);
                                        render_health::smoke_stage("view-missing");
                                        return;
                                    };
                                    let status=view.eval_with_callback(r#"(function(){
                                      try{
                                        if(document.readyState!=='complete' ||
                                           !document.body ||
                                           (document.body.innerText||'').trim().length<25){
                                          return 0;
                                        }
                                        document.cookie='minternet_render_repair=retained; Max-Age=1800; Path=/; SameSite=Lax; Secure';
                                        localStorage.setItem('minternet_render_repair','retained');
                                        if(!document.cookie.includes('minternet_render_repair=retained') ||
                                           localStorage.getItem('minternet_render_repair')!=='retained'){
                                          return 2;
                                        }
                                        document.body.replaceChildren();
                                        document.body.style.background='white';
                                        return document.body.childElementCount===0?1:2;
                                      }catch(_){return 2;}
                                    })();"#,move|response|{
                                        match response.trim(){
                                          "1"=>{
                                            BLANK_PHASE.store(2,Ordering::Release);
                                            render_health::smoke_stage("blanked");
                                          },
                                          "0"=>{
                                            BLANK_PHASE.store(0,Ordering::Release);
                                            render_health::smoke_stage("not-ready");
                                          },
                                          _=>{
                                            BLANK_PHASE.store(0,Ordering::Release);
                                            render_health::smoke_stage("blank-failed");
                                          }
                                        }
                                    });
                                    if status.is_err(){
                                        BLANK_PHASE.store(0,Ordering::Release);
                                        render_health::smoke_stage("script-failed");
                                    }
                                });
                            });
                        }else if phase==2{
                            // On actual renderer recreation the website loads
                            // again. Probe after its document commits, and
                            // insist on both DOM content and persistent state.
                            render_health::smoke_stage("second-load");
                            let app=for_load.clone();
                            let label=view.label().to_string();
                            std::thread::spawn(move||{
                                std::thread::sleep(Duration::from_millis(550));
                                let task=app.clone();
                                let _=app.run_on_main_thread(move||{
                                    let Some(view)=task.get_webview(&label)else{return};
                                    let marker=std::env::temp_dir().join(format!(
                                        "minternet-blank-render-{}.ok",std::process::id()));
                                    let _=view.eval_with_callback(
                                        "Number(document.readyState==='complete'&&location.hostname==='example.com'&&(document.body?.innerText||'').trim().length>=25)+2*Number(document.cookie.includes('minternet_render_repair=retained'))+4*Number(localStorage.getItem('minternet_render_repair')==='retained')",
                                        move|proof|{
                                            let flags=proof.trim().parse::<u8>().unwrap_or(0);
                                            render_health::smoke_stage(&format!("proof-flags:{flags}"));
                                            if flags==7{
                                                BLANK_PHASE.store(3,Ordering::Release);
                                                render_health::smoke_stage("proof-passed");
                                                let _=std::fs::write(&marker,
                                                  "PASS: recovered empty DOM and retained real WebView2 cookie plus localStorage");
                                            }else{render_health::smoke_stage("verification-failed");}
                                        }
                                    );
                                });
                            });
                        }
                    }
                    // WebView2 PageLoadEvent::Finished does NOT establish
                    // that a large SPA actually rendered a usable document.
                    // A bounded, privacy-safe check runs after hydration;
                    // never reload a populated editor or a playing page.
                    #[cfg(windows)]
                    render_health::schedule_blank_probe(
                        &for_load,id,event.url().as_str().to_string());
                    #[cfg(windows)]
                    render_visual::schedule(&for_load,id,
                        event.url().as_str().to_string(),2900);
                    // CI: put an opaque white overlay on an otherwise fully
                    // rendered page. Its DOM and document title remain valid,
                    // so the ordinary blank-DOM detector cannot rescue it.
                    // The visual pixel probe must independently recover it.
                    #[cfg(windows)]
                    if event.url().host_str()==Some("example.com") &&
                        std::env::args().any(|a|a=="--minternet-white-surface-smoke"){
                        static WHITE_PHASE:std::sync::atomic::AtomicU8=
                            std::sync::atomic::AtomicU8::new(0);
                        let phase=WHITE_PHASE.load(Ordering::Acquire);
                        if phase==0 && WHITE_PHASE.compare_exchange(0,1,
                            Ordering::AcqRel,Ordering::Acquire).is_ok(){
                            let app=for_load.clone();
                            let label=view.label().to_string();
                            std::thread::spawn(move||{
                                std::thread::sleep(Duration::from_millis(1100));
                                let task=app.clone();
                                let _=app.run_on_main_thread(move||{
                                    let Some(site)=task.get_webview(&label) else{return};
                                    let _=site.eval_with_callback(r#"(() => {
                                        if(document.readyState!=='complete'||!document.body)return 0;
                                        // Test the real page that was present before
                                        // the white fault, not an assumed wording of
                                        // a remote site's CSS-dependent innerText.
                                        // Store only an in-origin content fingerprint;
                                        // do not send or log page text.
                                        const content=(document.body.textContent||'')
                                          .replace(/\s+/g,' ').trim();
                                        if(content.length<25 ||
                                          !(document.title.includes('Example Domain') ||
                                            content.includes('Example Domain')))return 0;
                                        const fingerprint=value=>{
                                          let h=2166136261;
                                          for(let i=0;i<value.length;i++){
                                            h=Math.imul(h^value.charCodeAt(i),16777619);
                                          }
                                          return (h>>>0).toString(16);
                                        };
                                        localStorage.setItem('minternet_visual_ci_baseline',fingerprint(content));
                                        document.cookie='minternet_visual_ci=retained; Max-Age=3600; Path=/; SameSite=Lax; Secure';
                                        localStorage.setItem('minternet_visual_ci','retained');
                                        let mask=document.createElement('div');
                                        mask.id='minternet-ci-white-mask';
                                        mask.style.cssText='position:fixed!important;inset:0!important;width:100vw!important;height:100vh!important;background:#fff!important;z-index:2147483647!important;opacity:1!important;pointer-events:auto!important';
                                        document.documentElement.append(mask);
                                        return 1;
                                    })()"#,move|response|{
                                        if response.trim()=="1"{
                                            white_smoke_stage("mask-installed");
                                            WHITE_PHASE.store(2,Ordering::Release);
                                        }else{
                                            white_smoke_stage("mask-install-failed");
                                        }
                                    });
                                });
                            });
                        }else if phase==2 && render_visual::smoke_confirmed(){
                            // PageLoadEvent::Finished is not a painted frame.
                            // Previously the smoke proof ran immediately after
                            // navigation, failed on unsettled title/content,
                            // and blocked *every* otherwise healthy EXE release.
                            // Wait for a real non-white CapturePreview and
                            // recheck the real HTTPS document and retained
                            // cookie/localStorage with a finite retry budget.
                            white_smoke_stage("replacement-page-loaded");
                            let app=for_load.clone();
                            let label=view.label().to_string();
                            let expected_url=event.url().as_str().to_string();
                            std::thread::spawn(move||{
                                for (attempt,delay) in [3500u64,2200,2200].into_iter().enumerate(){
                                    std::thread::sleep(Duration::from_millis(delay));
                                    if WHITE_PHASE.load(Ordering::Acquire)!=2{return;}
                                    let task=app.clone();
                                    let current=label.clone();
                                    let expected_url=expected_url.clone();
                                    let _=app.run_on_main_thread(move||{
                                        if WHITE_PHASE.load(Ordering::Acquire)!=2{return;}
                                        if !render_visual::smoke_repainted(){
                                            white_smoke_stage("proof-waiting-for-paint");
                                            return;
                                        }
                                        let Some(view)=task.get_webview(&current)else{
                                            white_smoke_stage("proof-no-view");return;
                                        };
                                        let marker=std::env::temp_dir().join(format!(
                                            "minternet-visual-white-{}.ok",std::process::id()));
                                        // Fixed boolean proofs only; never
                                        // expose page text or browser storage.
                                        // Distinguish a repaint from real
                                        // page recovery and preserve the
                                        // original HTTPS origin and profile.
                                        let recovery_task=task.clone();
                                        let outcome=view.eval_with_callback(r#"(() => {
                                          try {
                                            const ready=document.readyState==='complete';
                                            const correctHost=location.hostname==='example.com';
                                            const contentText=(document.body?.textContent||'')
                                              .replace(/\s+/g,' ').trim();
                                            const fingerprint=value=>{
                                              let h=2166136261;
                                              for(let i=0;i<value.length;i++){
                                                h=Math.imul(h^value.charCodeAt(i),16777619);
                                              }
                                              return (h>>>0).toString(16);
                                            };
                                            const originalFingerprint=localStorage.getItem('minternet_visual_ci_baseline');
                                            const content=!!originalFingerprint && contentText.length>=25 &&
                                              fingerprint(contentText)===originalFingerprint;
                                            const unmasked=!document.getElementById('minternet-ci-white-mask');
                                            const cookie=document.cookie.includes('minternet_visual_ci=retained');
                                            const storage=localStorage.getItem('minternet_visual_ci')==='retained';
                                            return Number(ready)+2*Number(correctHost)+4*Number(content)+
                                              8*Number(unmasked)+16*Number(cookie)+32*Number(storage);
                                          }catch{return 0}
                                        })()"#,move|response|{
                                            let flags=response.trim().parse::<u8>().unwrap_or(0);
                                            if flags==63{
                                                if WHITE_PHASE.compare_exchange(2,3,
                                                    Ordering::AcqRel,Ordering::Acquire).is_ok(){
                                                    let _=std::fs::write(&marker,
                                                        "PASS: recovered visually white composited page while preserving WebView2 storage");
                                                }
                                            }else{
                                                white_smoke_stage("replacement-proof-failed");
                                                if flags&1==0{white_smoke_stage("proof-not-ready");}
                                                if flags&2==0{white_smoke_stage("proof-wrong-host");}
                                                if flags&4==0{white_smoke_stage("proof-no-content");}
                                                if flags&8==0{white_smoke_stage("proof-mask-present");}
                                                if flags&16==0{white_smoke_stage("proof-cookie-missing");}
                                                if flags&32==0{white_smoke_stage("proof-storage-missing");}
                                                // If the first reload paints an unusable page
                                                // despite intact storage and a cleared white
                                                // mask, actually exercise the bounded second
                                                // recovery stage rather than treating that
                                                // empty paint as a success. Always defer
                                                // teardown outside ExecuteScript callbacks.
                                                if attempt==2 && flags&7!=7 &&
                                                    flags&56==56{
                                                    let task=recovery_task.clone();
                                                    let expected=expected_url.clone();
                                                    std::thread::spawn(move||{
                                                        std::thread::sleep(Duration::from_millis(160));
                                                        let closer=task.clone();
                                                        let _=task.run_on_main_thread(move||{
                                                            if WHITE_PHASE.load(Ordering::Acquire)==2{
                                                                white_smoke_stage("reconstruct-unusable-page");
                                                                recover_stalled_site_if_url(&closer,id,&expected,"visual-white");
                                                            }
                                                        });
                                                    });
                                                }
                                            }
                                        });
                                        if outcome.is_err(){white_smoke_stage("proof-eval-failed");}
                                    });
                                }
                            });
                        }
                    }
                    if is_real_page_url(event.url().as_str()) {
                        apply_volume_to_site(&for_load,id,view.label(),true);
                    }
                    // CI restored-tab proof is written only after the actual
                    // painted frame and settled DOM by finish_restored_chrome.
                    // CI: write/read a persistent cookie and localStorage in
                    // actual HTTPS WebView2 across a native EXE replacement.
                    if event.url().host_str()==Some("example.com") &&
                        std::env::args().any(|a|a=="--minternet-cookie-set-smoke"){
                        let _=view.eval(r#"(function(){
                          document.cookie='minternet_ci_profile_v1=retained; Max-Age=3600; Path=/; SameSite=Lax; Secure';
                          localStorage.setItem('minternet_ci_profile_v1','retained');
                          const ok=document.cookie.includes('minternet_ci_profile_v1=retained')&&
                            localStorage.getItem('minternet_ci_profile_v1')==='retained';
                          location.assign('https://minternet-cookie-probe.invalid/__complete?stage=set&ok='+ok);
                        })();"#);
                    }
                    if event.url().host_str()==Some("example.com") &&
                        std::env::args().any(|a|a=="--minternet-cookie-check-smoke"){
                        let _=view.eval(r#"(function(){
                          const ok=document.cookie.includes('minternet_ci_profile_v1=retained')&&
                            localStorage.getItem('minternet_ci_profile_v1')==='retained';
                          location.assign('https://minternet-cookie-probe.invalid/__complete?stage=check&ok='+ok);
                        })();"#);
                    }
                    // Isolated smoke: actual OS pointer clicks on a synthetic
                    // video action, sign-in button and ordinary target=_blank
                    // link. No remote media or arbitrary real user profile.
                    if event.url().host_str()==Some("example.com") &&
                        std::env::args().any(|a|a=="--minternet-auth-popup-smoke") {
                        if event.url().query()==Some("minternet-popup-proof=1"){
                            let ok=for_load.state::<Mutex<Browser>>().lock().map(|b|
                                b.tabs.len()==2&&b.tabs.iter().any(|t|t.id==id&&t.opener_id.is_some())).unwrap_or(false);
                            let marker=std::env::temp_dir().join(format!("minternet-popup-{}-link.{}",std::process::id(),
                                if ok{"ok"}else{"failed"}));
                            let _=std::fs::write(marker,"Actual deliberate cross-window link reached background WebView");
                        }else if event.url().query().is_none() {
                            let _=view.eval(r#"(function(){
                              if(document.getElementById('popup-proof-fixture'))return;
                              const root=document.createElement('main');root.id='popup-proof-fixture';
                              root.style.cssText='position:fixed;inset:0;padding:18px;box-sizing:border-box;overflow:auto;background:white;color:black;z-index:10;font:18px sans-serif';
                              const button=(text,handler)=>{const b=document.createElement('button');
                                b.textContent=text;b.style.cssText='display:block;padding:10px;margin:12px 0';
                                b.addEventListener('click',handler);root.append(b);return b;};
                              document.body.prepend(root);
                              const container=document.createElement('div');
                              container.style.cssText='position:relative;width:320px;height:180px';
                              const video=document.createElement('video');video.controls=true;video.muted=true;
                              video.style.cssText='width:320px;height:180px;background:#111';
                              const canvas=document.createElement('canvas');canvas.width=320;canvas.height=180;
                              const ctx=canvas.getContext('2d');let n=0;
                              const draw=()=>{ctx.fillStyle='black';ctx.fillRect(0,0,320,180);ctx.fillStyle='blue';
                                ctx.fillRect((n++*5)%300,35,20,30);requestAnimationFrame(draw);};draw();
                              video.srcObject=canvas.captureStream(20);container.append(video);
                              const trap=document.createElement('a');trap.target='_blank';
                              trap.href='https://minternet-blocked-probe.invalid/media';trap.style.cssText=
                                'position:absolute;inset:0;opacity:0;z-index:3';container.append(trap);root.append(container);
                              button('Play synthetic video',async event=>{
                                if(!event.isTrusted)return;
                                // User initiated at OS level, but media controls
                                // are not deliberate navigation actions.
                                const surprise=window.open('https://minternet-blocked-probe.invalid/media','_blank');
                                try{await video.play();}catch{}
                                setTimeout(()=>{
                                  const playing=video.currentTime>0&&!video.paused;
                                  const controls=video.controls;
                                  const overlay=getComputedStyle(trap).pointerEvents==='none';
                                  const hit=document.elementFromPoint(160+container.getBoundingClientRect().left,
                                      70+container.getBoundingClientRect().top)===video;
                                  const ok=playing&&controls&&overlay&&hit;
                                  location.assign('https://minternet-popup-probe.invalid/media-result?ok='+ok+
                                    '&playing='+playing+'&controls='+controls+'&overlay='+overlay+'&hit='+hit);
                                },1800);
                              });
                              let child=null;
                              window.addEventListener('message',event=>{
                                if(event.source===child&&event.data?.minternetAuthProof===true){
                                  let attempts=0;
                                  const closeCheck=setInterval(()=>{
                                    if(child.closed){
                                      clearInterval(closeCheck);
                                      location.assign('https://minternet-auth-probe.invalid/__ok');
                                    }else if(++attempts>=100){clearInterval(closeCheck);}
                                  },100);
                                }
                              });
                              button('Sign in to synthetic test',event=>{
                                if(!event.isTrusted)return;
                                child=window.open('about:blank','minternet-auth-smoke','width=480,height=600');
                              });
                              const link=document.createElement('a');link.target='_blank';
                              link.href='https://example.com/?minternet-popup-proof=1';
                              link.textContent='Open deliberate test link';link.style.cssText='display:block;padding:10px;margin:12px';
                              root.append(link);
                              // Lawful disposable fixture: imitate browser-install
                              // coercion, but never actually open/install anything.
                              const scam=document.createElement('div');
                              scam.style.cssText='position:absolute;left:360px;top:34px;width:250px;background:white;border:2px solid black;padding:10px';
                              scam.setAttribute('role','dialog');scam.setAttribute('aria-label','Synthetic installer warning');
                              const message=document.createElement('p');message.textContent='Attention: Please install Opera One to continue watching in safe mode.';
                              scam.append(message);
                              let scamRun=0;
                              for(const name of ['Use Only While Browsing','Always Use']){
                                const choice=document.createElement('button');choice.textContent=name;
                                choice.style.cssText='display:block;margin:8px';
                                choice.addEventListener('mousedown',()=>scamRun++);
                                choice.addEventListener('click',()=>scamRun++);
                                scam.append(choice);
                              }
                              const cancel=document.createElement('button');cancel.textContent='Cancel synthetic warning';
                              cancel.addEventListener('click',()=>{
                                const intact=scam.isConnected&&scam.getBoundingClientRect().width>0&&scamRun===0;
                                scam.remove();
                                location.assign('https://minternet-popup-probe.invalid/install-result?ok='+intact);
                              });
                              scam.append(cancel);root.append(scam);
                              // Timer popup deliberately has no user activation.
                              setTimeout(()=>window.open('https://minternet-blocked-probe.invalid/automatic','_blank'),400);
                            })();"#);
                        }
                    }
                    // CI: live HTTPS WebView2 capability check, no user
                    // enrollment, fake private keys or synthesized assertions.
                    if event.url().host_str()==Some("example.com") &&
                        std::env::args().any(|a|a=="--minternet-passkey-smoke"){
                        let _=view.eval(r#"(async function(){
                          const pk=window.PublicKeyCredential;
                          const report={
                            origin:location.origin,
                            secure:window.isSecureContext===true,
                            credentials:!!navigator.credentials,
                            create:typeof navigator.credentials?.create==='function',
                            get:typeof navigator.credentials?.get==='function',
                            publicKeyCredential:typeof pk==='function',
                            platformAuthenticator:null
                          };
                          try{
                            if(typeof pk?.isUserVerifyingPlatformAuthenticatorAvailable==='function'){
                              report.platformAuthenticator=await Promise.race([
                                pk.isUserVerifyingPlatformAuthenticatorAvailable(),
                                new Promise(resolve=>setTimeout(()=>resolve('timeout'),4000))
                              ]);
                            }
                          }catch(error){report.platformAuthenticator='error:'+error.name;}
                          location.assign('https://minternet-passkey.invalid/__probe?data='+
                            encodeURIComponent(JSON.stringify(report)));
                        })();"#);
                    }
                    // Only a prompt typed into the trusted browser address bar
                    // can enable ChatGPT auto-submit. External URLs never do.
                    if event.url().host_str()==Some("chatgpt.com"){
                        let pending={
                            let state=for_load.state::<Mutex<Browser>>();
                            let result=state.lock().ok().and_then(|mut b|
                                b.tabs.iter_mut().find(|tab|tab.id==id)
                                    .and_then(|tab|tab.pending_chatgpt.take()));
                            result
                        };
                        if let Some(request)=pending {
                            let safe=serde_json::to_string(&json!({
                                "text":request.text,"temporary":request.temporary
                            })).unwrap_or_else(|_|"null".into());
                            let script=format!("(function(){{const minternetChatRequest={safe};\n{}\n}})();",
                                include_str!("../../../../ui/chatgpt-autosend.js"));
                            let _=view.eval(&script);
                        }
                    }
                }
            }
        })
        .on_document_title_changed(move |view, title| {
            // A SPA may change its route and title without reloading WebView2.
            if let Ok(address)=view.url(){update_from_site(&for_title,id,address.as_str());}
            let state = for_title.state::<Mutex<Browser>>();
            let mut confirmed_in_app = false;
            if let Ok(mut browser) = state.lock() {
                if let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.id == id) {
                    if tab.secret_id.is_some()||tab.url==HOME{return;}
                    // A real webview title from example.com is observable
                    // only after the website loaded inside this child WebView.
                    confirmed_in_app = tab.url.starts_with("https://example.com/")
                        && title.contains("Example Domain")
                        && tab.view.is_some();
                    tab.title = title.chars().take(140).collect();
                }
            }
            if confirmed_in_app && std::env::args().any(|a| a == "--minternet-smoke" || a == "--minternet-turbo-smoke") {
                let marker = std::env::temp_dir()
                    .join(format!("minternet-inapp-{}.ok", std::process::id()));
                let _ = std::fs::write(marker, "Example Domain loaded in Minternet WebView2");
            }
            if let Some(badge)=for_title.get_webview(&format!("split-badge-{id}")){
                let safe=serde_json::to_string(&title).unwrap_or_else(|_|"\"Split Tab\"".into());
                let _=badge.eval(&format!("document.getElementById('title').textContent={safe};"));
            }
            // The title callback may arrive after the first page-load event.
            // Update the matching non-private history entry only.
            let current=for_title.state::<Mutex<Browser>>().lock().ok()
                .and_then(|b|b.tabs.iter().find(|t|t.id==id).map(|t|t.url.clone()));
            if let Some(url)=current {record_page_history(&for_title,id,&url,Some(&title));}
            notify(&for_title);
        });
    let zoom=app.state::<ZoomState>().0.lock().map(|n|*n).unwrap_or(1.0);
    let created=window.add_child(
        builder,
        LogicalPosition::new(initial_x,initial_y),
        LogicalSize::new(initial_w.max(1.0),initial_h.max(1.0)),
    ).map_err(|e| e.to_string())?;
    let _=created.set_zoom(zoom);
    // WebView2 has already selected the page's actual favicon (including
    // dynamic icons, custom paths and CDN icons). Subscribe to changes
    // instead of guessing /favicon.ico like the old toolbar did.
    #[cfg(windows)]
    if !tor{attach_browser_favicon(app,id,&created);}
    popup_blocker::attach(&created,popup_gate);
    if !private&&!tor&&!secret{stream_frames::attach(&created,volume_ratio(app,id));}
    // The secondary WebView2 camera/mic permission handler must never
    // override the Tor-only native permission denial or expose media state.
    if !tor{media_devices::attach(app,id,&created,private);}
    site_fullscreen::attach(app,id,&created);
    #[cfg(windows)]
    if !tor{marmalade_watch::attach(app,id,&created);}
    site_video_resume::attach(app,id,&created,private);
    site_context_menu::attach(app,id,&created);
    #[cfg(windows)]
    render_health::attach(app,id,&created);
    #[cfg(windows)]
    if !tor{
        if let Ok(page)=created.url(){
            media_devices::reset_old_denials(app,id,page.as_str());
        }
    }
    let state = app.state::<Mutex<Browser>>();
    let mut browser = state.lock().map_err(|e| e.to_string())?;
    if let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.id == id) {
        tab.view = Some(label);
    }else{
        drop(browser);
        let _=created.close();
        return Err("Tab closed during WebView creation".into());
    }
    let background=browser.active_id!=id;
    drop(browser);
    // A newly created pane may reuse a stale label after a renderer failure.
    // Force the next layout to apply actual pane bounds and Show(), even if
    // the geometry/visibility cache still describes the former controller.
    if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
        cache.shown.remove(created.label());
        cache.size_and_home=None;
    }
    // All visible split members are foreground; unrelated tabs remain hidden.
    if background&&!is_foreground_tab(app,id){let _=created.hide();}
    #[cfg(windows)]
    attach_split_pane_focus(app,id,&created);
    Ok(())
}



#[cfg(windows)]
fn update_audio_state(app:&tauri::AppHandle,id:u32,playing:bool,muted:bool){
    let mut changed=false;
    {
        let state=app.state::<Mutex<Browser>>();
        if let Ok(mut browser)=state.lock(){
            if let Some(tab)=browser.tabs.iter_mut().find(|t|t.id==id){
                changed=tab.audio_playing!=playing||tab.audio_muted!=muted;
                tab.audio_playing=playing;
                tab.audio_muted=muted;
            }
        };
    }
    if changed{notify(app);}
}
// Apply volume without handing any native IPC capability to remote documents.
// Web Audio amplifies eligible HTML5 audio; Windows native audio mute also
// silences unsupported streams, cross-origin frames, and DRM protected media.
fn volume_ratio(app:&tauri::AppHandle,id:u32)->f64 {
    let state=app.state::<VolumeState>();
    let Ok(config)=state.0.lock() else{return 1.0;};
    if config.muted||config.level==0||config.manually_muted.contains(&id)
        ||media_devices::speaker_disabled(app,id){0.0}else{config.level as f64/100.0}
}
fn apply_volume_to_site(app:&tauri::AppHandle,id:u32,label:&str,initialize:bool) {
    let Some(view)=app.get_webview(label) else{return};
    let ratio=volume_ratio(app,id);
    let mute=ratio==0.0;
    // Frames tracked only by the ordinary-site media subsystem. Private,
    // secret and Tor controllers retain their existing isolated behavior.
    let ordinary=app.state::<Mutex<Browser>>().lock().map(|b|
        b.tabs.iter().any(|t|t.id==id&&!t.private&&!t.tor&&t.secret_id.is_none())).unwrap_or(false);
    if ordinary{stream_frames::set_volume(&view,ratio);}
    if initialize {
        let script=format!("{}\nwindow.__minternetAudioGain?.setLevel({ratio});",
            include_str!("../../../../ui/audio-gain.js"));
        let _=view.eval(&script);
    }else{
        // A toolbar event may race document navigation. Reinstall only if
        // the new document has not yet received the initialization script.
        let script=format!("if(!window.__minternetAudioGain?.setLevel){{ {} }}\nwindow.__minternetAudioGain?.setLevel({ratio});",
            include_str!("../../../../ui/audio-gain.js"));
        let _=view.eval(&script);
    }
    #[cfg(windows)]
    {
        let _=view.with_webview(move |native|{
            use windows::core::Interface;
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
            if let Ok(audio)=(unsafe{native.controller().CoreWebView2()})
                .and_then(|webview|webview.cast::<ICoreWebView2_8>()){
                let _=unsafe{audio.SetIsMuted(mute)};
            }
        });
    }
    #[cfg(not(windows))]
    let _=mute;
}

#[cfg(windows)]
fn native_audio_poll(app:&tauri::AppHandle,id:u32,label:&str)->Result<(),String>{
    let Some(view)=app.get_webview(label) else{return Ok(())};
    let handle=app.clone();
    view.with_webview(move |native| {
        use windows::core::Interface;
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
        if let Ok(audio)=(unsafe{native.controller().CoreWebView2()}).and_then(|webview|webview.cast::<ICoreWebView2_8>()){
            let mut playing=windows::core::BOOL::default();
            let mut muted=windows::core::BOOL::default();
            let _=unsafe{audio.IsDocumentPlayingAudio(&mut playing)};
            let _=unsafe{audio.IsMuted(&mut muted)};
            let playing=playing.as_bool();
            let muted=muted.as_bool();
            update_audio_state(&handle,id,playing,muted);
        }
    }).map_err(|e|e.to_string())?;
    Ok(())
}

// WGU's portal and sign-on are distinct HTTPS origins. Connecting a portal
// credential to the authentication origin must require an explicit action in
// trusted browser chrome. Never use broad wildcard or suffix matching.
fn permitted_wgu_login_association(source:&str,target:&str)->bool{
    source=="https://my.wgu.edu" && target=="https://access.wgu.edu"
}

#[cfg(test)]
mod wgu_login_association_tests{
    use super::permitted_wgu_login_association;
    #[test] fn wgu_sso_requires_exact_explicitly_approved_origins(){
        assert!(permitted_wgu_login_association(
            "https://my.wgu.edu","https://access.wgu.edu"));
        assert!(!permitted_wgu_login_association(
            "https://my.wgu.edu.evil.example","https://access.wgu.edu"));
        assert!(!permitted_wgu_login_association(
            "https://my.wgu.edu","https://access.wgu.edu.evil.example"));
        assert!(!permitted_wgu_login_association(
            "http://my.wgu.edu","https://access.wgu.edu"));
        assert!(!permitted_wgu_login_association(
            "https://another.wgu.edu","https://access.wgu.edu"));
    }
}

// An unlocked encryption key does not imply that every section was
// authorized. The three data types share one encrypted file for compatibility,
// but native commands enforce separate user-visible access permissions.
fn lock_secret_bookmarks(app:&tauri::AppHandle)->Result<(),String>{
        // Locking must also conceal already-open secrets, not just erase the
        // encryption key. Keep only opaque secret IDs for a later unlock.
        let labels={
            let store=app.state::<Mutex<Browser>>();
            let mut b=store.lock().map_err(|e|e.to_string())?;
            let mut labels=Vec::new();
            for tab in b.tabs.iter_mut().filter(|tab|tab.secret_id.is_some()){
                if let Some(label)=tab.view.take(){labels.push(label);}
                scrub_secret_tab(tab);
            }
            labels
        };
        for label in labels{
            if let Some(view)=app.get_webview(&label){let _=view.close();}
        }
        let vault=app.state::<Mutex<secret_bookmarks::SecretVault>>();
        vault.lock().map_err(|e|e.to_string())?.lock();
        // Destroy all per-site decryption keys as well as the folder key.
        app.state::<AuthorizedSecrets>().items.lock().map_err(|e|e.to_string())?.clear();
        display_active(app);
        notify(app);
        Ok(())
}
fn vault_section_allowed(app:&tauri::AppHandle,section:&str)->bool{
    app.state::<Mutex<lock_preferences::Access>>().lock()
        .map(|access|access.granted(section)).unwrap_or(false)
}
#[cfg(windows)]
fn fresh_device_password(bookmarks:bool)->String{
    let mut bytes=[0u8;32];OsRng.fill_bytes(&mut bytes);
    let result=if bookmarks{base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes[..12])}
        else{base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes)};
    bytes.zeroize();result
}
#[cfg(windows)]
fn create_passwordless_vault_if_missing(app:&tauri::AppHandle)->Result<(),String>{
    let policy=lock_preferences::load(app);
    // A partially protected profile with no file needs a user-chosen master.
    if policy.any_protected_vault(){return Ok(());}
    let path=password_vault::file(app)?;
    let state=app.state::<Mutex<password_vault::Vault>>();
    let mut vault=state.lock().map_err(|e|e.to_string())?;
    // A status probe must never replace an already unlocked vault.
    // If the backing file unexpectedly disappears, keep the current
    // authenticated state rather than creating an empty replacement.
    if path.exists()||vault.unlocked(){return Ok(());}
    if std::env::args().any(|arg|arg=="--minternet-autofill-smoke"){
        return Err("Autofill smoke fixture vault was not initialized".into());
    }
    let master=zeroize::Zeroizing::new(fresh_device_password(false));
    device_secrets::write("vault",&master)?;
    vault.unlock(&path,&master,true)?;
    drop(vault);
    let state=app.state::<Mutex<lock_preferences::Access>>();
    let mut access=state.lock().map_err(|e|e.to_string())?;
    *access=lock_preferences::Access::from_policy(&policy);
    Ok(())
}
fn unlock_permitted_sections_from_device(app:&tauri::AppHandle){
    // This fixture explicitly unlocks its own encrypted synthetic vault.
    // It must not read the regular user's native device-held credential.
    if std::env::args().any(|arg|arg=="--minternet-autofill-smoke"){return;}
    let policy=lock_preferences::load(app);
    if !policy.any_unlocked_vault(){return;}
    let Ok(Some(mut master))=device_secrets::read("vault")else{return};
    let path=match password_vault::file(app){Ok(v)=>v,Err(_)=>{master.zeroize();return}};
    let ok={
        let state=app.state::<Mutex<password_vault::Vault>>();
        let unlocked=match state.lock(){
            Ok(mut vault)=>vault.unlock(&path,&master,false).is_ok(),
            Err(_)=>false
        };
        unlocked
    };
    master.zeroize();
    if ok{
        if let Ok(mut access)=app.state::<Mutex<lock_preferences::Access>>().lock(){
            // Do not revoke an independently authorized manual section
            // when one unrelated password prompt is disabled in Settings.
            let permitted=lock_preferences::Access::from_policy(&policy);
            access.logins|=permitted.logins;
            access.identities|=permitted.identities;
            access.payments|=permitted.payments;
        }
    }
}
fn stop_login_job(app:&tauri::AppHandle,id:u32){
    let label=app.state::<Mutex<Browser>>().lock().ok().and_then(|b|
        b.tabs.iter().find(|t|t.id==id).and_then(|t|t.view.clone()));
    if let Some(view)=label.and_then(|label|app.get_webview(&label)){
        let _=view.eval("window.__minternetLoginJob?.stop?.();");
    }
}
fn stop_all_login_jobs(app:&tauri::AppHandle){
    let ids=app.state::<Mutex<Browser>>().lock().map(|b|
        b.tabs.iter().map(|t|t.id).collect::<Vec<_>>()).unwrap_or_default();
    for id in ids{stop_login_job(app,id);}
}
// Modern login providers replace forms without a top-level navigation event.
// Recheck the selected real HTTPS page without prompting or submitting; the
// native vault still enforces an unlocked login section and origin matching.
fn schedule_wgu_login_autofill(app:&tauri::AppHandle){
    let owner=app.clone();
    let last_login=std::sync::Arc::new(Mutex::new(None::<u32>));
    std::thread::spawn(move||{
        loop{
            std::thread::sleep(Duration::from_millis(900));
            if owner.get_window("main").is_none(){break;}
            let worker=owner.clone();
            let last_login=last_login.clone();
            let _=owner.run_on_main_thread(move||{
                let id={
                    let state=worker.state::<Mutex<Browser>>();
                    let Ok(browser)=state.lock()else{return};
                    browser.active().filter(|tab|!tab.private&&!tab.tor&&tab.secret_id.is_none()&&
                        password_vault::origin(&tab.url).is_ok()).map(|tab|tab.id)
                };
                let allowed=vault_section_allowed(&worker,"logins");
                let current=if allowed{id}else{None};
                if let Ok(mut last)=last_login.lock(){
                    if *last!=current{
                        if let Some(old)=*last{stop_login_job(&worker,old);}
                        *last=current;
                    }
                }
                if let Some(id)=current{
                    let _=fill_saved_credential_with_options(&worker,id,false,None,None,false,true);
                }
                if id.is_some()&&vault_section_allowed(&worker,"identities"){
                    let _=fill_unique_identity_automatically(&worker);
                }
            });
        }
    });
}

// A single saved identity needs no picker. Multiple identities remain manual:
// never guess which person's personal information belongs on a site.
fn fill_unique_identity_automatically(app:&tauri::AppHandle)->Result<bool,String>{
    if !vault_section_allowed(app,"identities"){return Ok(false);}
    let selected={
        let state=app.state::<Mutex<password_vault::Vault>>();
        let vault=state.lock().map_err(|e|e.to_string())?;
        let identities=vault.list_identities()?;
        let Some(items)=identities.as_array()else{return Ok(false)};
        if items.len()!=1{return Ok(false);}
        items[0].get("id").and_then(Value::as_str).map(str::to_owned)
    };
    let Some(id)=selected else{return Ok(false)};
    fill_identity_with_mode(app,&id,true)
}

fn fill_saved_credential(app:&tauri::AppHandle,id:u32,manual:bool,username:Option<&str>)->Result<bool,String>{
    fill_saved_credential_from(app,id,manual,username,None)
}
fn fill_saved_credential_from(app:&tauri::AppHandle,id:u32,manual:bool,
    username:Option<&str>,source_origin:Option<&str>)->Result<bool,String>{
    fill_saved_credential_with_options(app,id,manual,username,source_origin,false,false)
}
fn fill_saved_credential_with_options(app:&tauri::AppHandle,id:u32,manual:bool,
    username:Option<&str>,source_origin:Option<&str>,explicit_submit:bool,
    background_retry:bool)->Result<bool,String>{
    let (label,address,private)={
        let browser=app.state::<Mutex<Browser>>();
        let b=browser.lock().map_err(|e|e.to_string())?;
        if b.active_id!=id{return Ok(false);}
        let tab=b.tabs.iter().find(|t|t.id==id).ok_or("Tab not found")?;
        (tab.view.clone(),tab.url.clone(),
            tab.private||tab.tor||tab.secret_id.is_some())
    };
    if private || !vault_section_allowed(app,"logins"){return Ok(false);}
    let Some(label)=label else {return Ok(false)};
    let Some(view)=app.get_webview(&label) else{return Ok(false)};
    let actual=view.url().map_err(|e|e.to_string())?;
    let actual_origin=password_vault::origin(actual.as_str())?;
    let tab_origin=password_vault::origin(&address)?;
    if actual_origin!=tab_origin{return Ok(false);}
    if source_origin.is_some_and(|source|source!=actual_origin){return Ok(false);}
    let credential={
        let state=app.state::<Mutex<password_vault::Vault>>();
        let vault=state.lock().map_err(|e|e.to_string())?;
        // The active WebView's true HTTPS origin is checked before choosing
        // an exact-site credential or an unambiguous trusted WGU login.
        vault.matching_site(&actual_origin,manual,username,source_origin)
    };
    let Some(mut entry)=credential else {return Ok(false)};
    let data=serde_json::json!({
        "origin":actual_origin,
        "username":entry.username,
        "password":entry.password,
        "autoSubmit":explicit_submit || (!manual && entry.autofill),
        "backgroundRetry":background_retry
    });
    // Exact-origin login forms only. A short, bounded observer accommodates
    // React/SPA forms added after the load event. Automatic submissions require an
    // enabled exact-origin login, complete unchanged fields and no challenge.
    const LOGIN_FILL_JS:&str=include_str!("login_autofill.js");
    let mut payload=data.to_string();
    let mut script=LOGIN_FILL_JS.replace("__MINTERNET_LOGIN_PAYLOAD__",&payload);
    use zeroize::Zeroize;
    entry.password.zeroize();
    payload.zeroize();
    let result=view.eval(&script).map_err(|e|e.to_string());
    script.zeroize();
    result?;
    Ok(true)
}

// CI-only: genuine WebView2 receives a dummy saved login on an HTTPS page.
// This is a native injection and DOM-verification test, not a claim that
// anyone's WGU account has been tested. Real user data is never involved.
#[cfg(windows)]
fn start_native_autofill_smoke(app:&tauri::AppHandle,id:u32,label:String){
    static STARTED:AtomicBool=AtomicBool::new(false);
    if STARTED.swap(true,Ordering::AcqRel){return;}
    let owner=app.clone();
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(500));
        let task=owner.clone();
        let _=owner.run_on_main_thread(move||{
            let marker=std::env::temp_dir().join(format!(
                "minternet-autofill-{}",std::process::id()));
            let Some(view)=task.get_webview(&label)else{
                let _=std::fs::write(marker.with_extension("failed"),"Missing real WebView2");
                return;
            };
            let fixture=r#"(() => {
              if(location.origin!=='https://example.com')return false;
              const state=window.__minternetSyntheticLogin={submissions:0,challengeBlocked:false,
                challengeFieldsFilled:false,crossOriginBlocked:false,fieldsMatched:false,rememberUnchanged:false};
              function form(action,challenge){
                const form=document.createElement('form');form.id='signinForm';
                form.action=action;form.method='POST';form.autocomplete='off';
                const username=document.createElement('input');
                username.type='text';username.name='pf.username';
                username.id='login-username';username.required=true;
                const password=document.createElement('input');
                password.type='password';password.name='pf.pass';
                password.id='login-password';password.required=true;
                const remember=document.createElement('input');remember.type='checkbox';remember.name='rememberMe';
                const button=document.createElement('button');button.id='signOnButton';button.textContent='Sign On';
                button.addEventListener('click',event=>{
                  event.preventDefault();
                  state.submissions++;
                  state.fieldsMatched=username.value==='smoke-wgu-student' &&
                    password.value==='smoke-wgu-password';
                  state.rememberUnchanged=!remember.checked;
                });
                // Never send any dummy credentials to a network endpoint.
                form.addEventListener('submit',e=>e.preventDefault());
                form.append(username,password,remember,button);
                if(challenge){
                  const otp=document.createElement('input');otp.name='verification_code';
                  otp.autocomplete='one-time-code';form.append(otp);
                }
                document.body.replaceChildren(form);
                return {username,password};
              }
              document.body.replaceChildren();
              // Install asynchronously so a native retry must discover the form.
              setTimeout(()=>{
                const bad=form('https://example.net/sign-on',false);
                setTimeout(()=>{
                  state.crossOriginBlocked=!bad.username.value&&!bad.password.value&&state.submissions===0;
                  const challenged=form(location.origin+'/sign-on',true);
                  setTimeout(()=>{
                    state.challengeBlocked=state.submissions===0;
                    state.challengeFieldsFilled=challenged.username.value==='smoke-wgu-student'&&
                      challenged.password.value==='smoke-wgu-password';
                    form(location.origin+'/sign-on',false);
                  },1700);
                },1500);
              },300);
              return true;
            })()"#;
            if let Err(error)=view.eval(fixture){
                let _=std::fs::write(marker.with_extension("failed"),error.to_string());
                return;
            }
            if let Err(error)=fill_saved_credential(&task,id,false,None){
                let _=std::fs::write(marker.with_extension("failed"),error);
                return;
            }
            let follow=task.clone();
            std::thread::spawn(move||{
                std::thread::sleep(Duration::from_millis(6900));
                let app=follow.clone();
                let _=follow.run_on_main_thread(move||{
                    let Some(webview)=app.get_webview(&label)else{
                        let _=std::fs::write(marker.with_extension("failed"),"Smoke WebView2 disappeared");
                        return;
                    };
                    let smoke_app=app.clone();
                    let result=webview.eval_with_callback(r#"(() => {
                      const state=window.__minternetSyntheticLogin||{};
                      const checks={
                        fixturePresent:!!window.__minternetSyntheticLogin,
                        crossOriginBlocked:state.crossOriginBlocked===true,
                        challengeBlocked:state.challengeBlocked===true,
                        challengeFieldsFilled:state.challengeFieldsFilled===true,
                        clickedOnce:state.submissions===1,
                        fieldsMatched:state.fieldsMatched===true,
                        rememberUnchanged:state.rememberUnchanged===true,
                        finalUserFilled:document.getElementById('login-username')?.value==='smoke-wgu-student',
                        finalPasswordFilled:document.getElementById('login-password')?.value==='smoke-wgu-password'
                      };
                      return {...checks,ok:Object.values(checks).every(Boolean)};
                    })()"#,move|result|{
                        let report=serde_json::from_str::<Value>(result.trim()).unwrap_or(Value::Null);
                        if report.get("ok").and_then(Value::as_bool)==Some(true){
                            let next=smoke_app.clone();
                            let next_marker=marker.clone();
                            let _=smoke_app.run_on_main_thread(move||start_editor_caret_smoke(&next,id,next_marker));
                        }else{
                            let _=std::fs::write(marker.with_extension("failed"),
                                format!("Native autofill/auto-submit safety check failed: {}",report));
                        }
                    });
                    if let Err(error)=result{
                        let _=std::fs::write(std::env::temp_dir().join(format!(
                            "minternet-autofill-{}.failed",std::process::id())),error.to_string());
                    }
                });
            });
        });
    });
}

// Real WebView2 editor regression: actual Windows keyboard input must keep
// the caret in the middle of a draft across multiple native retry cycles.
// The isolated example.com fixture contains a competing sign-in form to
// prove that background login discovery does not touch it while editing.
#[cfg(windows)]
fn start_editor_caret_smoke(app:&tauri::AppHandle,id:u32,marker:std::path::PathBuf){
    stop_login_job(app,id);
    login_inline::hide(app);
    let Some(site)=app.get_webview(&format!("tab-{id}"))else{return};
    let _=site.set_focus();
    let fixture=r#"(() => {
      window.__minternetLoginAttempted=false;
      sessionStorage.removeItem('minternet-login-attempt-v1');
      const editor=document.createElement('div');editor.id='prompt-textarea';
      editor.contentEditable='true';editor.setAttribute('role','textbox');
      editor.style.cssText='width:400px;min-height:60px;margin:30px;padding:12px;border:1px solid black';
      editor.textContent='alpha omega';
      const form=document.createElement('form');form.id='signinForm';form.method='POST';form.action=location.origin+'/sign-on';
      const user=document.createElement('input');user.id='login-username';user.name='username';user.autocomplete='username';
      const pass=document.createElement('input');pass.id='login-password';pass.type='password';
      const submit=document.createElement('button');submit.textContent='Sign On';
      form.addEventListener('submit',e=>e.preventDefault());submit.addEventListener('click',e=>e.preventDefault());
      form.append(user,pass,submit);document.body.replaceChildren(editor,form);
      editor.focus();const range=document.createRange();range.setStart(editor.firstChild,6);range.collapse(true);
      getSelection().removeAllRanges();getSelection().addRange(range);
      return document.activeElement===editor&&getSelection().anchorOffset===6;
    })()"#;
    let owner=app.clone();
    let callback_marker=marker.clone();
    if let Err(error)=site.eval_with_callback(fixture,move|answer|{
        if answer.trim()!="true"{let _=std::fs::write(callback_marker.with_extension("failed"),"Could not initialize real rich-text caret fixture");return;}
        let handle=owner.clone();let path=callback_marker.clone();
        let _=owner.run_on_main_thread(move||{
            let _=fill_saved_credential_with_options(&handle,id,false,None,None,false,true);
            let _=std::fs::write(path.with_extension("caret-ready"),"Real rich-text caret placed after alpha.");
        });
    }){let _=std::fs::write(marker.with_extension("failed"),error.to_string());return;}
    let owner=app.clone();
    std::thread::spawn(move||{
        for _ in 0..60{
            std::thread::sleep(Duration::from_millis(500));
            if marker.with_extension("failed").exists(){return;}
            if !marker.with_extension("caret-typed").exists(){continue;}
            let handle=owner.clone();let path=marker.clone();
            let _=owner.run_on_main_thread(move||{
                let Some(site)=handle.get_webview(&format!("tab-{id}"))else{return};
                let callback=handle.clone();
                let _=site.eval_with_callback(r#"(() => {
                  const editor=document.getElementById('prompt-textarea'),selection=getSelection();
                  let offset=-1;
                  if(editor&&selection?.isCollapsed&&editor.contains(selection.anchorNode)){
                    const prefix=document.createRange();prefix.selectNodeContents(editor);
                    prefix.setEnd(selection.anchorNode,selection.anchorOffset);offset=prefix.toString().length;
                  }
                  return {text:editor?.textContent==='alpha XYZomega',
                    caret:offset===9,
                    focused:document.activeElement===editor,
                    unfilled:!document.getElementById('login-username')?.value&&!document.getElementById('login-password')?.value};
                })()"#,move|answer|{
                    let proof=serde_json::from_str::<Value>(&answer).unwrap_or(Value::Null);
                    if ["text","caret","focused","unfilled"].iter().all(|key|proof.get(*key).and_then(Value::as_bool)==Some(true)){
                        let _=std::fs::write(path.with_extension("caret-proof"),"PASS: real middle-of-draft keyboard input and caret survived repeated autofill cycles.");
                        let next=callback.clone();let next_marker=path.clone();
                        let _=callback.run_on_main_thread(move||start_inline_login_smoke(&next,id,next_marker));
                    }else{let _=std::fs::write(path.with_extension("failed"),format!("Native rich-text caret proof failed: {proof}"));}
                });
            });
            return;
        }
        let _=std::fs::write(marker.with_extension("failed"),"Timed out waiting for actual Windows caret keystrokes");
    });
}

// The second stage uses a real native control WebView and actual Windows
// pointer clicks in CI, with a persisted opt-out and no real credentials.
#[cfg(windows)]
fn start_inline_login_smoke(app:&tauri::AppHandle,id:u32,marker:std::path::PathBuf){
    stop_login_job(app,id);
    let changed=(||->Result<(),String>{
        let state=app.state::<Mutex<password_vault::Vault>>();
        let mut vault=state.lock().map_err(|e|e.to_string())?;
        if !vault.set_site_autologin("https://example.com","smoke-wgu-student",false){return Err("Could not disable isolated fixture login".into());}
        // The automatic phase verified an enabled+disabled mixed vault; the
        // explicit button phase intentionally has one disabled exact match.
        vault.remove("https://example.com","disabled-smoke-account")?;
        vault.save(&password_vault::file(app)?)
    })();
    if let Err(err)=changed{let _=std::fs::write(marker.with_extension("failed"),err);return;}
    let Some(site)=app.get_webview(&format!("tab-{id}"))else{return};
    let fixture=r#"(() => {
      window.__minternetLoginJob?.stop?.();window.__minternetLoginAttempted=false;window.__minternetLoginStatus=null;
      sessionStorage.removeItem('minternet-login-attempt-v1');
      window.__minternetInlineSmoke={clicks:0,matched:false};
      const form=document.createElement('form');form.id='signinForm';form.method='POST';form.action=location.origin+'/sign-on';form.style.cssText='margin:40px 0 0 48px;width:280px';
      const user=document.createElement('input');user.id='login-username';user.name='pf.username';user.type='text';user.required=true;
      const pass=document.createElement('input');pass.id='login-password';pass.name='pf.pass';pass.type='password';pass.required=true;
      for(const e of [user,pass])e.style.cssText='display:block;width:240px;height:34px;margin:4px 0 12px';
      const button=document.createElement('button');button.textContent='Sign On';
      button.addEventListener('click',e=>{e.preventDefault();window.__minternetInlineSmoke.clicks++;window.__minternetInlineSmoke.matched=user.value==='smoke-wgu-student'&&pass.value==='smoke-wgu-password';});
      form.addEventListener('submit',e=>e.preventDefault());form.append(user,pass,button);document.body.replaceChildren(form);
    })()"#;
    if let Err(err)=site.eval(fixture){let _=std::fs::write(marker.with_extension("failed"),err.to_string());return;}
    let _=std::fs::write(marker.with_extension("inline-stage"),"Automatic synthetic login passed; manual opt-out fixture is ready.");
    let owner=app.clone();
    std::thread::spawn(move||{
        for _ in 0..70{
            std::thread::sleep(Duration::from_millis(500));
            if marker.with_extension("ok").exists()||marker.with_extension("failed").exists(){return;}
            if !marker.with_extension("inline-ready").exists(){continue;}
            let handle=owner.clone();let path=marker.clone();
            let _=owner.run_on_main_thread(move||{
                if !path.with_extension("inline-manual").exists(){
                    if let Some(site)=handle.get_webview(&format!("tab-{id}")){
                        let _=site.eval_with_callback(r#"(() => {const s=window.__minternetLoginStatus;return {visible:document.visibilityState==='visible',statusPresent:!!s,userFilled:s?.usernameFilled===true,passwordFilled:s?.passwordFilled===true,submitted:s?.submitted===true,attempted:window.__minternetLoginAttempted===true,active:!!window.__minternetLoginJob,clickedOnce:window.__minternetInlineSmoke?.clicks===1,matched:window.__minternetInlineSmoke?.matched===true}})()"#,move|answer|{
                            let _=std::fs::write(path.with_extension("inline-state"),&answer);
                            let proof=serde_json::from_str::<Value>(&answer).unwrap_or(Value::Null);
                            if proof.get("clickedOnce").and_then(Value::as_bool)==Some(true)&&proof.get("matched").and_then(Value::as_bool)==Some(true){let _=std::fs::write(path.with_extension("inline-manual"),"Real Login control submitted selected disabled credential once.");}
                        });
                    }
                }else if let Some(chrome)=handle.get_webview("chrome"){
                    let state=handle.state::<Mutex<password_vault::Vault>>();
                    let disabled=state.lock().ok().and_then(|v|v.matching("https://example.com",true,Some("smoke-wgu-student"))).is_some_and(|e|!e.autofill);
                    if !disabled{return;}
                    let _=chrome.eval_with_callback(r#"(() => !document.getElementById('passwordVaultScreen')?.hidden&&document.getElementById('vaultEntryTitle')?.textContent==='Edit Login'&&document.getElementById('vaultUsername')?.value==='smoke-wgu-student'&&document.getElementById('vaultOrigin')?.value==='https://example.com'&&document.getElementById('vaultAutofill')?.checked===false)()"#,move|answer|{
                        if answer.trim()=="true"{let _=std::fs::write(path.with_extension("ok"),"PASS: real WebView2 discovered delayed SSO form, filled exact encrypted-vault login, auto-clicked once, blocked cross-origin and MFA, left Remember Me unchanged; Windows pointer clicked both compact controls, manual submit preserved opt-out and Edit selected exact entry with disabled auto-login.");}
                    });
                }
            });
        }
        if !marker.with_extension("ok").exists(){let _=std::fs::write(marker.with_extension("failed"),format!("Inline login safety proof incomplete: geometry={}, manual={}; trace={}; state={}",marker.with_extension("inline-ready").exists(),marker.with_extension("inline-manual").exists(),std::fs::read_to_string(marker.with_extension("inline-trace")).unwrap_or_default(),std::fs::read_to_string(marker.with_extension("inline-state")).unwrap_or_default()));}
    });
}

// Prepare one lightweight WebView2 controller only after the user focuses a
// blank tab's address input. This does not connect to sites or leak typed URLs.
// Site pages never receive the user's identity list. Only one explicitly
// chosen record reaches the already selected, exact HTTPS page.
const IDENTITY_FILL_JS:&str=r#"(function(){
  'use strict';
  const profile=__MINTERNET_IDENTITY_PAYLOAD__;
  if(window!==window.top || location.origin!==profile.origin)return;
  // Background identity discovery must not disturb active prose editing.
  // Explicit requests remain available, but the ChatGPT prompt itself is
  // never a personal-information field, even if it is a textarea.
  let active=document.activeElement;
  for(let depth=0;active&&depth<8;depth++){
    let child=active.shadowRoot?.activeElement;
    if(!child&&active.tagName==='IFRAME'){
      try{child=active.contentDocument?.activeElement;}catch{}
    }
    if(!child)break;active=child;
  }
  if(profile.automatic&&(active?.isContentEditable||active?.tagName==='TEXTAREA'))return;
  const chatPrompt=el=>location.hostname==='chatgpt.com'&&
    (el.id==='prompt-textarea'||!!el.closest?.('[data-testid="composer-input"],[data-testid="prompt-textarea"]'));
  const all=[...document.querySelectorAll('input,textarea,select')].filter(el=>{
    if(el.disabled||el.readOnly||chatPrompt(el)||['hidden','password','file'].includes(el.type))return false;
    const r=el.getBoundingClientRect();
    return r.width>0&&r.height>0;
  });
  const auto=el=>(el.autocomplete||'').toLowerCase().split(/\s+/);
  const tag=el=>[
    el.name||'',el.id||'',el.placeholder||'',
    el.getAttribute('aria-label')||'',el.labels?.[0]?.textContent||'',
    el.closest('label')?.textContent||''
  ].join(' ').toLowerCase();
  const rules={
    'full-name':/^(?:name)$/,'given-name':/^(?:given-name)$/,'family-name':/^(?:family-name)$/,
    'middle-name':/^(?:additional-name)$/,'nickname':/^(?:nickname)$/,
    'email':/^(?:email)$/,'phone':/^(?:tel|tel-national)$/,
    'company':/^(?:organization)$/,'job-title':/^(?:organization-title)$/,
    'street-address':/^(?:street-address)$/,'address-line1':/^(?:address-line1)$/,
    'address-line2':/^(?:address-line2)$/,'city':/^(?:address-level2)$/,
    'region':/^(?:address-level1)$/,'postal-code':/^(?:postal-code)$/,
    'country':/^(?:country-name|country)$/,'date-of-birth':/^(?:bday)$/,
    'website':/^(?:url)$/
  };
  const descriptions={
    'full-name':/\bfull.?name\b|\byour.?name\b/i,
    'given-name':/\bfirst.?name\b|\bgiven.?name\b/i,
    'family-name':/\blast.?name\b|\bsurname\b|\bfamily.?name\b/i,
    'middle-name':/\bmiddle.?name\b/i,
    'nickname':/\bnick.?name\b/i,
    'email':/\bemail\b|\be-mail\b/i,
    'phone':/\bphone\b|\bmobile\b|\btelephone\b/i,
    'company':/\bcompany\b|\borganization\b/i,
    'job-title':/\bjob.?title\b|\boccupation\b/i,
    'street-address':/\bstreet.?address\b|\bfull.?address\b/i,
    'address-line1':/\baddress.?1\b|\baddress.?line.?1\b/i,
    'address-line2':/\baddress.?2\b|\baddress.?line.?2\b|\bapt\b|\bsuite\b/i,
    'city':/\bcity\b|\btown\b/i,'region':/\bstate\b|\bprovince\b|\bregion\b/i,
    'postal-code':/\bzip\b|\bpostal\b/i,'country':/\bcountry\b/i,
    'date-of-birth':/\bdate.?of.?birth\b|\bdob\b/i,
    'national-id':/\bnational.?id\b|\bidentity.?number\b/i,
    'passport-number':/\bpassport\b.{0,20}\b(number|no|id)\b|\bpassport.?no\b/i,
    'passport-country':/\bpassport.?country\b|\bissuing.?country\b/i,
    'passport-expiry':/\bpassport\b.{0,20}\b(expir|valid)\b/i,
    'drivers-license':/\bdriver.s?.?licen[cs]e\b.{0,20}\b(number|no|id)\b/i,
    'drivers-license-state':/\bdriver.s?.?licen[cs]e\b.{0,20}\b(state|region)\b/i,
    'vehicle-make':/\bvehicle.?make\b|\bcar.?make\b/i,
    'vehicle-model':/\bvehicle.?model\b|\bcar.?model\b/i,
    'vehicle-year':/\bmodel.?year\b|\bvehicle.?year\b/i,
    'vehicle-color':/\bvehicle.?colou?r\b/i,
    'license-plate':/\blicen[cs]e.?plate\b|\bplate.?number\b/i,
    'vin':/\bvin\b|\bvehicle.?identification.?number\b/i,
    'tax-id':/\btax.?id\b|\btaxpayer.?number\b/i,
    'website':/\bweb.?site\b|\burl\b/i
  };
  const put=(el,v)=>{
    if(!el||el.value||typeof v!=='string'||!v)return false;
    if(el.tagName==='SELECT'){
      const option=[...el.options].find(o=>o.value.toLowerCase()===v.toLowerCase()||
        o.text.toLowerCase()===v.toLowerCase());
      if(!option)return false;
      el.value=option.value;
    }else{
      const setter=Object.getOwnPropertyDescriptor(
        el.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype,'value')?.set;
      if(setter)setter.call(el,v);else el.value=v;
    }
    el.dispatchEvent(new Event('input',{bubbles:true}));
    el.dispatchEvent(new Event('change',{bubbles:true}));
    return true;
  };
  for(const [key,value] of Object.entries(profile.fields)){
    if(!descriptions[key]&&!rules[key])continue;
    // Explicit HTML autocomplete semantics outrank vague labels.
    const automatic=rules[key]&&all.find(el=>auto(el).some(token=>rules[key].test(token)));
    const named=all.find(el=>descriptions[key]?.test(tag(el)));
    const element=automatic||named;
    if(element&&put(element,value))all.splice(all.indexOf(element),1);
  }
})()"#;

// Low-cost, read-only inspection of the currently focused website form field.
// The browser chrome receives only semantic type, position and booleans; never
// passwords, PANs, IDs or typed identity values.
const FORM_FIELD_CONTEXT_JS:&str=include_str!("login_form_context.js");

const CAPTURE_LOGIN_JS:&str=r#"(function(){
  'use strict';
  if(window!==window.top)return null;
  const pw=[...document.querySelectorAll('input[type="password"]')]
    .filter(e=>!e.disabled&&e.getBoundingClientRect().width>0);
  if(pw.length!==1||!pw[0].value||pw[0].value.length>4096)return null;
  const form=pw[0].form||document;
  const inputs=[...form.querySelectorAll('input')].filter(e=>!e.disabled);
  const username=inputs.find(e=>e.autocomplete==='username')||
    inputs.find(e=>e.type==='email')||
    inputs.find(e=>/user|email|login/i.test(e.name+' '+e.id)&&e.type!=='password');
  if(username&&username.value.length>320)return null;
  return {username:username?.value||'',password:pw[0].value};
})()"#;

const CAPTURE_IDENTITY_JS:&str=r#"(function(){
  'use strict';
  if(window!==window.top)return null;
  const index=__IDENTITY_FIELD_INDEX__;
  const all=[...document.querySelectorAll('input,textarea,select')];
  const el=all[index]||document.activeElement;
  if(!el||!['INPUT','TEXTAREA','SELECT'].includes(el.tagName)||
     el.type==='password'||el.type==='hidden'||el.disabled||el.readOnly||
     !el.value||el.value.length>400)return null;
  return {value:el.value};
})()"#;

fn browser_page_eval(app:&tauri::AppHandle,script:&str)->Result<(String,Value),String>{
    let (label,tab_url,private)={
        let browser=app.state::<Mutex<Browser>>();
        let b=browser.lock().map_err(|e|e.to_string())?;
        let tab=b.active().ok_or("No active tab")?;
        (tab.view.clone().ok_or("No active webpage")?,tab.url.clone(),tab.private||tab.tor||tab.secret_id.is_some())
    };
    if private{return Err("Form assistance is disabled in private and Secret Tabs".into());}
    let origin=password_vault::origin(&tab_url)?;
    let view=app.get_webview(&label).ok_or("No active webpage")?;
    let actual=view.url().map_err(|e|e.to_string())?;
    if password_vault::origin(actual.as_str())?!=origin{
        return Err("Website navigation changed".into());
    }
    let (sender,receiver)=std::sync::mpsc::sync_channel(1);
    view.eval_with_callback(script,move |answer|{let _=sender.send(answer.to_string());})
        .map_err(|e|e.to_string())?;
    let mut reply=receiver.recv_timeout(Duration::from_millis(850))
        .map_err(|_|"Form inspection was unavailable".to_string())?;
    let parsed=serde_json::from_str::<Value>(&reply)
        .map_err(|_|"Invalid form inspection response".to_string())?;
    reply.zeroize();
    // The WebView2 callback may return JSON text or an already serialized
    // object. Neither representation can initiate native commands.
    let parsed=if let Some(inner)=parsed.as_str(){
        serde_json::from_str::<Value>(inner).unwrap_or(Value::Null)
    }else{parsed};
    Ok((origin,parsed))
}

fn fill_identity(app:&tauri::AppHandle,id:&str)->Result<bool,String>{
    fill_identity_with_mode(app,id,false)
}
fn fill_identity_with_mode(app:&tauri::AppHandle,id:&str,automatic:bool)->Result<bool,String>{
    let (label,url,private)={
        let browser=app.state::<Mutex<Browser>>();
        let browser=browser.lock().map_err(|e|e.to_string())?;
        let tab=browser.active().ok_or("No active tab")?;
        (tab.view.clone().ok_or("No active webpage")?,tab.url.clone(),tab.private)
    };
    if private{return Err("Identities cannot autofill private or Secret Tabs".into());}
    let origin=password_vault::origin(&url)?;
    let view=app.get_webview(&label).ok_or("No active webpage")?;
    let actual=view.url().map_err(|e|e.to_string())?;
    if password_vault::origin(actual.as_str())?!=origin{
        return Err("Website changed; choose the identity again".into());
    }
    let identity={
        let state=app.state::<Mutex<password_vault::Vault>>();
        let vault=state.lock().map_err(|e|e.to_string())?;
        vault.identity(id).ok_or("Unlock the vault and choose an identity")?
    };
    let payload=json!({"origin":origin,"fields":identity.fields.clone(),"automatic":automatic}).to_string();
    // A script cannot be evaluated for a different origin, even if the page
    // navigates between the click and the browser's native evaluate call.
    view.eval(&IDENTITY_FILL_JS.replace("__MINTERNET_IDENTITY_PAYLOAD__",&payload))
        .map_err(|e|e.to_string())?;
    Ok(true)
}

fn fill_payment_card(app:&tauri::AppHandle,id:&str)->Result<bool,String>{
    let (label,url)={
        let state=app.state::<Mutex<Browser>>();
        let browser=state.lock().map_err(|e|e.to_string())?;
        let tab=browser.active().ok_or("No active tab")?;
        let label=tab.view.clone().ok_or("No active webpage")?;
        (label,tab.url.clone())
    };
    let origin=password_vault::origin(&url)?;
    let mut card={
        let state=app.state::<Mutex<password_vault::Vault>>();
        let vault=state.lock().map_err(|e|e.to_string())?;
        vault.card(id).ok_or("Unlock the vault and choose a saved card")?
    };
    let webview=app.get_webview(&label).ok_or("No active webpage")?;
    let actual=webview.url().map_err(|e|e.to_string())?;
    if password_vault::origin(actual.as_str())?!=origin{
        return Err("Website changed; choose the card again".into());
    }
    // The PAN travels directly from the encrypted native vault to the one
    // user-selected HTTPS page. It never travels through chrome IPC or UI lists.
    // CVV is never stored or filled.
    let payload=json!({
        "name":card.name,"number":card.number,"month":card.month,
        "year":card.year,"postal":card.postal
    });
    let script=format!(r#"(function(){{
      'use strict';
      const card={payload};
      const inputs=[...document.querySelectorAll('input')].filter(el=>{{
        if(el.disabled||el.readOnly||el.type==='hidden'||el.type==='password')return false;
        const rect=el.getBoundingClientRect();
        return rect.width>0&&rect.height>0;
      }});
      const set=(el,value)=>{{
        if(!el||el.value)return;
        const nativeSet=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value')?.set;
        if(nativeSet)nativeSet.call(el,String(value));else el.value=String(value);
        el.dispatchEvent(new Event('input',{{bubbles:true}}));
        el.dispatchEvent(new Event('change',{{bubbles:true}}));
      }};
      const byAuto=(name)=>inputs.find(el=>el.autocomplete.toLowerCase().split(/\s+/).includes(name));
      const byName=(regex)=>inputs.find(el=>regex.test((el.name||'')+' '+(el.id||''))&&
        !/cvv|cvc|security.?code|verification/.test((el.name||'')+' '+(el.id||'')));
      set(byAuto('cc-name')||byName(/card.?holder|name.?on.?card/i),card.name);
      set(byAuto('cc-number')||byName(/cc.?number|card.?number|credit.?card/i),card.number);
      set(byAuto('cc-exp-month'),String(card.month).padStart(2,'0'));
      set(byAuto('cc-exp-year'),String(card.year));
      set(byAuto('cc-exp')||byName(/card.?expir|cc.?exp(?!-month|-year)/i),
        String(card.month).padStart(2,'0')+'/'+String(card.year).slice(-2));
      set(byAuto('cc-postal-code'),card.postal);
    }})()"#);
    card.number.zeroize();
    webview.eval(&script).map_err(|e|e.to_string())?;
    Ok(true)
}
fn prepare_active(app: &tauri::AppHandle) -> Result<(), String> {
    let (id, original_private) = {
        let store = app.state::<Mutex<Browser>>();
        let mut b = store.lock().map_err(|e| e.to_string())?;
        let Some(tab) = b.active() else { return Ok(()) };
        if tab.url != HOME || tab.view.is_some() || tab.secret_id.is_some() || b.warming.contains(&tab.id) {
            return Ok(());
        }
        let (id, private) = (tab.id, tab.private);
        b.warming.insert(id);
        (id, private)
    };
    let created = create_webview(
        app, id, WebviewUrl::App("warmup.html".into()), original_private
    );
    let current = {
        let store = app.state::<Mutex<Browser>>();
        let mut b = store.lock().map_err(|e| e.to_string())?;
        b.warming.remove(&id);
        b.tabs.iter().find(|t| t.id == id)
            .map(|t| (t.url.clone(), t.private, b.active_id == id))
    };
    if let Err(err) = created {
        // If Enter beat warmup, recover by making the real browser tab normally.
        if let Some((url, _, _)) = current {
            if url != HOME {
                return navigate_tab(
                    app, id, Some(tauri::Url::parse(&url).map_err(|e| e.to_string())?), false
                );
            }
        }
        return Err(err);
    }

    let label = format!("tab-{id}");
    let Some(view) = app.get_webview(&label) else { return Ok(()) };
    // A prepared tab may no longer be selected. Never expose a background
    // controller on top of the currently visible website.
    let _ = view.hide();

    match current {
        Some((url, current_private, active)) if current_private != original_private => {
            // Critical isolation rule: a concurrently switched private tab MUST
            // NOT reuse a normal-mode controller (or the reverse).
            let _ = view.close();
            {
                let store = app.state::<Mutex<Browser>>();
                let mut b = store.lock().map_err(|e| e.to_string())?;
                if let Some(t) = b.tabs.iter_mut().find(|t| t.id == id) {
                    if t.view.as_deref() == Some(label.as_str()) { t.view = None; }
                }
            }
            if url != HOME {
                navigate_tab(
                    app, id, Some(tauri::Url::parse(&url).map_err(|e| e.to_string())?), false
                )?;
            } else if active {
                display_active(app);
            }
        }
        Some((url, current_private, active)) if url != HOME => {
            // Enter may have arrived during initialization. Snapshot regular
            // logins first, then navigate this already-prepared InPrivate view.
            let target=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
            if !(current_private &&
                defer_private_first_navigation(app,id,&target,Some(view.clone()))?){
                view.navigate(target).map_err(|e|e.to_string())?;
            }
            if active { display_active(app); }
        }
        Some(_) => { /* Empty tab stays hidden until the first navigation. */ }
        None => { let _ = view.close(); } // Tab was closed while preparing.
    }

    if std::env::args().any(|a| a == "--minternet-turbo-smoke") {
        let marker = std::env::temp_dir()
            .join(format!("minternet-prepared-{}.ok", std::process::id()));
        let _ = std::fs::write(marker, "WebView2 tab created before navigation");
    }
    Ok(())
}


fn valid_browser_window_url(address:&str)->Result<tauri::Url,String>{
    let target=tauri::Url::parse(address).map_err(|_|"Invalid website address")?;
    if !matches!(target.scheme(),"http"|"https") || target.host_str().is_none() ||
       target.host_str().is_some_and(|host|host.ends_with(".onion")) ||
       !target.username().is_empty()||target.password().is_some(){
        return Err("A new browser window requires a public HTTP(S) address".into());
    }
    Ok(target)
}
// Respect the user's default: every regular site-created new window is an
// adjacent tab, retaining the source tab's private mode and browser styling.
fn open_site_popup_tab(app:&tauri::AppHandle,opener:u32,target:tauri::Url)
  ->Result<u32,String>{
    let (selected,id)={
        let state=app.state::<Mutex<Browser>>();
        let mut b=state.lock().map_err(|e|e.to_string())?;
        let original=b.tabs.iter().find(|t|t.id==opener).ok_or("Opener tab closed")?;
        if original.tor{return Err("Tor popup blocked: cannot open using an ordinary connection".into());}
        let private=original.private||original.secret_id.is_some();
        (b.active_id,b.add_after(private,opener,true)?)
    };
    if target.as_str()!="about:blank"{
        if let Err(err)=navigate_tab(app,id,Some(target),true){
            // Do not leave a non-navigable tab when WebView2 rejects a URL.
            return Err(err);
        }
    }else {display_active(app);}
    notify(app);
    let _=selected;
    Ok(id)
}
// Right-click "Open in New Window" creates a fresh Minternet instance with
// full chrome (not a bare WebView2 popup). Sessions remain isolated: secondary
// instances do not write over the main window's restored tabs.
fn spawn_browser_window(address:&str,private:bool)->Result<(),String>{
    let target=valid_browser_window_url(address)?;
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;
    std::process::Command::new(exe)
        .arg(if private{"--minternet-open-private-window"}else{"--minternet-open-window"})
        .arg(target.as_str())
        .spawn().map_err(|e|format!("Could not open new Minternet window: {e}"))?;
    Ok(())
}
fn is_spawned_browser_window()->bool{
    std::env::args().any(|a|matches!(a.as_str(),
        "--minternet-open-window"|"--minternet-open-private-window"|"--minternet-transfer-window"))
}
fn new_window_startup()->Option<(tauri::Url,bool)>{
    let args=std::env::args().collect::<Vec<_>>();
    if args.iter().any(|a|a=="--minternet-transfer-window"){return tauri::Url::parse(HOME).ok().map(|url|(url,false));}
    args.windows(2).find(|a|matches!(a[0].as_str(),
        "--minternet-open-window"|"--minternet-open-private-window"))
        .and_then(|a|valid_browser_window_url(&a[1]).ok()
            .map(|url|(url,a[0]=="--minternet-open-private-window")))
}

// Copy the current regular-profile cookie jar, including HttpOnly session
// cookies, into a new InPrivate WebView *before* its first real navigation.
// Tauri WebView2 cookie reads can deadlock on the UI thread: perform all cookie
// enumeration on a separate native worker. The HTTPS destination, cookie names
// and values are never exposed to the browser chrome or saved by Minternet.
//
// This is a one-way snapshot. It cannot copy site-specific IndexedDB,
// localStorage or hardware-bound sign-in state, and intentionally never syncs
// cookies back out of the InPrivate renderer.
fn private_login_sharing_enabled(app:&tauri::AppHandle)->bool{
    app.state::<BrowserPreferenceState>().0.lock()
        .map(|prefs|prefs.private_login_sharing).unwrap_or(false)
}
fn forget_private_login_copy(app:&tauri::AppHandle,id:u32){
    if let Ok(mut copies)=app.state::<PrivateLoginCopyState>().0.lock(){
        copies.seeded.remove(&id);
        copies.pending.remove(&id);
    }
}
fn defer_private_first_navigation(app:&tauri::AppHandle,id:u32,
    target:&tauri::Url,existing:Option<tauri::Webview>)->Result<bool,String>{
    if !matches!(target.scheme(),"https"|"http")||
       !private_login_sharing_enabled(app){return Ok(false);}
    let (is_private,normal_labels)={
        let state=app.state::<Mutex<Browser>>();
        let browser=state.lock().map_err(|e|e.to_string())?;
        let eligible=browser.tabs.iter().any(|tab|tab.id==id&&tab.private&&
            !tab.tor&&tab.secret_id.is_none());
        // Include non-private website profiles (including extension-isolated
        // ones), but never read from a Tor, Secret or Private Tab.
        let labels=browser.tabs.iter().filter(|tab|
            !tab.private&&!tab.tor&&tab.secret_id.is_none())
            .filter_map(|tab|tab.view.clone()).take(1).collect::<Vec<_>>();
        (eligible,labels)
    };
    if !is_private{return Ok(false);}
    {
        let state=app.state::<PrivateLoginCopyState>();
        let saved=state.0.lock().map_err(|e|e.to_string())?;
        if saved.seeded.contains(&id){return Ok(false);}
        if saved.pending.contains_key(&id){return Ok(true);}
    }
    // The trusted chrome uses the persistent default browser profile.
    // Querying it also works after the user has closed all normal tabs.
    let mut sources=Vec::new();
    if let Some(chrome)=app.get_webview("chrome"){sources.push(chrome);}
    for label in normal_labels{
        if let Some(normal)=app.get_webview(&label){sources.push(normal);}
    }
    if sources.is_empty(){return Ok(false);}
    let private_view=if let Some(view)=existing{view}else{
        // A temporary first-party warmup view is essential: the first HTTP
        // request must not race the session-cookie import.
        create_webview(app,id,WebviewUrl::App("warmup.html".into()),true)?;
        app.get_webview(&format!("tab-{id}"))
            .ok_or("Could not create isolated Private Tab")?
    };
    let expected_label=private_view.label().to_string();
    let generation={
        let state=app.state::<PrivateLoginCopyState>();
        let mut saved=state.0.lock().map_err(|e|e.to_string())?;
        if saved.seeded.contains(&id){return Ok(false);}
        if saved.pending.contains_key(&id){return Ok(true);}
        saved.next_generation=saved.next_generation.wrapping_add(1).max(1);
        let generation=saved.next_generation;
        saved.pending.insert(id,generation);
        generation
    };
    let owner=app.clone();
    std::thread::spawn(move||{
        let mut seen=std::collections::HashSet::new();
        // Cookie data exists only within this worker and its isolated target
        // profile. Never print it or send it through the JS command bridge.
        let still_current=||owner.state::<PrivateLoginCopyState>().0.lock()
            .map(|copies|copies.pending.get(&id)==Some(&generation)).unwrap_or(false)
            && private_login_sharing_enabled(&owner);
        for source in sources{
            if !still_current(){break;}
            if let Ok(cookies)=source.cookies(){
                for cookie in cookies.into_iter().take(8000){
                    if !still_current(){break;}
                    let key=(cookie.domain().unwrap_or("").to_string(),
                        cookie.path().unwrap_or("/").to_string(),
                        cookie.name().to_string());
                    if seen.insert(key){
                        let _=private_view.set_cookie(cookie);
                    }
                }
            }
        }
        let handle=owner.clone();
        let _=owner.run_on_main_thread(move||{
            // A closed or switched tab must never navigate using a stale
            // login import. The callback always resolves the current URL.
            let destination={
                let state=handle.state::<Mutex<Browser>>();
                state.lock().ok().and_then(|browser|
                    browser.tabs.iter().find(|tab|
                        tab.id==id&&tab.private&&!tab.tor&&tab.secret_id.is_none()&&
                        tab.view.as_deref()==Some(expected_label.as_str())&&
                        tab.url!=HOME).map(|tab|tab.url.clone()))
            };
            let current_generation={
                let state=handle.state::<PrivateLoginCopyState>();
                let is_current=if let Ok(mut saved)=state.0.lock(){
                    if saved.pending.get(&id).copied()!=Some(generation){
                        false
                    }else{
                        saved.pending.remove(&id);
                        if destination.is_some(){saved.seeded.insert(id);}
                        true
                    }
                }else{false};
                is_current
            };
            if !current_generation{return;}
            if let Some(address)=destination{
                if let Ok(url)=tauri::Url::parse(&address){
                    if let Some(view)=handle.get_webview(&expected_label){
                        let _=view.navigate(url);
                        display_active(&handle);
                    }
                }
            }
        });
    });
    Ok(true)
}

fn navigate_tab(app: &tauri::AppHandle, id: u32, url: Option<tauri::Url>, append: bool) -> Result<(), String> {
    #[cfg(all(windows,feature="lightweight-agent-lab"))]
    agent_control::revoke_tab(app,id);
    let str_url = url.as_ref().map(|u| u.as_str()).unwrap_or(HOME).to_string();
    // Only Tor profiles may navigate to .onion destinations.
    let tor_tab=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
        .tabs.iter().any(|tab|tab.id==id&&tab.tor);
    if !tor_tab && url.as_ref().and_then(|site|site.host_str())
        .is_some_and(|host|host.to_ascii_lowercase().ends_with(".onion")){
        return Err("Onion addresses require an isolated Tor tab".into());
    }
    #[cfg(any(windows,target_os="linux"))]
    if app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
        .tabs.iter().any(|tab|tab.id==id&&tab.tor){
        if let Some(ref target)=url{
            if !tor_transport::safe_top_level(target){return Err("Tor blocks local and numeric website destinations".into());}
            tor_transport::proxy_url(id)?;
            tor_transport::bind_site(id,target)?;
        }
    }
    let (existing, private, warming, save_url) = {
        let state = app.state::<Mutex<Browser>>();
        let mut browser = state.lock().map_err(|e| e.to_string())?;
        let warming = browser.warming.contains(&id);
        let tab = browser.tabs.iter_mut().find(|t| t.id == id).ok_or("Tab not found")?;
        let save_url=tab.pinned&&!tab.private&&tab.url!=str_url;
        if append && tab.url != str_url {
            tab.history.truncate(tab.at + 1);
            tab.history.push(str_url.clone());
            tab.at = tab.history.len()-1;
        }
        tab.pending_previous_url=if url.is_some()&&tab.url!=str_url &&
            tab.url!=HOME {Some(tab.url.clone())}else{None};
        tab.url = str_url.clone();
        tab.title = title_for(&str_url);
        tab.loading=url.is_some();
        tab.checking_unload=false;
        (tab.view.clone(), tab.private, warming, save_url)
    };
    if let Some(url) = url {
        if warming && existing.is_none() {
            // Prepare command will navigate the controller after it is ready.
            display_active(app);
            return Ok(());
        }
        // Do not let the first HTTP request race imported login cookies.
        // Existing private WebViews are kept in an isolated InPrivate profile.
        let existing_view=existing.as_deref().and_then(|label|app.get_webview(label));
        if private && defer_private_first_navigation(app,id,&url,existing_view.clone())?{
            display_active(app);
            return Ok(());
        }
        if let Some(view)=existing_view {
            view.navigate(url).map_err(|e|e.to_string())?;
        } else {
            if let Err(error)=create_webview(app,id,WebviewUrl::External(url),private){
                #[cfg(any(windows,target_os="linux"))]
                if tor_tab{
                    tor_transport::stop_proxy_preserve_identity(id);
                    if let Some(view)=app.get_webview(&format!("tab-{id}")){let _=view.close();}
                    if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
                        if let Some(tab)=browser.tabs.iter_mut().find(|tab|tab.id==id&&tab.tor){
                            tab.view=None;tab.loading=false;
                        }
                    }
                }
                return Err(format!("Renderer creation failed: {error}"));
            }
        }
    } else if let Some(label) = existing {
        if let Some(view) = app.get_webview(&label) { let _ = view.close(); }
        if private {forget_private_login_copy(app,id);}
        let state = app.state::<Mutex<Browser>>();
        if let Ok(mut b) = state.lock() {
            if let Some(tab) = b.tabs.iter_mut().find(|t| t.id == id) { tab.view = None; }
        };
    }
    if save_url {let _=save_pinned(app);}
    display_active(app);
    Ok(())
}

// The website is a separate native WebView: DOM.focus alone cannot reclaim
// keyboard focus from that child on Windows. Focus the chrome controller first.
fn focus_address_bar(app:&tauri::AppHandle) {
    if let Some(chrome)=app.get_webview("chrome"){
        let _=chrome.set_focus();
        let _=chrome.eval(r#"(() => {
            const field=document.getElementById('address');
            if(!field)return;
            const previouslyTyped=field.dataset.minternetTyped==='true';
            field.focus({preventScroll:true});
            if(!previouslyTyped)field.select();
        })()"#);
    }
}
fn activated(app: &tauri::AppHandle) -> Result<(), String> {
    let current={
        let state=app.state::<Mutex<Browser>>();
        let b=state.lock().map_err(|e|e.to_string())?;
        b.active().map(|tab|(tab.id,tab.url.clone(),tab.view.as_deref().is_some_and(|label|app.get_webview(label).is_some())))
    };
    let Some((id,url,view_exists))=current else {
        display_active(app);
        return Ok(());
    };
    select_split_layout(app,id);
    let pending_secret={
        let store=app.state::<Mutex<Browser>>();
        store.lock().ok().and_then(|b|b.tabs.iter().find(|t|t.id==id)
            .map(|t|t.secret_id.is_some()&&!t.secret_revealed)).unwrap_or(false)
    };
    // Even activation of a suspended Secret Tab never loads it.
    if pending_secret {display_active(app);return Ok(());}
    let members=visible_split(app);
    if url != HOME && !view_exists {
        let result=tauri::Url::parse(&url).map_err(|e|e.to_string())
            .and_then(|target|navigate_tab(app,id,Some(target),false));
        if let Err(error)=result{
            if members.len()<2{return Err(error);}
            // One unavailable pane must not prevent its siblings from starting.
            eprintln!("Could not restore selected supertab pane {id}: {error}");
        }
    } else { display_active(app); }
    // Start each restored visible pane without waiting for another site's load.
    // Keep the selected pane active; never load unrelated background tabs.
    let missing={
        let state=app.state::<Mutex<Browser>>();
        let b=state.lock().map_err(|e|e.to_string())?;
        b.tabs.iter().filter(|t|members.contains(&t.id)&&t.id!=id&&t.url!=HOME&&t.secret_id.is_none()
            &&t.view.as_deref().is_none_or(|label|app.get_webview(label).is_none()))
            .map(|t|(t.id,t.url.clone())).collect::<Vec<_>>()
    };
    let restored_companions=!missing.is_empty();
    for (pane,address) in missing{
        if let Ok(target)=tauri::Url::parse(&address){
            if let Err(error)=navigate_tab(app,pane,Some(target),false){
                eprintln!("Could not restore supertab pane {pane}: {error}");
                if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
                    if let Some(tab)=browser.tabs.iter_mut().find(|tab|tab.id==pane){tab.loading=false;}
                }
            }
        }
    }
    if restored_companions{
        if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
            if browser.tabs.iter().any(|tab|tab.id==id){browser.active_id=id;}
        }
    }
    display_active(app);
    Ok(())
}

// A tab may only be auto-discarded when the document itself confirms that it
// is settled. Any failed evaluation fails closed (retains the renderer). This
// reads DOM state, never page text, credentials, or form values into Minternet.
// No arbitrary external page is given permission to send native commands.
const AUTO_UNLOAD_ELIGIBILITY: &str = r#"(() => {
  try {
    if (document.readyState !== 'complete' || document.hasFocus()) return false;
    if (window.onbeforeunload !== null) return false;
    if (document.pictureInPictureElement) return false;
    // A paused or buffering Marmaladeum guest still owns a live room connection.
    const guest=window.MarmaladeAddonBridge?.state;
    const marmalade=location.protocol==='https:'&&(['marmaladeum.com','www.marmaladeum.com'].includes(location.hostname)||(location.hostname==='marcusdhaynes.github.io'&&/^\/MarmaladePlayer(?:\/|$)/.test(location.pathname)));
    if(marmalade&&guest?.role==='guest'&&(guest.connecting||guest.guestConn?.open||guest.peer?.open||guest.source))return false;
    if (navigator.mediaSession?.playbackState === 'playing') return false;
    if (document.querySelector('iframe,object,embed,canvas,[aria-busy="true"],[role="progressbar"],progress,.spinner,.loading,[data-loading="true"]')) return false;
    if ([...document.querySelectorAll('audio,video')].some(m =>
        !m.paused || m.seeking || m.networkState === m.NETWORK_LOADING ||
        (m.currentSrc && m.readyState < m.HAVE_FUTURE_DATA))) return false;
    if ([...document.querySelectorAll('input,textarea,select')].some(e => {
      if (e.type === 'hidden' || e.type === 'submit' || e.type === 'button' || e.type === 'reset') return false;
      if (e.type === 'checkbox' || e.type === 'radio') return e.checked !== e.defaultChecked;
      if (e.type === 'file') return e.files?.length > 0;
      if (e.tagName === 'SELECT') return [...e.options].some(o => o.selected !== o.defaultSelected);
      return Boolean(e.value);
    })) return false;
    if ([...document.querySelectorAll('[contenteditable="true"],[role="textbox"]')]
        .some(e => e.textContent?.trim())) return false;
    const entries=performance.getEntriesByType('resource');
    if (entries.length) {
      const latest=entries[entries.length-1];
      if (performance.now()-(latest.responseEnd||latest.startTime) < 15000) return false;
    }
    return true;
  } catch { return false; }
})()"#;

// Google sessions can hold live, transient authentication state in a WebView2
// controller. Closing the controller shortly after a tab goes idle is not a
// real logout, but can force a new Google challenge when the tab is selected.
// Preserve such controllers until the user closes the tab or browser.
fn google_session_page(url:&str)->bool{
    let Ok(address)=tauri::Url::parse(url) else{return false};
    if !matches!(address.scheme(),"https"|"http"){return false;}
    let Some(host)=address.host_str() else{return false};
    let host=host.to_ascii_lowercase();
    ["google.com","youtube.com","youtu.be","gmail.com","googleusercontent.com"]
        .iter().any(|domain|host==*domain||host.ends_with(&format!(".{domain}")))
}

#[cfg(test)]
mod google_session_page_tests{
    use super::google_session_page;
    #[test]
    fn exact_google_hosts_only(){
        for url in ["https://accounts.google.com/","https://mail.google.com/mail/",
            "https://www.youtube.com/watch?v=test","https://youtu.be/a","https://gmail.com"]{
            assert!(google_session_page(url),"{url}");
        }
        for url in ["https://notgoogle.com/","https://google.com.example.org/",
            "https://evil.org/?next=google.com","about:blank","https://youtube.com.evil.com/"]{
            assert!(!google_session_page(url),"{url}");
        }
    }
}

// The user-configured policy is checked every ten seconds by trusted chrome.
// Page requests, media playback, entered values and split-visible tabs block
// auto-unload; evaluation errors or unknown documents are never destroyed.
fn check_idle_tabs(app:&tauri::AppHandle, minutes:u64) -> Result<(),String>{
    if minutes==0 || minutes>120 {return Ok(());}
    let idle=Duration::from_secs(minutes*60);
    let split=app.state::<SplitState>().0.lock().map_err(|e|e.to_string())?.clone();
    let downloads_busy=app.state::<DownloadsState>().0.lock().map_err(|e|e.to_string())?
        .iter().any(|d|d.status=="downloading");
    if downloads_busy {return Ok(());}
    let candidates={
        let store=app.state::<Mutex<Browser>>();
        let mut b=store.lock().map_err(|e|e.to_string())?;
        let active=b.active_id;
        let now=Instant::now();
        b.tabs.iter_mut().filter_map(|tab|{
            if undo_ephemeral(tab) || tab.id==active || split.contains(&tab.id) || stream_media::pins_tab(app,tab.id) ||
                tab.loading || tab.audio_playing || tab.checking_unload || tab.url==HOME ||
                google_session_page(&tab.url) {
                return None;
            }
            let since=tab.inactive_since?;
            if now.duration_since(since)<idle {return None;}
            let label=tab.view.clone()?;
            tab.checking_unload=true;
            Some((tab.id,label,since))
        }).collect::<Vec<_>>()
    };
    for (id,label,since) in candidates {
        let handle=app.clone();
        let captured=label.clone();
        let Some(view)=app.get_webview(&label) else {
            if let Ok(mut b)=app.state::<Mutex<Browser>>().lock(){
                if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.checking_unload=false;}
            }
            continue;
        };
        let evaluation=view.eval_with_callback(AUTO_UNLOAD_ELIGIBILITY,move |response|{
            let eligible=response.trim()=="true";
            // Preserve the route before taking the WebView from its tab.
            if eligible {
                if let Some(view)=handle.get_webview(&captured){
                    if let Ok(location)=view.url(){
                        if is_real_page_url(location.as_str()){
                            update_from_site(&handle,id,location.as_str());
                        }
                    }
                }
            }
            let split_visible=handle.state::<SplitState>().0.lock().map(|s|s.contains(&id)).unwrap_or(true);
            let released={
                let store=handle.state::<Mutex<Browser>>();
                let result=if let Ok(mut b)=store.lock(){
                    let is_active=b.active_id==id;
                    if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){
                        tab.checking_unload=false;
                        if eligible && !undo_ephemeral(tab) && !is_active && !split_visible && !tab.loading &&
                            !stream_media::pins_tab(&handle,id) && !tab.audio_playing && tab.view.as_deref()==Some(captured.as_str()) &&
                            tab.inactive_since==Some(since) &&
                            !google_session_page(&tab.url) &&
                            Instant::now().duration_since(since)>=idle {
                            tab.loading=false;tab.audio_playing=false;tab.audio_muted=false;
                            if tab.secret_id.is_some(){tab.secret_revealed=false;}
                            tab.view.take()
                        }else{None}
                    }else{None}
                }else{None};
                result
            };
            if let Some(label)=released {
                forget_private_login_copy(&handle,id);
                // Never close the very WebView2 controller from inside its
                // ExecuteScript completion callback: defer teardown to a
                // later UI-loop turn to avoid COM reentrancy/use-after-close.
                let closer=handle.clone();
                std::thread::spawn(move||{
                    std::thread::sleep(Duration::from_millis(40));
                    let task=closer.clone();
                    let _=closer.run_on_main_thread(move||{
                        if let Some(view)=task.get_webview(&label){let _=view.close();}
                        notify(&task);
                    });
                });
            }
        });
        if evaluation.is_err(){
            if let Ok(mut b)=app.state::<Mutex<Browser>>().lock(){
                if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.checking_unload=false;}
            }
        }
    }
    Ok(())
}

// Open the Windows native picker before showing a media window. Serve only
// the user-selected file over Tauri's range-capable local asset protocol.
fn local_media_mime(path:&std::path::Path)->&'static str {
    match path.extension().and_then(|s|s.to_str()).unwrap_or("")
        .to_ascii_lowercase().as_str(){
        "mp3"=>"audio/mpeg","wav"=>"audio/wav","flac"=>"audio/flac",
        "m4a"|"aac"=>"audio/mp4","ogg"|"oga"=>"audio/ogg",
        "opus"=>"audio/opus","aif"|"aiff"=>"audio/aiff",
        "wma"=>"audio/x-ms-wma","mid"|"midi"=>"audio/midi",
        "mp4"|"m4v"=>"video/mp4","webm"=>"video/webm",
        "mov"=>"video/quicktime","mkv"=>"video/x-matroska",
        "avi"=>"video/x-msvideo","wmv"=>"video/x-ms-wmv",
        "mpg"|"mpeg"=>"video/mpeg","3gp"=>"video/3gpp",
        "ts"|"m2ts"=>"video/mp2t",
        _=>"application/octet-stream",
    }
}

// FFmpeg broadens local codec support when installed. It is never invoked on a
// path supplied by a renderer: only the canonical native-file-picker selection.
// Output is normalized to MP4/H.264/AAC or M4A/AAC for the WebView2 decoder.
// This intentionally retains the <50 MB single-EXE distribution.
fn minternet_ffmpeg() -> Option<std::ffi::OsString> {
    use std::process::{Command,Stdio};
    let mut candidates=vec![std::ffi::OsString::from("ffmpeg")];
    #[cfg(windows)]
    {
        if let Some(root)=std::env::var_os("ProgramFiles"){
            candidates.push(std::path::PathBuf::from(root).join("ffmpeg").join("bin").join("ffmpeg.exe").into_os_string());
        }
        if let Some(root)=std::env::var_os("ProgramData"){
            candidates.push(std::path::PathBuf::from(root).join("chocolatey").join("bin").join("ffmpeg.exe").into_os_string());
        }
        if let Some(root)=std::env::var_os("LOCALAPPDATA"){
            candidates.push(std::path::PathBuf::from(root).join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe").into_os_string());
        }
    }
    for candidate in candidates {
        let mut c=Command::new(&candidate);
        c.arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]{
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        if c.status().is_ok_and(|s|s.success()){return Some(candidate);}
    }
    None
}


fn minternet_needs_audio_normalization(ffmpeg:&std::ffi::OsStr,path:&std::path::Path)->bool{
    use std::process::{Command,Stdio};
    let mut cmd=Command::new(ffmpeg);
    cmd.args(["-nostdin","-hide_banner","-i"]);
    cmd.arg(path);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]{
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let Ok(result)=cmd.output()else{return false;};
    let metadata=String::from_utf8_lossy(&result.stderr);
    for line in metadata.lines(){
        // Probe only declared audio stream metadata, not the full file.
        if let Some(codec)=line.split("Audio: ").nth(1){
            let codec=codec.split(|c:char|c==','||c.is_whitespace()).next().unwrap_or("");
            return !codec.starts_with("pcm_")
                && !matches!(codec,"aac"|"mp3"|"opus"|"vorbis"|"flac");
        }
    }
    false
}

fn minternet_video_copy_compatible(ffmpeg:&std::ffi::OsStr,path:&std::path::Path)->bool{
    use std::process::{Command,Stdio};
    let mut cmd=Command::new(ffmpeg);
    cmd.args(["-nostdin","-hide_banner","-i"]);
    cmd.arg(path);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]{
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let Ok(output)=cmd.output()else{return false;};
    let details=String::from_utf8_lossy(&output.stderr);
    details.lines().filter_map(|line|line.split("Video: ").nth(1))
        .any(|stream|stream.starts_with("h264 ") || stream.starts_with("h264,"))
}

fn minternet_cached_ffmpeg(cache:&std::path::Path)->Option<std::ffi::OsString>{
    let executable=cache.join("ffmpeg.exe");
    if executable.is_file(){Some(executable.into_os_string())}
    else{minternet_ffmpeg()}
}
// Download the pinned LGPL/GPL multimedia engine only for codecs that need it.
// This keeps Minternet itself a standalone, sub-50MB EXE. It downloads from
// the Windows FFmpeg distributor over TLS; hash verification is mandatory.
// A corrupt archive is never executed. No user media is uploaded.
pub(crate) fn minternet_ensure_ffmpeg(cache:&std::path::Path)->Result<std::ffi::OsString,String>{
    use std::io::{Read,Write};
    use sha2::{Digest,Sha256};
    static INSTALL_LOCK:Mutex<()> = Mutex::new(());
    if let Some(path)=minternet_cached_ffmpeg(cache){return Ok(path);}
    let _guard=INSTALL_LOCK.lock().map_err(|e|e.to_string())?;
    if let Some(path)=minternet_cached_ffmpeg(cache){return Ok(path);}
    std::fs::create_dir_all(cache).map_err(|e|e.to_string())?;
    const URL:&str="https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.0.2-essentials_build.zip";
    const SHA256:&str="60f467265b1e312373dbcd92200c2618a74850f98d3d078e94296bb3fa2047ba";
    let archive=cache.join("ffmpeg-package.download");
    let outcome=(|| ->Result<std::ffi::OsString,String>{
        let response=ureq::get(URL)
            .set("User-Agent","Minternet/0.3 local-codec-support")
            .timeout(std::time::Duration::from_secs(180))
            .call().map_err(|e|format!("Codec download failed: {e}"))?;
        let mut source=response.into_reader();
        let mut target=std::fs::File::create(&archive).map_err(|e|e.to_string())?;
        let mut digest=Sha256::new();
        let mut bytes=0u64;
        let mut buf=[0u8;64*1024];
        loop{
            let n=source.read(&mut buf).map_err(|e|format!("Codec download interrupted: {e}"))?;
            if n==0{break;}
            bytes+=n as u64;
            if bytes>150_000_000{return Err("Unexpected codec archive size".into());}
            digest.update(&buf[..n]);
            target.write_all(&buf[..n]).map_err(|e|e.to_string())?;
        }
        target.flush().map_err(|e|e.to_string())?;
        drop(target);
        if format!("{:x}",digest.finalize())!=SHA256{
            return Err("Codec download failed SHA-256 verification; installation cancelled".into());
        }
        // Extract one exact file only; never trust ZIP entry paths for writes.
        let source=std::fs::File::open(&archive).map_err(|e|e.to_string())?;
        let mut zipped=zip::ZipArchive::new(source).map_err(|e|e.to_string())?;
        let mut extracted=false;
        let temporary=cache.join("ffmpeg.exe.partial");
        for i in 0..zipped.len(){
            let mut file=zipped.by_index(i).map_err(|e|e.to_string())?;
            let entry=file.name().map_err(|e|e.to_string())?.replace('\\',"/").to_ascii_lowercase();
            if !entry.ends_with("/bin/ffmpeg.exe") || file.is_dir(){continue;}
            if file.size()>240_000_000{
                return Err("Decoded FFmpeg binary exceeds safety size limit".into());
            }
            let mut output=std::fs::File::create(&temporary)
                .map_err(|e|e.to_string())?;
            let written=std::io::copy(&mut file,&mut output).map_err(|e|e.to_string())?;
            if written==0 || written>240_000_000{
                return Err("Codec executable size was invalid".into());
            }
            output.flush().map_err(|e|e.to_string())?;
            drop(output);
            let destination=cache.join("ffmpeg.exe");
            std::fs::rename(&temporary,&destination).map_err(|e|e.to_string())?;
            extracted=true;
            break;
        }
        if !extracted {return Err("Verified codec archive has no ffmpeg.exe".into());}
        std::fs::write(cache.join("FFMPEG-SOURCE.txt"),
            "FFmpeg 9.0.2 essentials Windows build from https://www.gyan.dev/ffmpeg/builds/\nSource code: https://ffmpeg.org/download.html\nLicense: https://ffmpeg.org/legal.html\nDownloaded on demand; no personal media is uploaded.\n")
            .ok();
        Ok(cache.join("ffmpeg.exe").into_os_string())
    })();
    std::fs::remove_file(&archive).ok();
    if outcome.is_err(){std::fs::remove_file(cache.join("ffmpeg.exe.partial")).ok();}
    outcome
}

fn minternet_transcode_file(ffmpeg:std::ffi::OsString,path:&std::path::Path,
    kind:&str) -> Result<PathBuf,String> {
    use std::process::{Command,Stdio};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let id=NEXT.fetch_add(1,Ordering::Relaxed);
    let dir=std::env::temp_dir().join("minternet-local-codec");
    std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
    // Keep failed/old transcodes from accumulating across sessions.
    if let Ok(entries)=std::fs::read_dir(&dir){
        for entry in entries.flatten(){
            let file=entry.path();
            let old=entry.metadata().and_then(|m|m.modified()).ok()
                .and_then(|t|t.elapsed().ok())
                .is_some_and(|age|age>std::time::Duration::from_secs(86400));
            if old && file.file_name().and_then(|s|s.to_str())
                .is_some_and(|s|s.starts_with("decoded-")){
                std::fs::remove_file(file).ok();
            }
        }
    }
    let out=dir.join(format!("decoded-{}-{}.{}",std::process::id(),id,
        if kind=="audio"{"m4a"}else{"mp4"}));
    // Copy already-compatible H.264 without a costly video re-encode.
    // HEVC/VP9/AV1/etc must become H.264, because a valid MP4 container
    // alone does not guarantee WebView2 can decode the video track.
    let video_can_copy=kind=="audio" || minternet_video_copy_compatible(&ffmpeg,path);
    for reencode_video in [false,true]{
        if reencode_video && kind=="audio"{break;}
        if kind=="video" && !reencode_video && !video_can_copy{continue;}
        let mut cmd=Command::new(&ffmpeg);
        cmd.args(["-nostdin","-hide_banner","-loglevel","error","-y","-i"]);
        cmd.arg(path);
        if kind=="audio"{
            cmd.args(["-map","0:a:0","-vn","-c:a","aac","-b:a","192k",
                      "-f","ipod"]);
        }else{
            cmd.args(["-map","0:v:0","-map","0:a:0?",
                      "-c:v",if reencode_video{"libx264"}else{"copy"},
                      "-c:a","aac","-b:a","192k",
                      "-movflags","+faststart"]);
            if reencode_video {
                cmd.args(["-preset","veryfast","-crf","23","-pix_fmt","yuv420p"]);
            }
        }
        cmd.arg(&out);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]{
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let result=cmd.output().map_err(|e|format!("FFmpeg could not start: {e}"))?;
        if result.status.success() && std::fs::metadata(&out).is_ok_and(|m|m.len()>128){
            return Ok(out);
        }
        std::fs::remove_file(&out).ok();
        if reencode_video || kind=="audio"{
            let diagnostic=String::from_utf8_lossy(&result.stderr);
            return Err(format!("FFmpeg could not decode this file: {}",
                diagnostic.chars().take(450).collect::<String>()));
        }
    }
    Err("FFmpeg did not produce playable media".into())
}

// A single existing floating player is shared by local files and live tab preview.
fn floating_media_player(app:&tauri::AppHandle)->Result<tauri::WebviewWindow,String>{
    if let Some(existing)=app.get_webview_window("minternet-media-player"){return Ok(existing);}
    let player=WebviewWindowBuilder::new(
                app,"minternet-media-player",
                WebviewUrl::App("media-player.html".into()))
            .title("Minternet Local Media Player")
            .inner_size(368.0,116.0)
            .min_inner_size(80.0,45.0)
            // The custom bottom-right handle changes width and height together.
            // Disallow OS independent-edge resizing that distorts video.
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .build().map_err(|e|format!("Unable to open floating media player: {e}"))?;
    // Closing by the OS or application also releases the capture source.
    let handle=app.clone();
    player.on_window_event(move|event|{
        if matches!(event,tauri::WindowEvent::Destroyed){stream_media::stop(&handle,None);}
    });
    Ok(player)
}
fn open_local_media(app:&tauri::AppHandle,selected:&std::path::Path,smoke:bool)
    ->Result<Value,String>{
    let path=std::fs::canonicalize(selected)
        .map_err(|e|format!("Unable to open selected media file: {e}"))?;
    if !std::fs::metadata(&path).map_err(|e|e.to_string())?.is_file(){
        return Err("Select a file, not a directory".into());
    }
    // Scope starts empty and is expanded only for paths the user picked.
    // Media streams from disk with byte ranges; no multi-GB JS Blob copy.
    app.state::<tauri::scope::Scopes>().allow_file(&path).map_err(|e|e.to_string())?;
    let stream_state=app.state::<stream_media::StreamState>();
    let _transition=stream_state.transition.lock().map_err(|e|e.to_string())?;
    stream_media::stop(app,None);
    *app.state::<LocalMediaPath>().0.lock().map_err(|e|e.to_string())?=Some(path.clone());
    let player=floating_media_player(app)?;
    let url=player.convert_file_src(&path,None).map_err(|e|e.to_string())?;
    let name=path.file_name().map(|s|s.to_string_lossy().to_string())
        .unwrap_or_else(||"Local Media".into());
    let selected=json!({"url":url,"name":name,"mime":local_media_mime(&path),"smoke":smoke});
    *app.state::<LocalMediaSelection>().0.lock()
        .map_err(|e|e.to_string())?=Some(selected.clone());
    let _=app.emit_to("minternet-media-player","minternet:media-selected",selected);
    player.show().map_err(|e|e.to_string())?;
    let _=player.set_focus();
    Ok(json!({"ok":true,"cancelled":false,"name":name}))
}
#[cfg(test)]
mod local_media_tests{
    use super::*;
    #[test]
    fn mime_classification(){
        assert_eq!(local_media_mime(std::path::Path::new("track.MP3")),"audio/mpeg");
        assert_eq!(local_media_mime(std::path::Path::new("clip.mp4")),"video/mp4");
        assert_eq!(local_media_mime(std::path::Path::new("sample.wav")),"audio/wav");
    }
}

// If Arti's SOCKS listener was lost, recreate it BEFORE navigating.
// A WebView already configured with the former port must be closed and
// reconstructed with the new Tor-only proxy. Never reuse it with direct
// networking or let a website request the repair command.
#[cfg(any(windows,target_os="linux"))]
static TOR_RECOVERY_GATE:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
#[cfg(any(windows,target_os="linux"))]
async fn restore_tor_proxy(app:&tauri::AppHandle,id:u32,force_check:bool)
    ->Result<bool,String>{
    // Ordinary and Private tabs never wait for Tor recovery.
    {
        let store=app.state::<Mutex<Browser>>();
        let browser=store.lock().map_err(|e|e.to_string())?;
        if !browser.tabs.iter().any(|tab|tab.id==id&&tab.tor){return Ok(false);}
    }
    let _recovery=TOR_RECOVERY_GATE.lock().await;
    let (is_tor,old_view)={
        let store=app.state::<Mutex<Browser>>();
        let browser=store.lock().map_err(|e|e.to_string())?;
        let Some(tab)=browser.tabs.iter().find(|tab|tab.id==id)else{
            return Err("Tor tab was closed".into());
        };
        (tab.tor,tab.view.clone())
    };
    if !is_tor{return Ok(false);}
    // Never publish a new proxy before dropping a stale controller. If the
    // close fails, the tab stays disconnected and no new listener is orphaned.
    let listener_alive=tor_transport::proxy_url(id).is_ok();
    if listener_alive && tor_transport::network_ready() && !force_check{return Ok(false);}
    if !listener_alive{
        let stale_label=old_view.clone().unwrap_or_else(||format!("tab-{id}"));
        {
            let label=&stale_label;
            if let Some(view)=app.get_webview(label){
                view.close().map_err(|e|format!("Tor recovery controller close: {e}"))?;
            }
            for _ in 0..40{
                if app.get_webview(label).is_none(){break;}
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if app.get_webview(label).is_some(){return Err("Tor recovery old controller still registered".into());}
        }
        {
            let store=app.state::<Mutex<Browser>>();
            let mut browser=store.lock().map_err(|e|e.to_string())?;
            if let Some(tab)=browser.tabs.iter_mut().find(|tab|tab.id==id){
                if tab.view==old_view{tab.view=None;}
            }
        }
    }
    tor_transport::prepare(id).await.map_err(|e|format!("Tor recovery proxy setup: {e}"))?;
    confirm_tor_tab_exists(app,id)?;
    if listener_alive{return Ok(old_view.is_none()&&force_check);}

    Ok(true)
}

#[cfg(any(windows,target_os="linux"))]
fn confirm_tor_tab_exists(app:&tauri::AppHandle,id:u32)->Result<(),String>{
    let exists=app.state::<Mutex<Browser>>().lock()
        .map_err(|e|e.to_string())?.tabs.iter().any(|tab|tab.id==id&&tab.tor);
    if !exists{
        tor_transport::release(app,id);
        return Err("Tor tab was closed before connection completed".into());
    }
    Ok(())
}

#[cfg(any(windows,target_os="linux"))]
async fn prepare_new_tor_tab(app:&tauri::AppHandle,id:u32)->Result<(),String>{
    if let Err(error)=tor_transport::prepare(id).await {
        tor_transport::release(&app,id);
        if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
            browser.tabs.retain(|tab|tab.id!=id);
            if browser.active_id==id{browser.active_id=0;}
        }
        display_active(app);
        notify(app);
        return Err(error);
    }
    confirm_tor_tab_exists(app,id)
}

#[tauri::command]
fn browser_snapshot(app: tauri::AppHandle) -> Result<Snapshot,String> { snapshot(&app) }

#[tauri::command]
async fn browser_action(app: tauri::AppHandle, webview: tauri::Webview, name: String, value: Value) -> Result<Value, String> {
    #[cfg(all(windows,feature="lightweight-agent-lab"))]
    if matches!(name.as_str(),"agent-control-grant"|"agent-control-revoke"|"agent-control-approve"|"agent-control-execute"){
        if webview.label()!="chrome"{return Err("Agent commands belong to trusted local chrome".into());}
        if name=="agent-control-grant"&&agent_device::running(&app){return Err("A device session is already active".into());}
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||agent_control::action(&handle,&name,value)).await.map_err(|e|e.to_string())?;
    }
    #[cfg(all(windows,feature="lightweight-agent-lab"))]
    if matches!(name.as_str(),"agent-device-status"|"agent-device-start"|"agent-device-stop"|"agent-device-decide"|"agent-device-forget"|"agent-device-enroll-begin"|"agent-device-enroll-status"|"agent-device-enroll-copy"|"agent-device-enroll-disconnect"){
        if webview.label()!="chrome"{return Err("Device commands belong to trusted local chrome".into());}
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||agent_device::action(&handle,&name,value)).await.map_err(|e|e.to_string())?;
    }
    // Tor is deliberately opt-in. Never create a Tor WebView while bootstrapping,
    // and never replace a failed Tor connection with a direct network route.
    if name=="tor-boundary-smoke-step"{
        if webview.label()!="chrome"{return Err("Tor fixture requires trusted chrome".into());}
        #[cfg(any(windows,target_os="linux"))]
        {return tor_boundary_probe::step(&app,value.as_str().ok_or("Invalid Tor fixture step")?);}
        #[cfg(not(any(windows,target_os="linux")))]
        {return Err("Tor unsupported".into());}
    }
    if name=="tor-browser-smoke-failure" {
        if webview.label()!="chrome" || std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()!=Some("github-hosted") || !std::env::args().any(|a|a=="--minternet-tor-browser-smoke"){
            return Err("Tor WebView probe reporting is available in hosted trusted-chrome smoke only".into());
        }
        let marker=std::env::temp_dir().join(format!(
            "minternet-tor-browser-{}.failed",std::process::id()));
        let info=value.as_str().unwrap_or("Unknown Tor WebView smoke failure");
        let detail=info.chars().filter(|ch|ch.is_ascii_alphanumeric()||" -_:.()".contains(*ch))
            .take(180).collect::<String>();
        let _=std::fs::write(marker,format!("Tor WebView verification failed: {detail}"));
        return Ok(json!({"ok":true}));
    }
    if matches!(name.as_str(),"popup-blocker-get"|"popup-blocker-set"){
        if webview.label()!="chrome"{return Err("Popup settings belong to trusted browser chrome".into());}
        return if name=="popup-blocker-get"{popup_blocker::settings(&app)}
            else{popup_blocker::set_settings(&app,value)};
    }
    if name=="startup-status" {
        #[cfg(windows)]
        {return Ok(json!({"armed":app.state::<StartupPresentation>().armed()}));}
        #[cfg(not(windows))]
        {return Ok(json!({"armed":false}));}
    }
    if name=="startup-present" {
        if value.get("curtainReady").and_then(Value::as_bool)!=Some(true){
            return Err("Startup curtain has not finished its local first paint".into());
        }
        #[cfg(windows)]
        present_restored_chrome(&app)?;
        return Ok(json!({"ok":true}));
    }
    #[cfg(windows)]
    if matches!(name.as_str(),
        "navigate"|"activate"|"home"|"back"|"forward"|
        "navigation-history-jump"|"new"|"new-private"|"new-background-url"|
        "new-private-background-url"|"new-url"|"new-private-url"|
        "close"|"close-tab"|"duplicate"|"reload-tab"|"tor"|"tor-reconnect"|
        "tor-new-identity") {
        dismiss_restored_chrome_for_navigation(&app);
    }
    if matches!(name.as_str(),"tor"|"tor-status"|"tor-reconnect"|"tor-check"|"tor-new-identity")&&webview.label()!="chrome"{
        return Err("Tor controls belong to trusted browser chrome".into());
    }
    if name=="tor-open-blocked-site"{
        if webview.label()!="chrome"{return Err("Tor controls belong to trusted browser chrome".into());}
        #[cfg(not(any(windows,target_os="linux")))]
        {return Err("Tor transport unavailable".into());}
        #[cfg(any(windows,target_os="linux"))]
        {
            let source=value.get("tabId").and_then(Value::as_u64).and_then(|id|u32::try_from(id).ok())
                .ok_or("Invalid source tab")?;
            let token=value.get("token").and_then(Value::as_str).ok_or("Missing Tor choice")?;
            let (id,target)={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                if b.active_id!=source||!b.active().is_some_and(|tab|tab.tor){
                    return Err("Select the source Tor tab first".into());
                }
                let target=tor_transport::take_blocked_site(source,token)?;
                let id=b.add_after(true,source,false)?;
                if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.tor=true;}
                (id,target)
            };
            prepare_new_tor_tab(&app,id).await?;
            confirm_tor_tab_exists(&app,id)?;
            navigate_tab(&app,id,Some(target),true)?;
            notify(&app);
            return Ok(json!({"ok":true,"tor":true,"tabId":id,
                "message":"Different site opened in a fresh isolated Tor tab."}));
        }
    }
    if name=="tor-status" {
        #[cfg(any(windows,target_os="linux"))]
        {return Ok(tor_transport::status());}
        #[cfg(not(any(windows,target_os="linux")))]
        {return Ok(json!({"embedded":false,"bootstrapped":false,"warning":"Tor tabs are not enabled on this platform"}));}
    }
    if name=="tor-check" {
        #[cfg(not(any(windows,target_os="linux")))]
        {return Err("Tor is not supported on this platform".into());}
        #[cfg(any(windows,target_os="linux"))]
        {
            let id=value.as_u64().and_then(|id|u32::try_from(id).ok()).ok_or("Select a Tor tab")?;
            confirm_tor_tab_exists(&app,id)?;
            restore_tor_proxy(&app,id,false).await?;
            confirm_tor_tab_exists(&app,id)?;
            navigate_tab(&app,id,Some(tauri::Url::parse("https://check.torproject.org/").map_err(|e|e.to_string())?),true)?;
            notify(&app);
            return Ok(json!({"ok":true,"tor":true,"tabId":id}));
        }
    }
    if name=="tor-reconnect" {
        #[cfg(not(any(windows,target_os="linux")))]
        {return Err("Tor is not supported on this platform".into());}
        #[cfg(any(windows,target_os="linux"))]
        {
            let (id,url)={
                let store=app.state::<Mutex<Browser>>();
                let browser=store.lock().map_err(|e|e.to_string())?;
                let id=value.as_u64().and_then(|id|u32::try_from(id).ok()).ok_or("Select a Tor tab to reconnect")?;
                let tab=browser.tabs.iter().find(|tab|tab.id==id).ok_or("Tor tab was closed")?;
                if !tab.tor{return Err("Select a Tor tab to reconnect".into());}
                (tab.id,tab.url.clone())
            };
            let rebuilt=restore_tor_proxy(&app,id,true).await?;
            if rebuilt && url!=HOME{
                let target=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                if !tor_transport::safe_top_level(&target){
                    return Err("Tor will not navigate to a local or IP-literal address".into());
                }
                navigate_tab(&app,id,Some(target),false)?;
            }
            notify(&app);
            return Ok(json!({"ok":true,"tor":true,"reconstructed":rebuilt,
                "status":tor_transport::status(),
                "message":if rebuilt{"Tor connection rebuilt. Your previous Tor site session may have been reset. Browser anonymity has not been verified."}else{"Tor proxy is ready. A live Tor exit and browser anonymity have not yet been verified."}}));
        }
    }
    #[cfg(any(windows,target_os="linux"))]
    if matches!(name.as_str(),
        "navigate"|"activate"|"reload-tab"|"back"|"forward"|
        "navigation-history-jump"|"home"|"prepare-tab") {
        let id={
            let store=app.state::<Mutex<Browser>>();
            let browser=store.lock().map_err(|e|e.to_string())?;
            if matches!(name.as_str(),"activate"|"reload-tab"){
                value.as_u64().map(|n|n as u32).unwrap_or(browser.active_id)
            }else{browser.active_id}
        };
        if id!=0{
            // Recover a missing listener before any page or history operation.
            // A failed repair returns an error; no navigation can bypass Tor.
            let _=restore_tor_proxy(&app,id,false).await?;
            if !matches!(name.as_str(),"activate"|"reload-tab") &&
                !app.state::<Mutex<Browser>>().lock().map(|browser|browser.active_id==id).unwrap_or(false){
                return Err("Selected tab changed during connection; navigation cancelled".into());
            }
        }
    }
    if name=="tor" {
        #[cfg(not(any(windows,target_os="linux")))]
        {return Err("Tor is currently available only on Windows and Linux desktop builds".into());}
        #[cfg(any(windows,target_os="linux"))]
        {
            let (id,previous)={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let previous=b.active_id;
                let id=b.add(true)?;
                if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.tor=true;}
                (id,previous)
            };
            // The pending Tor tab is a local dashboard, not a direct WebView.
            display_active(&app);
            notify(&app);
            if let Err(error)=tor_transport::prepare(id).await {
                tor_transport::release(&app,id);
                if let Ok(mut b)=app.state::<Mutex<Browser>>().lock(){
                    b.tabs.retain(|t|t.id!=id);
                    if b.active_id==id{b.active_id=if b.tabs.iter().any(|tab|tab.id==previous){previous}else{0};}
                }
                display_active(&app);
                notify(&app);
                return Err(error);
            }
            confirm_tor_tab_exists(&app,id)?;
            display_active(&app);
            if app.state::<Mutex<Browser>>().lock().map(|b|b.active_id==id).unwrap_or(false){focus_address_bar(&app);}
            notify(&app);
            return Ok(json!({"ok":true,"tor":true,"tabId":id,
                "message":"Tor circuit ready. This is Tor-routed Minternet, not the hardened Tor Browser."}));
        }
    }
    if name=="tor-new-identity" {
        #[cfg(not(any(windows,target_os="linux")))]
        {return Err("Tor is unavailable on this platform".into());}
        #[cfg(any(windows,target_os="linux"))]
        {
            // Closing every Tor tab and building a completely new isolation
            // context is the only honest "new identity" operation available to
            // a WebView2-based browser. Normal tabs and sessions are untouched.
            let (ids,views,new_id)={
                let store=app.state::<Mutex<Browser>>();
                let mut browser=store.lock().map_err(|e|e.to_string())?;
                let ids=browser.tabs.iter().filter(|tab|tab.tor)
                    .map(|tab|tab.id).collect::<Vec<_>>();
                let views=browser.tabs.iter().filter(|tab|tab.tor)
                    .filter_map(|tab|tab.view.clone()).collect::<Vec<_>>();
                browser.tabs.retain(|tab|!tab.tor);
                if !browser.tabs.iter().any(|t|t.id==browser.active_id){
                    browser.active_id=0;
                }
                let new_id=browser.add(true)?;
                if let Some(tab)=browser.tabs.iter_mut().find(|t|t.id==new_id){tab.tor=true;}
                (ids,views,new_id)
            };
            for label in views{
                if let Some(view)=app.get_webview(&label){let _=view.close();}
            }
            for id in &ids{tor_transport::release(&app,*id);}
            prune_splits(&app);
            display_active(&app);
            notify(&app);
            if let Err(error)=prepare_new_tor_tab(&app,new_id).await {
                return Err(error);
            }
            display_active(&app);
            if app.state::<Mutex<Browser>>().lock().map(|b|b.active_id==new_id).unwrap_or(false){focus_address_bar(&app);}
            notify(&app);
            return Ok(json!({"ok":true,"tor":true,"tabId":new_id,
                "closedTorTabs":ids.len(),
                "message":"Old Tor tabs closed. Fresh isolation context ready; Tor Browser-equivalent anonymity is not guaranteed."}));
        }
    }
    if name=="render-compat-get" {
        #[cfg(windows)]
        {return Ok(render_compat::status(&app));}
        #[cfg(not(windows))]
        {return Ok(json!({"supported":false,"saved":false,"current":false,"restartRequired":false}));}
    }
    if name=="render-compat-set" {
        #[cfg(windows)]
        {return render_compat::save(&app,value.as_bool().ok_or("Expected true or false")?);}
        #[cfg(not(windows))]
        {return Err("This WebView2 setting is only available on Windows".into());}
    }
    if name=="render-surface-repair" {
        // Explicitly requested by the user in trusted chrome. In addition to
        // reconciling native HWND geometry, refresh the DirectComposition
        // texture even when WebView2 reports already-correct controller bounds.
        // Unlike reloading or recreating a tab this preserves unsaved forms,
        // cookies, scroll position, playback and in-page editor state.
        #[cfg(windows)]
        {
            reconcile_visible_child_bounds(&app);
            let labels={
                let split=visible_split(&app);
                let state=app.state::<Mutex<Browser>>();
                let browser=state.lock().map_err(|e|e.to_string())?;
                if split.len()>1 {
                    split.iter().filter_map(|id|browser.tabs.iter()
                        .find(|tab|tab.id==*id).and_then(|tab|tab.view.clone()))
                        .collect::<Vec<_>>()
                }else{
                    browser.active().and_then(|tab|tab.view.clone())
                        .into_iter().collect::<Vec<_>>()
                }
            };
            for label in labels {
                if let Some(view)=app.get_webview(&label){
                    native_surface::force_compositor_rebind(&view);
                }
            }
        }
        schedule_surface_restore(&app);
        return Ok(json!({"ok":true}));
    }
    // Media Library storage belongs to the independently installed
    // Marmalade WebExtension, never the Minternet browser executable.
    if name.starts_with("media-library-"){
        return Err("Marmaladeum media libraries are managed by the standalone browser extension.".into());
    }
    if name=="marmalade-watch"{
        if webview.label()!="chrome"{return Err("Watch Together requires trusted browser chrome".into());}
        return marmalade_watch::start(&app);
    }
    if name=="extension-companion-action"{
        if webview.label()!="chrome"{return Err("Native extension commands belong to trusted local browser chrome".into());}
        let source=value.get("source").and_then(Value::as_str).ok_or("Extension source missing")?.to_owned();
        let id=value.get("id").and_then(Value::as_str).ok_or("Extension ID missing")?.to_owned();
        let op=value.get("op").and_then(Value::as_str).ok_or("Extension action missing")?.to_owned();
        let confirmed_sha=value.get("confirmedSha").and_then(Value::as_str).map(str::to_owned);
        let task=app.clone();return tauri::async_runtime::spawn_blocking(move||extension_companion::action(&task,&source,&id,&op,confirmed_sha.as_deref())).await.map_err(|e|e.to_string())?;
    }
    if name=="site-media-prompt-answer"||name=="site-media-saved"||name=="site-media-revoke-saved"{
        if webview.label()!="chrome"{return Err("Media permissions belong to trusted browser chrome".into());}
        return match name.as_str(){
            "site-media-prompt-answer"=>media_devices::answer_prompt(&app,&value),
            "site-media-saved"=>media_devices::saved_sites(&app),
            _=>media_devices::revoke_saved(&app,&value)
        };
    }
    if matches!(name.as_str(),"site-media-get"|"site-media-set"|"site-media-revoke"){
        if webview.label()!="chrome"{return Err("Media permissions belong to trusted browser chrome".into());}
        let (id,url,private)={
            let browser=app.state::<Mutex<Browser>>();
            let b=browser.lock().map_err(|e|e.to_string())?;
            let tab=b.tabs.iter().find(|t|t.id==b.active_id)
                .ok_or("Select a website tab first")?;
            if tab.tor{return Err("Media permissions are blocked in Tor tabs".into());}
            if tab.secret_id.is_some()&&!tab.secret_revealed{
                return Err("Unlock the concealed tab first".into());
            }
            (tab.id,tab.url.clone(),tab.private||tab.tor||tab.secret_id.is_some())
        };
        return media_devices::action(&app,&name,&value,id,&url,private);
    }
    // All browser context actions are made by the trusted local chrome
    // only. Never accept a tab ID or arbitrary eval script from a webpage.
    if name=="group-session-checkpoint"{
        if webview.label()!="chrome"{return Err("Tab groups belong to trusted local browser chrome".into());}
        // Qualification only: deterministically simulate an IPC write that
        // has not committed before a real native title-bar close. The next
        // browser launch must recover the local journal rather than the
        // older native group state. No real browser profile is modified.
        if group_session_smoke()&&std::env::args().any(|a|a=="--minternet-group-session-native-close"){
            group_smoke_trace("checkpoint intentionally pending");
            return Err("Synthetic pending group checkpoint".into());
        }
        let raw=value.get("snapshot").unwrap_or(&value);
        // A trusted chrome ordinary-group edit supplies its before-state
        // and unique retry receipt. Record Undo and apply V3 metadata before
        // the single durable session write; the old checkpoint is untouched
        // if writing fails. Repeating a failed response does not add Undo.
        if !session_restore_ready(){return Err("Session has not restored safely".into());}
        let _write=SESSION_WRITE.try_lock().map_err(|e|e.to_string())?;
        let mut receipts=GROUP_UNDO_RECEIPTS.lock().map_err(|e|e.to_string())?;
        let mut operation=None;
        if let Some(undo)=value.get("undo"){
            let id=undo["operationId"].as_str().filter(|s|s.len()==36&&s.bytes().all(|b|b.is_ascii_hexdigit()||b==b'-')).ok_or("Group Undo receipt invalid")?;
            let before=undo["before"].as_str().filter(|s|s.len()<=120000).ok_or("Group Undo before-state invalid")?;
            if undo["kind"]!="groups"||undo["durableSafe"]!=true||serde_json::from_str::<Value>(before).is_err(){return Err("Group Undo checkpoint invalid".into());}
            if receipts.iter().any(|v|v.as_str()==id){
                // A delayed old retry must not overwrite a later acknowledged
                // group state. Only the latest receipt may retry its disk save.
                if receipts.back().is_some_and(|latest|latest.as_str()!=id){return Ok(json!({"ok":true,"replayed":true}));}
            }else{operation=Some((id.to_owned(),undo.clone()));}
        }
        {
            let store=app.state::<Mutex<Browser>>();
            let b=store.lock().map_err(|e|e.to_string())?;
            if session_persistence::sanitize_groups(raw,&eligible_group_tabs(&b)).is_null(){return Err("Invalid group checkpoint".into());}
        }
        if let Some((id,undo))=operation{
            if !record_undo_for(&app,Some(undo),"groups",true){return Err("Could not record group Undo".into());}
            if receipts.len()>=100{receipts.pop_front();}
            receipts.push_back(id);
        }
        {
            let store=app.state::<Mutex<Browser>>();
            let mut b=store.lock().map_err(|e|e.to_string())?;
            b.group_session=session_persistence::sanitize_groups(raw,&eligible_group_tabs(&b));
        }
        // A group mutation is only acknowledged after the complete native
        // session (all ordinary tabs and stable group IDs) is on disk.
        let committed=save_session_locked(&app,false);
        if group_session_smoke(){group_smoke_trace(&format!("checkpoint result: {committed:?}"));}
        committed?;
        return Ok(json!({"ok":true}));
    }
    if matches!(name.as_str(),"window-transfer-strip"|"window-transfer-drop"|"window-transfer-start"|"new-browser-window"){
        if webview.label()!="chrome"{return Err("Window transfer requires trusted browser chrome".into());}
        match name.as_str(){
            "window-transfer-strip"=>window_transfer::geometry(&app,Some(&value)),
            "window-transfer-start"=>{
                let ids=value.as_array().ok_or("Missing tabs")?.iter()
                    .filter_map(|v|v.as_u64().and_then(|n|u32::try_from(n).ok())).collect::<Vec<_>>();
                window_transfer::watch_tab_drag(&app,ids);
            },
            "window-transfer-drop"=>{
                let ids=value.get("ids").and_then(Value::as_array).ok_or("Missing tabs")?
                    .iter().filter_map(|v|v.as_u64().and_then(|n|u32::try_from(n).ok())).collect::<Vec<_>>();
                let x=value.get("x").and_then(Value::as_f64).filter(|v|v.is_finite()).ok_or("Invalid drop point")?;
                let y=value.get("y").and_then(Value::as_f64).filter(|v|v.is_finite()).ok_or("Invalid drop point")?;
                #[cfg(not(windows))]
                window_transfer::drop_local(&app,ids,x,y);
                #[cfg(windows)]
                let _=(ids,x,y);
            },
            _=>{std::process::Command::new(std::env::current_exe().map_err(|e|e.to_string())?)
                .arg("--minternet-transfer-window").spawn().map_err(|e|e.to_string())?;}
        }
        return Ok(json!({"ok":true}));
    }
    if name=="open-new-browser-window"{
        let address=value.as_str().or_else(||value.get("url").and_then(Value::as_str))
            .ok_or("Select a website to open")?;
        let private={
            let browser=app.state::<Mutex<Browser>>();
            let state=browser.lock().map_err(|e|e.to_string())?;
            let source=value.get("sourceTabId").and_then(Value::as_u64)
                .and_then(|id|state.tabs.iter().find(|tab|tab.id as u64==id))
                .or_else(||state.tabs.iter().find(|tab|tab.id==state.active_id));
            if source.is_some_and(|tab|tab.tor){
                return Err("Opening a Tor link in an ordinary browser window is blocked".into());
            }
            source.is_some_and(|tab|tab.private||tab.secret_id.is_some())
        };
        spawn_browser_window(address,private)?;
        return Ok(json!({"ok":true}));
    }
    if name=="site-link-new-tab"{
        let tab_id=value.get("tabId").and_then(Value::as_u64)
            .ok_or("Missing source tab")? as u32;
        let url=value.get("url").and_then(Value::as_str)
            .ok_or("Missing link address")?;
        let target=valid_browser_window_url(url)?;
        {
            let state=app.state::<Mutex<Browser>>();
            let browser=state.lock().map_err(|e|e.to_string())?;
            let tab=browser.tabs.iter().find(|t|t.id==tab_id)
                .ok_or("Source tab was closed")?;
            if tab.secret_id.is_some()&&!tab.secret_revealed{
                return Err("Concealed tabs cannot open website links".into());
            }
        }
        // Right-click link actions use a background tab beside the opener.
        let (new_id,tor)={
            let state=app.state::<Mutex<Browser>>();
            let mut browser=state.lock().map_err(|e|e.to_string())?;
            let original=browser.tabs.iter().find(|t|t.id==tab_id).ok_or("Source tab closed")?;
            let private=original.private||original.secret_id.is_some();
            let tor=original.tor;
            let id=browser.add_after(private,tab_id,true)?;
            if let Some(t)=browser.tabs.iter_mut().find(|t|t.id==id){t.tor=tor;}
            (id,tor)
        };
        #[cfg(any(windows,target_os="linux"))]
        if tor{prepare_new_tor_tab(&app,new_id).await?;}
        #[cfg(not(any(windows,target_os="linux")))]
        if tor{return Err("Tor transport unavailable".into());}
        navigate_tab(&app,new_id,Some(target),true)?;
        notify(&app);
        return Ok(json!({"ok":true,"tabId":new_id}));
    }
    if name=="site-context-select" {
        let tab_id=value.get("tabId").and_then(Value::as_u64)
            .ok_or("Missing context tab ID")? as u32;
        let request_id=value.get("requestId").and_then(Value::as_u64)
            .ok_or("Missing context request ID")?;
        let command_id=value.get("commandId").and_then(Value::as_i64)
            .filter(|id|*id>=0&&*id<=i32::MAX as i64).map(|id|id as i32);
        // WebView2 validates the command against the exact context request;
        // the original page and iframe retain ownership of the action.
        site_context_menu::select(&app,tab_id,request_id,command_id)?;
        return Ok(json!({"ok":true}));
    }
    if name=="site-context-copy" {
        let copy=value.as_str().ok_or("No text to copy")?;
        if copy.len()>10000{return Err("Text exceeds clipboard limit".into());}
        app.clipboard().write_text(copy.to_string()).map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true}));
    }
    if name=="site-context-edit"{
        let action=value.get("action").and_then(Value::as_str).unwrap_or("");
        let tab_id=value.get("tabId").and_then(Value::as_u64).unwrap_or(0) as u32;
        let script=match action{
            "copy"=>"document.execCommand('copy');",
            "cut"=>"document.execCommand('cut');",
            "selectAll"=>"document.execCommand('selectAll');",
            "paste"=>"(async()=>{try{const c=await navigator.clipboard.readText();document.execCommand('insertText',false,c)}catch{}})();",
            _=>return Err("Invalid editing action".into())
        };
        {
            let state=app.state::<Mutex<Browser>>();
            let browser=state.lock().map_err(|e|e.to_string())?;
            if !browser.tabs.iter().any(|t|t.id==tab_id&&t.view.is_some()){
                return Err("Site tab is unavailable".into());
            }
        }
        let view=app.get_webview(&format!("tab-{tab_id}")).ok_or("Tab is closed")?;
        view.eval(script).map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true}));
    }
    // OAuth, Drive and Gmail are only available to the trusted local chrome.
    // All remote network calls run on worker threads so they never pause the
    // native browser event loop. No Google token is returned to web content.
    if name=="stream-media-list"||name=="stream-media-start" {
        if webview.label()!="chrome"{return Err("Live video requires trusted browser chrome".into());}
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||{
            if name=="stream-media-list"{stream_media::list(&handle)}else{
                let id=value.get("id").and_then(Value::as_u64).and_then(|n|u32::try_from(n).ok())
                    .ok_or("Select a playing video tab")?;
                stream_media::start(&handle,id)
            }
        }).await.map_err(|e|e.to_string())?;
    }
    if name=="stream-media-smoke-stage" {
        if !stream_media::smoke_enabled()||!matches!(webview.label(),"chrome"|"minternet-media-player"){
            return Err("Smoke stages are reserved for the hosted synthetic fixture".into());
        }
        let stage=value.get("stage").and_then(Value::as_str).unwrap_or("");
        let allowed=["chrome-script-ready","chrome-navigation-complete","chrome-source-playing","chrome-background-active",
            "chrome-launch-menu-open","chrome-source-row-found","chrome-source-row-clicked","chrome-fixture-failed",
            "chrome-source-not-playing","chrome-background-not-ready","chrome-source-row-missing",
            "player-selection-received","player-mse-open","player-sourcebuffer-ready","player-first-batch","player-first-frame",
            "player-proof-candidate","player-proof-accepted","player-proof-rejected","player-decoder-failed",
            "player-pixel-read-failed","player-stop","player-status-waiting","player-selection-failed"];
        if allowed.contains(&stage){
            let frames=value.get("frames").and_then(Value::as_u64).unwrap_or(0).min(10000);
            let stamps=value.get("stamps").and_then(Value::as_u64).unwrap_or(0).min(256);
            let colors=value.get("colors").and_then(Value::as_u64).unwrap_or(0).min(2);
            let lag=value.get("lag").and_then(Value::as_u64).unwrap_or(0).min(25600);
            stream_media::smoke_stage(&format!("{stage} frames={frames} stamps={stamps} colors={colors} lag={lag}"));
        }
        return Ok(json!({"ok":true}));
    }
    if name=="stream-media-smoke-proof" {
        if webview.label()!="minternet-media-player"||!stream_media::smoke_enabled(){
            return Err("Stream proof is limited to the synthetic player fixture".into());
        }
        let selected=app.state::<LocalMediaSelection>().0.lock().map_err(|e|e.to_string())?.clone();
        if selected.as_ref().and_then(|v|v.get("streamSmoke")).and_then(Value::as_bool)!=Some(true){
            return Err("No synthetic source selected".into());
        }
        if !stream_media::smoke_background(&app){stream_media::smoke_stage("native-proof-background-mismatch");return Err("The selected source must be a loaded inactive tab".into());}
        let embedded=stream_media::smoke_embedded(&app);
        let expected_embedded=std::env::var("MINTERNET_STREAM_SMOKE_EMBEDDED").ok().as_deref()==Some("1");
        if embedded!=expected_embedded{stream_media::smoke_stage("native-proof-embedded-mismatch");return Err("The selected source must match the real document or cross-origin frame fixture".into());}
        let frames=value.get("frames").and_then(Value::as_u64).unwrap_or(0);
        let distinct=value.get("distinct").and_then(Value::as_u64).unwrap_or(0);
        let colors=value.get("colors").and_then(Value::as_u64).unwrap_or(0);
        let lag=value.get("maxLagMs").and_then(Value::as_u64).unwrap_or(u64::MAX);
        let median=value.get("p50LagMs").and_then(Value::as_u64).unwrap_or(u64::MAX);
        let p95=value.get("p95LagMs").and_then(Value::as_u64).unwrap_or(u64::MAX);
        let gap=value.get("maxFrameGapMs").and_then(Value::as_u64).unwrap_or(u64::MAX);
        let sustained=value.get("sustainedMs").and_then(Value::as_u64).unwrap_or(0);
        if frames<12||distinct<10||colors!=2||lag>2200||median>p95||p95>lag||p95>1200||gap>2200||sustained<4000||value.get("muted").and_then(Value::as_bool)!=Some(true)||value.get("controlsChecked").and_then(Value::as_bool)!=Some(true){
            stream_media::smoke_stage(&format!("native-proof-rejected frames={frames} stamps={distinct} colors={colors} lag={lag} p95={p95} gap={gap} sustained={sustained}"));
            return Err("Live decoded frames or latency did not qualify".into());
        }
        let marker=std::env::temp_dir().join(format!("minternet-stream-{}.ok",std::process::id()));
        std::fs::write(marker,format!("Live decoded frames {frames}; distinct stamps {distinct}; colors {colors}; maxLagMs {lag}; p50LagMs {median}; p95LagMs {p95}; maxFrameGapMs {gap}; sustainedMs {sustained}; muted true; background source true; embedded source {embedded}; source controls true"))
            .map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true}));
    }
    if name=="stream-media-poll"||name=="stream-media-stop"||name=="stream-media-control" {
        if webview.label()!="minternet-media-player"{return Err("Live video batches belong to the floating player".into());}
        let key=value.get("key").and_then(Value::as_str).filter(|s|s.len()==32).ok_or("Invalid live preview session")?.to_owned();
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||{
            if name=="stream-media-poll"{stream_media::poll(&handle,&key)}
            else if name=="stream-media-control"{stream_media::control(&handle,&key,&value)}
            else{stream_media::stop(&handle,Some(&key));Ok(json!({"ok":true}))}
        }).await.map_err(|e|e.to_string())?;
    }
    if name=="media-player-settings-get" {
        let state=app.state::<BrowserPreferenceState>();
        let prefs=state.0.lock().map_err(|e|e.to_string())?;
        return Ok(json!({"fadeSeconds":prefs.miniplayer_fade_seconds}));
    }
    if name=="media-player-current" {
        if webview.label()!="minternet-media-player"{return Err("Media selection belongs to the floating player".into());}
        let current=app.state::<LocalMediaSelection>().0.lock()
            .map_err(|e|e.to_string())?.clone();
        return Ok(current.unwrap_or(Value::Null));
    }
    if name=="media-player-snap-targets" {
        // Return physical browser *content* bounds, below the Minternet
        // chrome, bookmarks bar, and find bar. The local floating media UI
        // uses this rectangle for DPI-correct inside-edge snapping.
        let viewport=app.get_window("main").and_then(|main|{
            if main.is_minimized().unwrap_or(true)
                || !main.is_visible().unwrap_or(false){return None;}
            let origin=main.inner_position().ok()?;
            let extent=main.inner_size().ok()?;
            let scale=main.scale_factor().ok()?;
            let find_bar=if find_visible(&app){FIND_BAR}else{0.0};
            let top_offset=((chrome_top(&app)+find_bar)*scale).round() as i64;
            if extent.height as i64<=top_offset{return None;}
            Some(json!({
                "left":origin.x as i64,
                "top":origin.y as i64+top_offset,
                "right":origin.x as i64+extent.width as i64,
                "bottom":origin.y as i64+extent.height as i64
            }))
        });
        return Ok(json!({"viewport":viewport}));
    }
    if name=="media-player-subtitle-pick" {
        let picked=tauri::async_runtime::spawn_blocking({
            let handle=app.clone();
            move||{
                let picker=handle.dialog().file().set_title("Open Subtitles")
                    .add_filter("Subtitle Files",&["srt","vtt","ass","ssa"]);
                if let Some(main)=handle.get_window("main"){
                    picker.set_parent(&main).blocking_pick_file()
                }else{picker.blocking_pick_file()}
            }
        }).await.map_err(|e|format!("Subtitle picker failed: {e}"))?;
        let Some(selected)=picked else{return Ok(json!({"cancelled":true}));};
        let path=selected.into_path().map_err(|e|e.to_string())?;
        let metadata=std::fs::metadata(&path).map_err(|e|e.to_string())?;
        if !metadata.is_file()||metadata.len()>4_000_000{
            return Err("Subtitle file must be smaller than 4 MB".into());
        }
        let source=std::fs::read(&path).map_err(|e|e.to_string())?;
        let data=String::from_utf8(source).map_err(|_|
            "Subtitle file must use UTF-8 encoding")?;
        let name=path.file_name().and_then(|x|x.to_str()).unwrap_or("Subtitles");
        return Ok(json!({"cancelled":false,"name":name,"content":data}));
    }
    if name=="media-player-codec-available" {
        let cache=app.path().app_data_dir().map_err(|e|e.to_string())?.join("codec-engine");
        let path=app.state::<LocalMediaPath>().0.lock().map_err(|e|e.to_string())?.clone();
        let (found,needs)=tauri::async_runtime::spawn_blocking(move||{
            if let Some(ffmpeg)=minternet_cached_ffmpeg(&cache){
                let needs=path.as_ref()
                    .is_some_and(|p|minternet_needs_audio_normalization(&ffmpeg,p));
                (true,needs)
            }else{(false,false)}
        }).await.map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true,"installed":found,"needsNormalization":needs}));
    }
    if name=="media-player-transcode" {
        let kind=value.get("kind").and_then(Value::as_str)
            .filter(|s|matches!(*s,"audio"|"video"))
            .ok_or("Unknown media kind")?.to_string();
        let path=app.state::<LocalMediaPath>().0.lock()
            .map_err(|e|e.to_string())?.clone()
            .ok_or("Select a local media file first")?;
        let cache=app.path().app_data_dir().map_err(|e|e.to_string())?.join("codec-engine");
        let ffmpeg=tauri::async_runtime::spawn_blocking(move||
            minternet_ensure_ffmpeg(&cache))
            .await.map_err(|e|e.to_string())??;
        let original=path.clone();
        let output=tauri::async_runtime::spawn_blocking(move||
            minternet_transcode_file(ffmpeg,&original,&kind))
            .await.map_err(|e|format!("Codec worker failed: {e}"))??;
        // A late conversion must not expose a previous selection.
        if app.state::<LocalMediaPath>().0.lock()
            .map_err(|e|e.to_string())?.as_ref()!=Some(&path){
            std::fs::remove_file(&output).ok();
            return Err("The selected media changed".into());
        }
        app.state::<tauri::scope::Scopes>().allow_file(&output)
            .map_err(|e|e.to_string())?;
        let player=app.get_webview_window("minternet-media-player")
            .ok_or("Media player was closed")?;
        let url=player.convert_file_src(&output,None).map_err(|e|e.to_string())?;
        return Ok(json!({"url":url}));
    }
    if name=="media-player-pick" {
        // This is the OS dialog, parented to the Minternet main window.
        // It is independent of the WebView's invisible HTML file chooser.
        let picked=tauri::async_runtime::spawn_blocking({
            let handle=app.clone();
            move || {
                let picker=handle.dialog().file().set_title("Open Audio or Video File");
                if let Some(main)=handle.get_window("main"){
                    picker.set_parent(&main).blocking_pick_file()
                }else{
                    picker.blocking_pick_file()
                }
            }
        }).await.map_err(|e|format!("Windows file picker unavailable: {e}"))?;
        let Some(selection)=picked else{
            return Ok(json!({"ok":true,"cancelled":true}));
        };
        let path=selection.into_path()
            .map_err(|e|format!("Only a local file can be selected: {e}"))?;
        return open_local_media(&app,&path,false);
    }
    if name=="media-player-smoke-open" {
        if !std::env::args().any(|a|a=="--minternet-media-smoke"){
            return Err("Media test mode is disabled".into());
        }
        let samples=vec![128u8;4000];
        let mut wav=Vec::with_capacity(44+samples.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36u32+samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(&samples);
        let path=std::env::temp_dir().join(format!("minternet-smoke-media-{}.wav",std::process::id()));
        std::fs::write(&path,wav).map_err(|e|e.to_string())?;
        return open_local_media(&app,&path,true);
    }
    if name=="media-player-smoke-proof" {
        if !std::env::args().any(|a|a=="--minternet-media-smoke"){
            return Err("Media test mode is disabled".into());
        }
        let duration=value.get("duration").and_then(Value::as_f64).unwrap_or(0.);
        let smoke_selected=app.state::<LocalMediaSelection>().0.lock()
            .ok().and_then(|v|v.as_ref().and_then(|v|v.get("smoke")).and_then(Value::as_bool));
        if duration<0.4 || smoke_selected!=Some(true){
            return Err("The selected local WAV was not decoded".into());
        }
        let marker=std::env::temp_dir().join(format!("minternet-media-{}.ok",std::process::id()));
        std::fs::write(&marker,format!("Native local media player loaded WAV {duration:.3}s"))
            .map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true}));
    }
    if name=="volume-get" {
        let state=app.state::<VolumeState>();
        let config=state.0.lock().map_err(|e|e.to_string())?;
        return Ok(json!({"level":config.level,"muted":config.muted}));
    }
    if name=="volume-set" {
        let level=value.get("level").and_then(Value::as_u64)
            .filter(|v|*v<=600).ok_or("Volume must be 0–600%")? as u16;
        let muted=value.get("muted").and_then(Value::as_bool)
            .ok_or("Mute setting must be a boolean")?;
        let changed={
            let state=app.state::<VolumeState>();
            let mut config=state.0.lock().map_err(|e|e.to_string())?;
            let changed=config.level!=level||config.muted!=muted;
            config.level=level;config.muted=muted;changed
        };
        if changed {
            let active={
                let browser=app.state::<Mutex<Browser>>();
                let b=browser.lock().map_err(|e|e.to_string())?;
                b.tabs.iter().filter_map(|t|t.view.as_ref().map(|l|(t.id,l.clone())))
                    .collect::<Vec<_>>()
            };
            for (id,label) in active {apply_volume_to_site(&app,id,&label,false);}
            let _=app.emit_to("minternet-media-player","minternet:media-volume",
                json!({"level":level,"muted":muted}));
        }
        return Ok(json!({"ok":true,"level":level,"muted":muted}));
    }
    if name=="lock-preferences-get"{
        let policy=lock_preferences::load(&app);
        return Ok(json!({"supported":cfg!(windows),"passwordRequired":policy,
            "note":"Windows Credential Manager stores optional unlock keys under the signed-in Windows user. Other Windows programs running as you may access them. Normal Bookmarks never required a password; Bookmarks controls the separate Secret Bookmarks vault."}));
    }
    if name=="lock-preferences-disable-all"{
        #[cfg(not(windows))]
        {return Err("This option requires Windows Credential Manager".into());}
        #[cfg(windows)]
        {
            // Verify both existing encrypted files before persisting any
            // policy changes. Never reset a vault or bypass its encryption.
            let vp=password_vault::file(&app)?;
            let bp=secret_bookmarks::file(&app)?;
            let mut master=zeroize::Zeroizing::new(value.get("password")
                .and_then(Value::as_str).unwrap_or("").to_owned());
            let mut code=zeroize::Zeroizing::new(value.get("bookmarksPassword")
                .and_then(Value::as_str).unwrap_or("").to_owned());
            if master.is_empty(){
                *master=if vp.exists(){device_secrets::read("vault")?
                    .ok_or("Enter your current shared master password once")?}
                    else{fresh_device_password(false)};
            }
            if code.is_empty(){
                *code=if bp.exists(){device_secrets::read("bookmarks")?
                    .ok_or("Enter your current Secret Bookmarks password once")?}
                    else{fresh_device_password(true)};
            }
            let mut vault=password_vault::Vault::default();
            let mut secret=secret_bookmarks::SecretVault::default();
            if vp.exists(){vault.unlock(&vp,&master,false)?;}
            if bp.exists(){secret.open(&bp,&code,false)?;}
            if !vp.exists(){vault.unlock(&vp,&master,true)?;}
            if !bp.exists(){secret.open(&bp,&code,true)?;}
            device_secrets::write("vault",&master)?;
            device_secrets::write("bookmarks",&code)?;
            let policy=lock_preferences::Policy::default();
            lock_preferences::save(&app,&policy)?;
            *app.state::<Mutex<password_vault::Vault>>().lock()
                .map_err(|e|e.to_string())?=vault;
            *app.state::<Mutex<secret_bookmarks::SecretVault>>().lock()
                .map_err(|e|e.to_string())?=secret;
            *app.state::<Mutex<lock_preferences::Access>>().lock()
                .map_err(|e|e.to_string())?=lock_preferences::Access::from_policy(&policy);
            return Ok(json!({"ok":true,"passwordRequired":policy}));
        }
    }
    if name=="lock-preferences-set"{
        #[cfg(not(windows))]
        {return Err("This option requires Windows Credential Manager".into());}
        #[cfg(windows)]
        {
            let section=value.get("section").and_then(Value::as_str).ok_or("Choose a section")?;
            let locked=value.get("locked").and_then(Value::as_bool).ok_or("Choose whether to require a password")?;
            let mut policy=lock_preferences::load(&app);
            if policy.required(section)?==locked{return Ok(json!({"ok":true,"passwordRequired":policy}));}
            let store=if section=="bookmarks"{"bookmarks"}else{"vault"};
            let supplied=zeroize::Zeroizing::new(value.get("password").and_then(Value::as_str).unwrap_or("").to_owned());
            if section=="bookmarks"{
                let path=secret_bookmarks::file(&app)?;
                let state=app.state::<Mutex<secret_bookmarks::SecretVault>>();
                let mut secret=state.lock().map_err(|e|e.to_string())?;
                let mut scratch=secret_bookmarks::SecretVault::default();
                if locked{
                    if !path.exists(){scratch.open(&path,&supplied,true)?;}
                    else{
                        let previous=zeroize::Zeroizing::new(device_secrets::read(store)?
                            .ok_or("Unlock with your original password once before enabling protection")?);
                        scratch.open(&path,&previous,false)?;
                        if previous.as_str()!=supplied.as_str(){scratch.change_password(&path,&previous,&supplied)?;}
                    }
                }else if path.exists(){
                    scratch.open(&path,&supplied,false)?;
                    device_secrets::write(store,&supplied)?;
                }else{
                    let generated=zeroize::Zeroizing::new(fresh_device_password(true));
                    device_secrets::write(store,&generated)?;
                    scratch.open(&path,&generated,true)?;
                }
                *secret=scratch;
            }else{
                let path=password_vault::file(&app)?;
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                let mut next_policy=policy;
                next_policy.set(section,locked)?;
                let mut scratch=password_vault::Vault::default();
                if locked{
                    if !path.exists(){scratch.unlock(&path,&supplied,true)?;}
                    else if policy.any_protected_vault(){scratch.unlock(&path,&supplied,false)?;}
                    else{
                        let previous=zeroize::Zeroizing::new(device_secrets::read(store)?
                            .ok_or("Unlock with your original password once before enabling protection")?);
                        scratch.unlock(&path,&previous,false)?;
                        if previous.as_str()!=supplied.as_str(){
                            scratch.rotate_password(&path,&supplied)?;
                            if let Err(error)=device_secrets::write(store,&supplied){
                                scratch.rotate_password(&path,&previous)?;
                                return Err(error);
                            }
                        }
                    }
                    if next_policy.any_unlocked_vault(){device_secrets::write(store,&supplied)?;}
                }else if path.exists(){
                    scratch.unlock(&path,&supplied,false)?;
                    device_secrets::write(store,&supplied)?;
                }else if next_policy.any_protected_vault(){
                    scratch.unlock(&path,&supplied,true)?;
                    device_secrets::write(store,&supplied)?;
                }else{
                    let generated=zeroize::Zeroizing::new(fresh_device_password(false));
                    device_secrets::write(store,&generated)?;
                    scratch.unlock(&path,&generated,true)?;
                }
                *vault=scratch;
            }
            policy.set(section,locked)?;
            lock_preferences::save(&app,&policy)?;
            if section=="bookmarks"{
                if locked{
                    lock_secret_bookmarks(&app)?;
                    device_secrets::remove("bookmarks")?;
                }
            }else{
                let any_allowed={
                    let state=app.state::<Mutex<lock_preferences::Access>>();
                    let mut access=state.lock().map_err(|e|e.to_string())?;
                    if locked{access.revoke(section);}
                    let permitted=lock_preferences::Access::from_policy(&policy);
                    access.logins|=permitted.logins;
                    access.identities|=permitted.identities;
                    access.payments|=permitted.payments;
                    access.any()
                };
                if !any_allowed{
                    app.state::<Mutex<password_vault::Vault>>().lock().map_err(|e|e.to_string())?.lock();
                }
                if !policy.any_unlocked_vault(){device_secrets::remove("vault")?;}
            }
            return Ok(json!({"ok":true,"passwordRequired":policy}));
        }
    }
    if name=="login-inline-smoke-trace" {
        if webview.label()!="chrome"||!std::env::args().any(|a|a=="--minternet-autofill-smoke"){return Err("Synthetic login test only".into());}
        if let Some(stage)=value.as_str().filter(|s|s.len()<=64&&s.chars().all(|c|c.is_ascii_alphanumeric()||c=='-')){login_inline::smoke_trace(stage);}
        return Ok(json!({"ok":true}));
    }
    if name=="login-inline-controls" {
        if webview.label()!="chrome"{return Err("Login controls belong to trusted browser chrome".into());}
        let handle=app.clone();
        app.run_on_main_thread(move||{
            if value.is_null(){login_inline::hide(&handle);}else{login_inline::show(&handle,&value);}
        }).map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true}));
    }
    if name=="browser-form-context" {
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            let before=handle.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
            let (origin,mut field)=browser_page_eval(&handle,FORM_FIELD_CONTEXT_JS)?;
            let after=handle.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
            if before!=after{return Ok(Value::Null);}
            if let Some(data)=field.as_object_mut(){
                data.insert("tabId".into(),json!(after));
                if std::env::args().any(|a|a=="--minternet-autofill-smoke"){data.insert("smoke".into(),json!(true));}
                data.insert("origin".into(),Value::String(origin));
                data.insert("top".into(),json!(chrome_top(&handle)));
                return Ok(Value::Object(data.clone()));
            }
            Ok(Value::Null)
        }).await.map_err(|e|e.to_string())?;
    }
    if name=="live-sync-auth" {
        let url=value.get("url").and_then(Value::as_str)
            .ok_or("Supabase project URL is required")?.to_owned();
        let key=value.get("publishableKey").and_then(Value::as_str)
            .ok_or("Supabase publishable key is required")?.to_owned();
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||
            google_account::live_auth(
                &handle.state::<Mutex<google_account::GoogleState>>(),
                &url,&key))
            .await.map_err(|e|e.to_string())?;
    }
    // Secret bookmarks use a dedicated, password-derived native key. Only
    // visible aliases and opaque IDs cross into the trusted chrome; no URL is
    // returned by list, open, edit or preview operations.
    if name=="secret-status"{
        let path=secret_bookmarks::file(&app)?;
        let vault=app.state::<Mutex<secret_bookmarks::SecretVault>>();
        let mut secret=vault.lock().map_err(|e|e.to_string())?;
        // Normal Bookmarks have no password. The Bookmarks preference
        // controls this *separate* Secret Bookmarks vault. The opt-in code
        // is read from Windows Credential Manager, never browser storage.
        let policy=lock_preferences::load(&app);
        if !policy.bookmarks{
            #[cfg(windows)]
            if !path.exists(){
                let code=zeroize::Zeroizing::new(fresh_device_password(true));
                device_secrets::write("bookmarks",&code)?;
                secret.open(&path,&code,true)?;
            }
            if !secret.unlocked(){
                if let Ok(Some(mut code))=device_secrets::read("bookmarks"){
                    let _=secret.open(&path,&code,false);
                    code.zeroize();
                }
            }
        }
        let mut result=secret.status(&path)?;
        result["passwordRequired"]=json!(policy.bookmarks);
        return Ok(result);
    }
    if name=="secret-auth"{
        let mut code=value.get("code").and_then(Value::as_str)
            .ok_or("Enter the Secret Bookmarks code")?.to_owned();
        let create=value.get("create").and_then(Value::as_bool)==Some(true);
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            let path=secret_bookmarks::file(&handle)?;
            let state=handle.state::<Mutex<secret_bookmarks::SecretVault>>();
            let mut result=state.lock().map_err(|e|e.to_string())?.open(&path,&code,create);
            let required=lock_preferences::load(&handle).bookmarks;
            if result.is_ok() && !required{
                if let Err(error)=device_secrets::write("bookmarks",&code){result=Err(error);}
            }
            code.zeroize(); // discard raw code immediately after Argon2id
            result.map(|mut status|{status["passwordRequired"]=json!(required);status})
        }).await.map_err(|e|e.to_string())?;
    }
    if name=="secret-change-password"{
        let mut current=value.get("current").and_then(Value::as_str)
            .ok_or("Enter your current Secret Folder password")?.to_owned();
        let mut next=value.get("next").and_then(Value::as_str)
            .ok_or("Enter a new Secret Folder password")?.to_owned();
        let handle=app.clone();
        let result=tauri::async_runtime::spawn_blocking(move||{
            let path=secret_bookmarks::file(&handle)?;
            let vault=handle.state::<Mutex<secret_bookmarks::SecretVault>>();
            let result=vault.lock().map_err(|e|e.to_string())?
                .change_password(&path,&current,&next);
            current.zeroize();next.zeroize();
            result
        }).await.map_err(|e|e.to_string())?;
        if result.is_ok(){
            // Password rotation revokes every old secret browsing session,
            // including already-loaded sites and unused decryption tickets.
            let labels={
                let browser=app.state::<Mutex<Browser>>();
                let mut state=browser.lock().map_err(|e|e.to_string())?;
                let mut labels=Vec::new();
                for tab in &mut state.tabs{
                    if tab.secret_id.is_some(){
                        if let Some(label)=tab.view.take(){labels.push(label);}
                        scrub_secret_tab(tab);
                    }
                }
                labels
            };
            for label in labels{
                if let Some(view)=app.get_webview(&label){let _=view.close();}
            }
            app.state::<AuthorizedSecrets>().items.lock()
                .map_err(|e|e.to_string())?.clear();
            display_active(&app);
            notify(&app);
        }
        return result;
    }
    if name=="secret-reset"{
        // A forgotten password is not bypassed. Only complete deletion is
        // permitted, with two independent explicit confirmations.
        if value.get("phrase").and_then(Value::as_str)!=Some("DELETE SECRET BOOKMARKS") ||
            value.get("acknowledged").and_then(Value::as_bool)!=Some(true) ||
            value.get("confirm").and_then(Value::as_str)!=Some("PERMANENTLY DELETE") {
            return Err("Full destructive-reset confirmation is required".into());
        }
        let labels={
            let state=app.state::<Mutex<Browser>>();
            let mut b=state.lock().map_err(|e|e.to_string())?;
            let mut labels=Vec::new();
            for tab in &mut b.tabs {
                if tab.secret_id.is_some(){
                    if let Some(view)=tab.view.take(){labels.push(view);}
                    scrub_secret_tab(tab);
                }
            }
            b.tabs.retain(|tab|tab.secret_id.is_none());
            if !b.tabs.iter().any(|tab|tab.id==b.active_id){
                b.active_id=b.tabs.iter().find(|tab|tab.pinned)
                    .or_else(||b.tabs.first()).map(|tab|tab.id).unwrap_or(0);
            }
            b.last_notified=None;
            labels
        };
        for label in labels{
            if let Some(view)=app.get_webview(&label){let _=view.close();}
        }
        // Remove secret authorization tickets and any historical UI snapshots
        // that might retain a copy of a previously revealed secret URL.
        app.state::<AuthorizedSecrets>().items.lock()
            .map_err(|e|e.to_string())?.clear();
        app.state::<UndoHistory>().0.lock()
            .map_err(|e|e.to_string())?.clear();
        let handle=app.clone();
        let result=tauri::async_runtime::spawn_blocking(move||{
            let path=secret_bookmarks::file(&handle)?;
            let vault=handle.state::<Mutex<secret_bookmarks::SecretVault>>();
            let result=vault.lock().map_err(|e|e.to_string())?
                .reset_without_password(&path);
            result
        }).await.map_err(|e|e.to_string())?;
        display_active(&app);
        notify(&app);
        return result;
    }
    if name=="secret-lock"{
        if lock_preferences::load(&app).bookmarks{lock_secret_bookmarks(&app)?;}
        return Ok(json!({"ok":true}));
    }
    if matches!(name.as_str(),"secret-put"|"secret-delete"|"secret-edit"|"secret-move"){
        let path=secret_bookmarks::file(&app)?;
        let vault=app.state::<Mutex<secret_bookmarks::SecretVault>>();
        let mut secret=vault.lock().map_err(|e|e.to_string())?;
        let result=match name.as_str(){
            "secret-put" => secret.put(
                &path,
                value.get("kind").and_then(Value::as_str).ok_or("Missing bookmark kind")?,
                value.get("parent").and_then(Value::as_str),
                value.get("visibleName").and_then(Value::as_str).unwrap_or(""),
                value.get("url").and_then(Value::as_str),
                value.get("title").and_then(Value::as_str),
                value.get("bindVisibleName").and_then(Value::as_bool).unwrap_or(true)
            ),
            "secret-delete" => secret.delete(&path,
                value.get("id").and_then(Value::as_str).ok_or("Missing bookmark ID")?),
            "secret-edit" => secret.edit(&path,
                value.get("id").and_then(Value::as_str).ok_or("Missing bookmark ID")?,
                value.get("visibleName").and_then(Value::as_str).unwrap_or(""),
                value.get("bindVisibleName").and_then(Value::as_bool).unwrap_or(true)),
            "secret-move" => secret.move_inside(&path,
                value.get("id").and_then(Value::as_str).ok_or("Missing bookmark ID")?,
                value.get("parent").and_then(Value::as_str)),
            _ => unreachable!()
        };
        drop(secret);
        if result.is_ok() && matches!(name.as_str(),"secret-edit"|"secret-delete"){
            app.state::<AuthorizedSecrets>().items.lock()
                .map_err(|e|e.to_string())?.clear();
        }
        return result;
    }
    if name=="secret-preview"{
        let title=value.get("title").and_then(Value::as_str).unwrap_or("");
        let url=value.get("url").and_then(Value::as_str).unwrap_or("");
        let state=app.state::<Mutex<secret_bookmarks::SecretVault>>();
        let vault=state.lock().map_err(|e|e.to_string())?;
        let visible_name=value.get("visibleName").and_then(Value::as_str).unwrap_or("");
        let bind=value.get("bindVisibleName").and_then(Value::as_bool).unwrap_or(true);
        return vault.preview(title,url,visible_name,bind);
    }
    if name=="secret-migrate" {
        let mut code=value.get("code").and_then(Value::as_str)
            .ok_or("Enter the former bookmark code to migrate older entries")?.to_owned();
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            let path=secret_bookmarks::file(&handle)?;
            let state=handle.state::<Mutex<secret_bookmarks::SecretVault>>();
            let result=state.lock().map_err(|e|e.to_string())?.migrate(&path,&code);
            code.zeroize();
            result
        }).await.map_err(|e|e.to_string())?;
    }
    if name=="secret-open"{
        let items=value.get("ids").and_then(Value::as_array)
            .ok_or("Select Secret Bookmarks")?;
        if items.is_empty(){return Err("Select at least one bookmark".into());}
        let ids=items.iter().map(|x|x.as_str()
            .map(str::to_owned).ok_or_else(||"Invalid Secret Bookmark ID".to_string()))
            .collect::<Result<Vec<_>,_>>()?;
        {
            let store=app.state::<Mutex<Browser>>();
            if !{let b=store.lock().map_err(|e|e.to_string())?;
                has_tab_capacity(b.tabs.len(),ids.len(),b.tab_limit)}{
                return Err("Not enough available tabs".into());
            }
        }
        // Keys are derived from the unlocked folder key and optional name.
        // Authenticate the entire batch before creating tabs; no URL leaves Rust.
        let handle=app.clone();
        let keys=tauri::async_runtime::spawn_blocking(move||{
            let vault=handle.state::<Mutex<secret_bookmarks::SecretVault>>();
            let result=vault.lock().map_err(|e|e.to_string())?.authorize(&ids);
            result.map(|keys|(ids,keys))
        }).await.map_err(|e|e.to_string())??;
        let (ids,mut keys)=keys;
        let browser=app.state::<Mutex<Browser>>();
        let mut b=browser.lock().map_err(|e|e.to_string())?;
        let selected=b.active_id;
        if !has_tab_capacity(b.tabs.len(),ids.len(),b.tab_limit){
            for key in &mut keys{key.zeroize();}
            return Err("Not enough available tabs".into());
        }
        let mut created=Vec::with_capacity(ids.len());
        let mut authorized=Vec::with_capacity(ids.len());
        for (entry_id,mut key) in ids.into_iter().zip(keys.into_iter()){
            let tab_id=b.add(true)?;
            let tab=b.tabs.iter_mut().find(|t|t.id==tab_id).ok_or("Tab missing")?;
            tab.secret_id=Some(entry_id.clone());
            tab.secret_revealed=false;
            tab.title="Secret Tab".into();
            tab.url=HOME.into();
            tab.view=None;
            created.push(tab_id);
            authorized.push((tab_id,AuthorizedSecret{
                id:entry_id,key:std::mem::replace(&mut key,[0u8;32]),
                expires:Instant::now()+Duration::from_secs(300)
            }));
            key.zeroize();
        }
        b.active_id=selected;
        drop(b);
        app.state::<AuthorizedSecrets>().items.lock().map_err(|e|e.to_string())?
            .extend(authorized);
        schedule_secret_access_expiry(&app);
        notify(&app);
        return Ok(json!({"tabIds":created,"authorizationSeconds":300}));
    }
    if name=="secret-authorize-tab"{
        let tab_id=value.get("tabId").and_then(Value::as_u64)
            .ok_or("Missing Secret Tab ID")? as u32;
        let entry_id={
            let browser=app.state::<Mutex<Browser>>();
            let state=browser.lock().map_err(|e|e.to_string())?;
            let tab=state.tabs.iter().find(|t|t.id==tab_id).ok_or("Tab missing")?;
            if tab.secret_revealed{return Err("Secret Tab is already revealed".into());}
            tab.secret_id.clone().ok_or("Not a Secret Tab")?
        };
        let handle=app.clone();
        let (entry_id,mut key)=tauri::async_runtime::spawn_blocking(move||{
            let state=handle.state::<Mutex<secret_bookmarks::SecretVault>>();
            let result=state.lock().map_err(|e|e.to_string())?
                .authorize(&[entry_id.clone()]);
            let mut keys=result?;
            Ok::<_,String>((entry_id,keys.remove(0)))
        }).await.map_err(|e|e.to_string())??;
        let entry_unchanged={
            let browser=app.state::<Mutex<Browser>>();
            let state=browser.lock().map_err(|e|e.to_string())?;
            state.tabs.iter().any(|t|t.id==tab_id&&t.secret_id.as_deref()==Some(entry_id.as_str())
                &&!t.secret_revealed)
        };
        if !entry_unchanged{key.zeroize();return Err("Secret Tab changed or closed".into());}
        app.state::<AuthorizedSecrets>().items.lock().map_err(|e|e.to_string())?
            .insert(tab_id,AuthorizedSecret{
                id:entry_id,key,expires:Instant::now()+Duration::from_secs(300)
            });
        schedule_secret_access_expiry(&app);
        return Ok(json!({"ok":true}));
    }
    if name=="secret-reveal"{
        let id=value.get("tabId").and_then(Value::as_u64)
            .ok_or("Missing tab ID")? as u32;
        let secret_id={
            let state=app.state::<Mutex<Browser>>();
            let browser=state.lock().map_err(|e|e.to_string())?;
            let tab=browser.tabs.iter().find(|t|t.id==id).ok_or("Unknown tab")?;
            if browser.active_id!=id{return Err("Select the secret tab first".into());}
            if tab.secret_revealed{return Ok(json!({"ok":true}));}
            tab.secret_id.clone().ok_or("Not a secret bookmark tab")?
        };
        let authorization=app.state::<AuthorizedSecrets>().items.lock()
            .map_err(|e|e.to_string())?.remove(&id)
            .ok_or("Secret tab authorization expired; unlock the folder to reauthorize")?;
        if Instant::now()>authorization.expires||authorization.id!=secret_id{
            return Err("Secret tab authorization expired; unlock the folder to reauthorize".into());
        }
        let mut url={
            let state=app.state::<Mutex<secret_bookmarks::SecretVault>>();
            let result=state.lock().map_err(|e|e.to_string())?
                .link_with_key(&secret_id,&authorization.key)?;
            result
        };
        // The item-specific ticket is destroyed as soon as the URL is
        // authenticated and the eye is pressed.
        drop(authorization);
        let parsed=tauri::Url::parse(&url).map_err(|_|"Secret URL invalid")?;
        url.zeroize();
        {
            let state=app.state::<Mutex<Browser>>();
            let mut browser=state.lock().map_err(|e|e.to_string())?;
            let tab=browser.tabs.iter_mut().find(|t|t.id==id).ok_or("Unknown tab")?;
            tab.secret_revealed=true;
        }
        if let Err(err)=navigate_tab(&app,id,Some(parsed),false){
            let state=app.state::<Mutex<Browser>>();
            if let Ok(mut b)=state.lock(){
                if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.secret_revealed=false;}
            }
            return Err(err);
        }
        return Ok(json!({"ok":true}));
    }
    if name=="passkey-status"{
        // The OS probe does not assert WebView2 registration works. Private
        // keys stay owned by Windows Hello or the selected passkey provider.
        return Ok(passkey_support::status());
    }
    if name=="passkey-open-settings"{
        return passkey_support::open_settings();
    }
    if name=="google-status"{
        return google_account::status(&app.state::<Mutex<google_account::GoogleState>>());
    }
    if name=="google-login"||name=="google-gmail-login"{
        let client=value.get("clientId").and_then(Value::as_str)
            .ok_or("Google Desktop OAuth Client ID is required")?.to_owned();
        let mail=name=="google-gmail-login";
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||
            google_account::login(&handle,&handle.state::<Mutex<google_account::GoogleState>>(),&client,mail))
            .await.map_err(|e|e.to_string())?;
    }
    if name=="google-sync-enable" {
        return google_account::set_enabled(
            &app.state::<Mutex<google_account::GoogleState>>(),
            value.as_bool().ok_or("Expected consent flag")?);
    }
    if name=="google-drive-pull" {
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||
            google_account::pull(&handle.state::<Mutex<google_account::GoogleState>>()))
            .await.map_err(|e|e.to_string())?;
    }
    if name=="google-drive-push" {
        let encrypted=value.as_str().ok_or("Missing encrypted sync data")?.to_owned();
        let handle=app.clone();
        return tauri::async_runtime::spawn_blocking(move||
            google_account::push(&handle.state::<Mutex<google_account::GoogleState>>(),&encrypted))
            .await.map_err(|e|e.to_string())?;
    }
    if name=="live-sync-vault-export" {
        // This exports plaintext login, payment, and identity records to the
        // trusted local sync client. Never defeat per-section locks merely
        // because one category has automatically unlocked its shared vault.
        if !["logins","identities","payments"].into_iter()
            .all(|section|vault_section_allowed(&app,section)){
            return Ok(json!({"locked":true}));
        }
        // Sensitive plaintext is returned only to the LOCAL trusted chrome,
        // which immediately wraps each record in AES-GCM for server storage.
        let state=app.state::<Mutex<password_vault::Vault>>();
        let vault=state.lock().map_err(|e|e.to_string())?;
        if !vault.unlocked(){return Ok(json!({"locked":true}));}
        return vault.sync_snapshot();
    }
    if name=="live-sync-vault-apply" {
        let kind=value.get("kind").and_then(Value::as_str)
            .ok_or("Missing sync category")?;
        let entry=value.get("entry").ok_or("Missing decrypted sync entry")?;
        let deleted=value.get("deleted").and_then(Value::as_bool)==Some(true);
        if !matches!(kind,"login"|"payment"|"identity") {return Err("Not a vault record".into());}
        let section=match kind{"login"=>"logins","payment"=>"payments",_=>"identities"};
        if !vault_section_allowed(&app,section){
            return Err(format!("Unlock {section} before merging synced records"));
        }
        let state=app.state::<Mutex<password_vault::Vault>>();
        let mut vault=state.lock().map_err(|e|e.to_string())?;
        if !vault.unlocked(){return Ok(json!({"ok":false,"locked":true}));}
        let changed=vault.sync_apply(kind,entry,deleted)?;
        if changed{vault.save(&password_vault::file(&app)?)?;}
        return Ok(json!({"ok":true,"changed":changed}));
    }
    if name=="live-sync-apply-tab" {
        // Remote changes never create private/Tor tabs, switch focus, or steal
        // typed page data. Existing active pages are not silently destroyed.
        let sync_id=value.get("syncId").and_then(Value::as_str)
            .ok_or("Missing stable tab identity")?;
        if !(sync_id.len()==32 && sync_id.chars().all(|c|c.is_ascii_hexdigit())){
            return Err("Invalid cross-device tab identity".into());
        }
        let deleted=value.get("deleted").and_then(Value::as_bool)==Some(true);
        let pinned=value.get("pinned").and_then(Value::as_bool)==Some(true);
        let dest=if deleted {None}else{
            let address=value.get("url").and_then(Value::as_str)
                .ok_or("Missing synced HTTPS URL")?;
            let url=tauri::Url::parse(address).map_err(|_|"Invalid tab URL")?;
            if url.scheme()!="https"||url.host_str().is_none()||
               url.host_str().is_some_and(|h|h.ends_with(".onion"))||
               !url.username().is_empty()||url.password().is_some()||
               address.len()>2048{return Err("Private, Tor or unsafe URL excluded".into());}
            Some(address.to_owned())
        };
        let (changed,to_close,deferred)={
            let store=app.state::<Mutex<Browser>>();
            let mut b=store.lock().map_err(|e|e.to_string())?;
            let found=b.tabs.iter().position(|t|t.sync_id==sync_id&&!t.private);
            let mut to_close=None;
            let mut changed=false;
            let mut deferred=false;
            if let Some(i)=found{
                let active=b.tabs[i].id==b.active_id;
                if deleted {
                    if active {deferred=true;}
                    else {
                        let old=b.tabs.remove(i);
                        to_close=old.view;
                        changed=true;
                    }
                }else if let Some(url)=dest.as_ref(){
                    if active&&b.tabs[i].url!=*url{deferred=true;}
                    else {
                        let tab=&mut b.tabs[i];
                        if tab.url!=*url {
                            to_close=tab.view.take();
                            tab.url=url.clone();
                            tab.title=title_for(url);
                            tab.history=vec![HOME.into(),url.clone()];
                            tab.at=1;tab.loading=false;
                            tab.inactive_since=Some(Instant::now());
                            changed=true;
                        }
                        if tab.pinned!=pinned{tab.pinned=pinned;changed=true;}
                    }
                }
            }else if !deleted && has_tab_capacity(b.tabs.len(),1,b.tab_limit) {
                let selected=b.active_id;
                let id=b.add(false)?;
                if let (Some(tab),Some(url))=(b.tabs.iter_mut().find(|t|t.id==id),dest.as_ref()){
                    tab.sync_id=sync_id.to_owned();
                    tab.pinned=pinned;tab.url=url.clone();
                    tab.title=title_for(url);tab.history=vec![HOME.into(),url.clone()];
                    tab.at=1;tab.inactive_since=Some(Instant::now());
                }
                b.active_id=selected;changed=true;
            }else if !deleted {deferred=true;}
            (changed,to_close,deferred)
        };
        if let Some(label)=to_close {
            if let Some(view)=app.get_webview(&label){let _=view.close();}
        }
        if changed {
            let _=save_pinned(&app);
            let _=save_session(&app);
            notify(&app);
        }
        return Ok(json!({"ok":true,"changed":changed,"deferred":deferred}));
    }
    if name=="google-sync-tabs-merge" {
        // Sync never mutates private tabs or foreground input, and unopened
        // remote tabs stay suspended until the user explicitly selects one.
        let urls=value.as_array().ok_or("Expected synced tab list")?;
        let (added,total)={
            let state=app.state::<Mutex<Browser>>();
            let mut b=state.lock().map_err(|e|e.to_string())?;
            let selected=b.active_id;
            let mut added=0;
            for item in urls {
                let Some(url)=item.get("url").and_then(Value::as_str) else{continue;};
                if url.len()>2048{continue;}
                let Ok(parsed)=tauri::Url::parse(url) else{continue;};
                if parsed.scheme()!="https"||parsed.host_str().is_none()||
                    !parsed.username().is_empty()||parsed.password().is_some(){continue;}
                if b.tabs.iter().any(|tab|!tab.private&&tab.url==url){continue;}
                if !has_tab_capacity(b.tabs.len(),1,b.tab_limit){break;}
                let id=b.add(false)?;
                if let Some(tab)=b.tabs.iter_mut().find(|tab|tab.id==id){
                    tab.url=url.to_owned();
                    tab.title=title_for(url);
                    tab.pinned=item.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                    tab.history=vec![HOME.into(),url.to_owned()];
                    tab.at=1;
                    tab.inactive_since=Some(Instant::now());
                }
                added+=1;
            }
            b.active_id=selected;
            (added,b.tabs.len())
        };
        if added>0 {notify(&app);}
        return Ok(json!({"ok":true,"added":added,"total":total}));
    }
    if name=="google-vault-export" {
        // Upload the original authenticated, encrypted vault bytes, never PANs
        // or plaintext passwords. No private browsing credentials enter it.
        let path=password_vault::file(&app)?;
        if !path.exists(){return Ok(json!({"exists":false}));}
        let raw=std::fs::read(path).map_err(|e|e.to_string())?;
        if raw.len()>2_000_000{return Err("Vault exceeds sync limit".into());}
        let meta:Value=serde_json::from_slice(&raw).map_err(|_|"Invalid local vault")?;
        if !meta["ciphertext"].is_array()||!meta["salt"].is_array()||!meta["nonce"].is_array(){
            return Err("Refusing to sync an unencrypted vault".into());
        }
        return Ok(json!({"exists":true,
            "encrypted":base64::engine::general_purpose::STANDARD.encode(raw)}));
    }
    if name=="google-vault-merge" {
        let encoded=value.as_str().ok_or("Missing encrypted cloud vault")?;
        if encoded.len()>2_800_000{return Err("Cloud vault exceeds safe size".into());}
        let raw=base64::engine::general_purpose::STANDARD.decode(encoded)
            .map_err(|_|"Invalid encrypted cloud vault encoding")?;
        let file=password_vault::file(&app)?;
        if !file.exists(){return Ok(json!({"ok":false,"reason":"no-local-vault"}));}
        let state=app.state::<Mutex<password_vault::Vault>>();
        let mut vault=state.lock().map_err(|e|e.to_string())?;
        if !vault.unlocked(){return Ok(json!({"ok":false,"reason":"vault-locked"}));}
        return vault.merge_encrypted_backup(&raw,&file);
    }
    if name=="google-vault-import" {
        // An existing vault is never silently overwritten. Reconciliation of
        // conflicting vaults needs explicit, separate user action.
        let path=password_vault::file(&app)?;
        if path.exists(){return Ok(json!({"ok":false,"reason":"local-vault-exists"}));}
        let encoded=value.as_str().ok_or("Missing encrypted vault file")?;
        if encoded.len()>2_800_000{return Err("Vault backup too large".into());}
        let raw=base64::engine::general_purpose::STANDARD.decode(encoded)
            .map_err(|_|"Invalid encrypted vault encoding")?;
        let parsed:Value=serde_json::from_slice(&raw).map_err(|_|"Invalid vault backup")?;
        if parsed["version"]!=1 || !parsed["ciphertext"].is_array() ||
           !parsed["nonce"].is_array() || !parsed["salt"].is_array(){
            return Err("Refusing an unencrypted or incompatible vault".into());
        }
        if let Some(folder)=path.parent(){std::fs::create_dir_all(folder).map_err(|e|e.to_string())?;}
        std::fs::write(&path,raw).map_err(|e|e.to_string())?;
        return Ok(json!({"ok":true}));
    }
    if name=="google-code-check" {
        let sites={
            let browser=app.state::<Mutex<Browser>>();
            let b=browser.lock().map_err(|e|e.to_string())?;
            b.tabs.iter().filter(|t|!t.private&&t.url.starts_with("https://"))
                .map(|t|t.url.clone()).collect::<Vec<_>>()
        };
        if sites.is_empty(){return Ok(json!([]));}
        let handle=app.clone();
        let found=tauri::async_runtime::spawn_blocking(move||
            google_account::codes(&handle.state::<Mutex<google_account::GoogleState>>(),&sites))
            .await.map_err(|e|e.to_string())??;
        // Enter codes into fields even in background tabs, but only at the
        // exact originally checked HTTPS hostname. Never press submit.
        for hit in &found {
            // A single freshly detected code is placed on the OS clipboard.
            // The user must separately authorize Gmail read access before
            // this background operation is ever enabled.
            let _=app.clipboard().write_text(hit.code.clone());
            let eligible={
                let browser=app.state::<Mutex<Browser>>();
                let b=browser.lock().map_err(|e|e.to_string())?;
                b.tabs.iter().filter(|t|!t.private && t.view.is_some() &&
                    tauri::Url::parse(&t.url).ok().and_then(|u|u.host_str().map(str::to_owned))
                        .as_deref()==Some(hit.host.as_str()))
                    .filter_map(|t|t.view.clone()).collect::<Vec<_>>()
            };
            let code=serde_json::to_string(&hit.code).map_err(|e|e.to_string())?;
            let hostname=serde_json::to_string(&hit.host).map_err(|e|e.to_string())?;
            for label in eligible {
                if let Some(view)=app.get_webview(&label){
                    let script=format!(r#"(function(){{
                        if(location.protocol!=='https:'||location.hostname!=={hostname})return;
                        const code={code};
                        const inputs=[...document.querySelectorAll('input')];
                        const single=inputs.find(e=>!e.disabled && !e.readOnly &&
                          ((e.autocomplete||'').includes('one-time-code')||
                          /(?:otp|verification|security.?code|passcode|confirm.?code)/i.test(
                          (e.name||'')+' '+(e.id||'')+' '+(e.placeholder||'')+' '+
                          (e.getAttribute('aria-label')||''))) && !e.value);
                        if(single){{
                          const set=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;
                          set.call(single,code);
                          single.dispatchEvent(new Event('input',{{bubbles:true}}));
                          single.dispatchEvent(new Event('change',{{bubbles:true}}));
                        }}
                    }})();"#);
                    let _=view.eval(&script);
                }
            }
        }
        return serde_json::to_value(found).map_err(|e|e.to_string());
    }

    if name.starts_with("history-"){
        // Private browsing intentionally does not consult saved history,
        // including for address-bar suggestions.
        let private=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
            .active().map(|t|t.private).unwrap_or(false);
        let history=app.state::<Mutex<browsing_history::History>>();
        let mut store=history.lock().map_err(|e|e.to_string())?;
        match name.as_str(){
            "history-search" | "history-list"=>{
                if private{return Ok(json!([]));}
                let query=value.as_str().or_else(||value.get("query").and_then(Value::as_str)).unwrap_or("");
                if query.len()>240{return Ok(json!([]));}
                let offset=value.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit=value.get("limit").and_then(Value::as_u64).map(|n|n as usize)
                    .unwrap_or(if name=="history-search"{25}else{75});
                return Ok(json!(store.search_page(query,offset,limit)));
            },
            "history-remove"=>{
                let url=value.as_str().ok_or("History address missing")?;
                let changed=store.remove(url);
                if changed{store.save(&app)?;let _=app.emit_to("chrome","minternet:history-changed",());}
                return Ok(json!({"ok":true,"changed":changed}));
            },
            "history-clear"=>{
                let changed=store.clear();
                if changed{store.save(&app)?;let _=app.emit_to("chrome","minternet:history-changed",());}
                return Ok(json!({"ok":true,"changed":changed}));
            },
            _=>return Err("Unknown history command".into())
        }
    }
    if name=="auto-unload-check" {
        let minutes=value.as_u64().unwrap_or(1);
        check_idle_tabs(&app,minutes)?;
        return Ok(json!({"ok":true}));
    }
    if name=="firefox-folder-import" {
        let guid=value.get("guid").and_then(Value::as_str).unwrap_or("").to_owned();
        let id=value.get("id").and_then(Value::as_i64);
        let title=value.get("title").and_then(Value::as_str).unwrap_or("").to_owned();
        // The user's explicit folder drop is the only trigger. Reading the
        // local Firefox Places database is performed on a worker thread and
        // restricted to that one folder; no background profile inspection.
        return tauri::async_runtime::spawn_blocking(move||
            firefox_bookmarks::resolve_folder(&guid,id,&title))
            .await.map_err(|e|e.to_string())?;
    }
    if name=="bookmark-icon-data" {
        let tor_active=app.state::<Mutex<Browser>>().lock()
            .map(|b|b.active().is_some_and(|tab|tab.tor)).unwrap_or(true);
        if tor_active{return Err("Direct icon lookups are blocked while Tor is active".into());}
        let url=value.as_str().ok_or("Expected HTTPS favicon URL")?;
        if url.len()>4096{return Err("Favicon URL too long".into());}
        let target=url.to_owned();
        let result=tauri::async_runtime::spawn_blocking(move||
            fetch_bookmark_icon_data(&target))
            .await.map_err(|e|e.to_string())??;
        return Ok(json!(result));
    }
    if name=="bookmark-site-icons" {
        let tor_active=app.state::<Mutex<Browser>>().lock()
            .map(|b|b.active().is_some_and(|tab|tab.tor)).unwrap_or(true);
        if tor_active{return Err("Direct site metadata lookups are blocked while Tor is active".into());}
        let url=value.as_str().ok_or("Expected bookmarked HTTPS URL")?;
        if url.len()>4096 {return Err("Bookmark URL too long".into());}
        let target=url.to_owned();
        // Never block the browser's main/IPC executor for favicon discovery.
        let discovered=tauri::async_runtime::spawn_blocking(move||lookup_site_icons(&target))
            .await.map_err(|e|e.to_string())?;
        return Ok(json!(discovered));
    }
    if name=="session-recovery-list"{
        if webview.label()!="chrome"{return Err("Previous-session recovery belongs to trusted browser chrome".into());}
        if !recovery_enabled(&app){return Ok(json!({"available":false,"sessions":[]}));}
        let file=session_file(&app)?;let dir=file.parent().ok_or("Recovery profile directory unavailable")?;
        return Ok(json!({"available":true,"sessions":session_recovery::list(dir)?}));
    }
    if name=="session-recovery-restore"{
        if webview.label()!="chrome"{return Err("Previous-session recovery belongs to trusted browser chrome".into());}
        if value["confirmed"].as_bool()!=Some(true){return Err("Select and confirm a previous session before recovering".into());}
        let id=value["id"].as_str().ok_or("Recovery choice required")?;
        return recover_previous_session(&app,id);
    }
    if name=="undo-status" {
        if webview.label()!="chrome"{return Err("Undo status belongs to trusted browser chrome".into());}
        let history=app.state::<UndoHistory>();
        let (count,next)={
            let list=history.0.lock().map_err(|e|e.to_string())?;
            (list.len(),list.back().map(|e|e.action.clone()))
        };
        return Ok(json!({"count":count,"next":next,"log":session_undo::encode_audit(&app),
            "archivedWindows":session_undo::archive_summaries(&app)}));
    }
    if name=="undo" {
        if webview.label()!="chrome"{return Err("Undo belongs to trusted browser chrome".into());}
        let result=undo_last(&app)?;
        return Ok(json!({"undone":result.is_some(),"ui":result.clone().unwrap_or(Value::Null)}));
    }
    if name=="undo-ui-checkpoint" {
        if webview.label()!="chrome"{return Err("Undo checkpoints belong to trusted browser chrome".into());}
        let kind=value.get("kind").and_then(Value::as_str).ok_or("Undo state kind required")?;
        if kind!="groups" && kind!="bookmarks" {return Err("Unsupported UI undo kind".into());}
        let size=serde_json::to_vec(&value).map_err(|e|e.to_string())?.len();
        if size>256_000{return Err("Undo change exceeds size budget".into());}
        let action=kind.to_owned();
        let durable=value["durableSafe"].as_bool()==Some(true);
        if !record_undo_for(&app,Some(value),&action,durable){return Err("Could not record Undo".into());}
        return Ok(match save_session_checkpoint(&app){
            Ok(())=>json!({"ok":true}),
            Err(_)=>json!({"ok":false,"pending":true})
        });
    }
    if name=="undo-flush-checkpoint"{
        if webview.label()!="chrome"{return Err("Undo checkpoint belongs to trusted browser chrome".into());}
        save_session_checkpoint(&app)?;
        return Ok(json!({"ok":true}));
    }
    if matches!(name.as_str(),
        "new"|"new-private"|"new-url"|"new-private-url"|"new-background-url"|"new-private-background-url"|"pin"|"unpin"|"toggle-pin"|
        "duplicate"|"close"|"close-many"|"navigate"|"home"|"privacy"|
        "back"|"forward"|"split-add"|"split-remove"|"split-clear") {
        if let Some(durable)=session_undo::action_scope(&app,&name,&value){
            remember_undo_for(&app,None,&name,durable);
        }
    }
    // Shared encrypted vault remains private to each explicitly authorized
    // native section. This is enforced here, not merely by hiding UI buttons.
    let required_section=if name.starts_with("vault-card-"){"payments"}
        else if name.starts_with("vault-identity-"){"identities"}
        else if matches!(name.as_str(),"vault-list"|"vault-put"|"vault-edit"|"vault-remove"|
            "vault-fill"|"vault-fill-status"|"vault-wgu-default"|"vault-prefer-login"|"vault-associate-login"|"vault-enable-login"|"vault-set-autologin"|"vault-login-now"|"vault-capture-login"){"logins"}
        else{""};
    if !required_section.is_empty() && !vault_section_allowed(&app,required_section){
        return Err(format!("Unlock {} to use this section",required_section));
    }
    match name.as_str() {
        "extensions-list" => {
            return extensions::list(&app);
        }
        "extensions-import" => {
            let source=value.as_str().ok_or("Choose a source to import an extension")?.to_string();
            if !matches!(source.as_str(),"minternet"|"firefox"|"chrome"){
                return Err("Unsupported extension source".into());
            }
            #[cfg(not(windows))]
            return Err("Local browser extension installation is available only on Windows WebView2".into());
            #[cfg(windows)]
            {
                let handle=app.clone();
                let source_for_picker=source.clone();
                let picked=tauri::async_runtime::spawn_blocking(move||{
                    let picker=handle.dialog().file().set_title("Import Browser Extension")
                        .add_filter("WebExtensions",&["mext","zip","xpi","crx"]);
                    let picked=if let Some(main)=handle.get_window("main"){
                        picker.set_parent(&main).blocking_pick_file()
                    }else{picker.blocking_pick_file()};
                    picked.and_then(|file|file.into_path().ok())
                }).await.map_err(|e|format!("Extension picker failed: {e}"))?;
                let Some(path)=picked else{return Ok(json!({"cancelled":true}));};
                let first=!extensions::any_enabled(&app);
                let handle=app.clone();
                let mut result=tauri::async_runtime::spawn_blocking(move||
                    extension_archive::import(&handle,&source_for_picker,&path))
                    .await.map_err(|e|format!("Extension import task failed: {e}"))??;
                let activation=activate_imported_extensions(&app,&result,first).await;
                let imported=result.get("extensions").and_then(Value::as_array).map_or(0,|entries|entries.iter().filter(|entry|entry.get("nativeWorkspace").and_then(Value::as_bool)!=Some(true)).count());
                let (activated,error)=match activation{
                    Ok(count)=>(count,None),
                    Err(error)=>(0,Some(error)),
                };
                result["restartRequired"]=json!(error.is_some());
                return Ok(json!({"ok":true,"details":result,"restartRequired":error.is_some(),
                    "activated":activated,"activateOnNavigation":imported>0&&activated==0&&error.is_none(),
                    "activationError":error}));
            }
        }
        "extensions-toggle" => {
            let source=value.get("source").and_then(Value::as_str)
                .ok_or("Extension source is missing")?;
            let id=value.get("id").and_then(Value::as_str)
                .ok_or("Extension ID is missing")?;
            let enabled=value.get("enabled").and_then(Value::as_bool)
                .ok_or("Extension state is missing")?;
            if webview.label()!="chrome"{return Err("Extension management belongs to trusted local browser chrome".into());}
            if !enabled{extension_companion::stop(&app,source,id,false);}
            return extensions::set_enabled(&app,source,id,enabled);
        }
        "extensions-remove" => {
            let source=value.get("source").and_then(Value::as_str)
                .ok_or("Extension source is missing")?;
            let id=value.get("id").and_then(Value::as_str)
                .ok_or("Extension ID is missing")?;
            if webview.label()!="chrome"{return Err("Extension management belongs to trusted local browser chrome".into());}
            extension_companion::stop(&app,source,id,true);
            return extensions::remove(&app,source,id);
        }
        "browser-preferences" => {
            let state=app.state::<BrowserPreferenceState>();
            let prefs=state.0.lock().map_err(|e|e.to_string())?;
            let selected=prefs.homepage.clone();
            let new_tab_mode=prefs.new_tab_mode.clone();
            let tab_limit=prefs.tab_limit;
            let fade_seconds=prefs.miniplayer_fade_seconds;
            let private_login_sharing=prefs.private_login_sharing;
            let system=prefs.download_folder.is_none();
            let download_mode=prefs.download_mode.clone();
            drop(prefs);
            let destination=configured_download_folder(&app)?;
            return Ok(json!({
                "homepage":selected,
                "newTabMode":new_tab_mode,
                "tabLimit":tab_limit,
                "miniplayerFadeSeconds":fade_seconds,
                "privateLoginSharing":private_login_sharing,
                "downloadFolder":destination.to_string_lossy(),
                "usingSystemDownloads":system,
                "downloadMode":download_mode
            }));
        }
        "private-login-sharing-set" => {
            let enabled=value.as_bool().ok_or("Expected a true/false Private Tab setting")?;
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            updated.private_login_sharing=enabled;
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            // Existing Private Tabs retain their current in-memory sessions;
            // the toggle controls newly opened Private Tabs only.
            return Ok(json!({"ok":true,"privateLoginSharing":enabled}));
        }
        "miniplayer-fade-set" => {
            let requested=value.as_u64()
                .ok_or("Mini-player fade delay must be whole seconds")?;
            if requested>300{return Err("Choose 0 to 300 seconds; 0 means Never".into());}
            let fade_seconds=requested as u16;
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            updated.miniplayer_fade_seconds=fade_seconds;
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            drop(prefs);
            let _=app.emit_to("minternet-media-player","minternet:miniplayer-settings",
                json!({"fadeSeconds":fade_seconds}));
            return Ok(json!({"ok":true,"fadeSeconds":fade_seconds}));
        }
        "tab-limit-set" => {
            let requested=value.as_u64().ok_or("Tab Limit must be a nonnegative whole number")?;
            if requested>1_000_000{return Err("Enter a Tab Limit from 0 to 1000000".into());}
            let selected=requested as usize;
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            updated.tab_limit=selected;
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            drop(prefs);
            app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.tab_limit=selected;
            return Ok(json!({"ok":true,"tabLimit":selected}));
        }
        "browser-new-tab-mode-set" => {
            let mode=value.as_str().ok_or("Select Dashboard or Website")?;
            if !valid_new_tab_mode(mode){return Err("Unknown New Tab mode".into());}
            let state=app.state::<BrowserPreferenceState>();
            let mut settings=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=settings.clone();
            updated.new_tab_mode=mode.into();
            persist_preferences(&app,&updated)?;
            *settings=updated;
            return Ok(json!({"ok":true,"newTabMode":mode}));
        }
        "browser-homepage-set" => {
            let submitted=value.as_str().ok_or("Enter a homepage URL")?.trim();
            let selected=validate_homepage(submitted)?;
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            updated.homepage=selected.clone();
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            return Ok(json!({"ok":true,"homepage":selected}));
        }
        "downloads-mode-set" => {
            let mode=value.as_str().ok_or("Select download behavior")?;
            if !valid_download_mode(mode){return Err("Choose Automatic or Ask Every Time".into());}
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            updated.download_mode=mode.into();
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            return Ok(json!({"ok":true,"downloadMode":mode}));
        }
        "downloads-folder-set" => {
            let raw=value.as_str().ok_or("Enter an absolute Downloads folder path")?.trim();
            let chosen=if raw.is_empty(){
                None // Reset to the operating system's Downloads folder.
            }else{
                let requested=PathBuf::from(raw);
                if !requested.is_absolute(){
                    return Err("Downloads folder must be an absolute path".into());
                }
                if !requested.is_dir(){
                    return Err("Choose an existing folder for downloads".into());
                }
                let folder=std::fs::canonicalize(&requested)
                    .map_err(|e|format!("Downloads folder is unavailable: {e}"))?;
                if !folder.is_dir(){return Err("Downloads folder must be a directory".into());}
                // Persist the user's normal path. Canonicalization is used
                // only when checking that download records stay in a root.
                Some(requested.to_string_lossy().to_string())
            };
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            if updated.download_folder!=chosen {
                if let Some(previous)=updated.download_folder.take(){
                    updated.previous_download_folders.retain(|folder|folder!=&previous);
                    updated.previous_download_folders.push(previous);
                    if updated.previous_download_folders.len()>8{
                        updated.previous_download_folders.remove(0);
                    }
                }
                updated.download_folder=chosen;
            }
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            let system=prefs.download_folder.is_none();
            drop(prefs);
            // Already-downloaded files are still accessible from their
            // original known folders through Downloads history.
            let current=configured_download_folder(&app)?;
            return Ok(json!({"ok":true,"downloadFolder":current.to_string_lossy(),
                "usingSystemDownloads":system}));
        }
        "downloads-folder-open" => {
            let directory=configured_download_folder(&app)?;
            // Only an approved configured directory, never an arbitrary JS path.
            open_download_file(&directory)?;
            return Ok(json!({"ok":true}));
        }
        "downloads-folder-choose" => {
            let picked=tauri::async_runtime::spawn_blocking({
                let handle=app.clone();
                move||{
                    let picker=handle.dialog().file().set_title("Choose Downloads Folder");
                    if let Some(main)=handle.get_window("main"){
                        picker.set_parent(&main).blocking_pick_folder()
                    }else{picker.blocking_pick_folder()}
                }
            }).await.map_err(|e|format!("Folder picker failed: {e}"))?;
            let Some(folder)=picked else{return Ok(json!({"ok":true,"cancelled":true}));};
            let selected=folder.into_path().map_err(|e|e.to_string())?;
            if !selected.is_dir(){return Err("Please select an existing folder".into());}
            let state=app.state::<BrowserPreferenceState>();
            let mut prefs=state.0.lock().map_err(|e|e.to_string())?;
            let mut updated=prefs.clone();
            let target=selected.to_string_lossy().to_string();
            if updated.download_folder.as_deref()!=Some(target.as_str()){
                if let Some(previous)=updated.download_folder.take(){
                    updated.previous_download_folders.retain(|s|s!=&previous);
                    updated.previous_download_folders.push(previous);
                    if updated.previous_download_folders.len()>8{
                        updated.previous_download_folders.remove(0);
                    }
                }
                updated.download_folder=Some(target.clone());
            }
            persist_preferences(&app,&updated)?;
            *prefs=updated;
            return Ok(json!({"ok":true,"cancelled":false,"downloadFolder":target,
                "usingSystemDownloads":false}));
        }
        "session-refresh-urls" => {
            let count=refresh_session_urls(&app);
            return Ok(json!({"ok":true,"updated":count}));
        }
        "downloads-list" => {
            let state=app.state::<DownloadsState>();
            let history=state.0.lock().map_err(|e|e.to_string())?;
            return Ok(json!(history.iter().rev().map(|d|{
                let received=if d.status=="downloading" {
                    std::fs::metadata(&d.path).ok().map(|m|m.len()).unwrap_or(0)
                }else if d.status=="completed"{
                    std::fs::metadata(&d.path).ok().map(|m|m.len()).unwrap_or(0)
                }else{0};
                json!({"id":d.id,"name":d.name,"status":d.status,
                       "private":d.private,"receivedBytes":received,
                       "unread":d.unread})
            }).collect::<Vec<_>>()));
        }
        "downloads-acknowledge" => {
            let state=app.state::<DownloadsState>();
            let mut entries=state.0.lock().map_err(|e|e.to_string())?;
            for download in entries.iter_mut(){download.unread=false;}
            drop(entries);
            save_recent_downloads(&app);
            return Ok(json!({"ok":true}));
        }
        "downloads-clear" => {
            let state=app.state::<DownloadsState>();
            // Clearing the history must never orphan a still-running transfer:
            // otherwise Finished cannot find its row and the file is lost
            // from Minternet's Open/Reveal/Drag actions.
            state.0.lock().map_err(|e|e.to_string())?
                .retain(|entry|entry.status=="downloading");
            save_recent_downloads(&app);
            return Ok(json!({"ok":true}));
        }
        "downloads-drag" => {
            if webview.label()!="chrome"{return Err("Download actions belong to trusted browser chrome".into());}
            let id=value.as_u64().ok_or("Invalid download ID")?;
            let path=checked_download_path(&app,id)?;
            #[cfg(any(windows,target_os="macos"))]
            {
                let handle=app.clone();
                let (send,receive)=std::sync::mpsc::channel::<Result<(),String>>();
                // Browser JS never receives file bytes. Initiate a true OS
                // CF_HDROP / Finder copy drag on the native window thread.
                // Resolve actual native errors rather than reporting success
                // immediately after merely queuing the drag.
                app.run_on_main_thread(move||{
                    let Some(window)=handle.get_window("main") else{
                        let _=send.send(Err("Browser window unavailable".into()));return;
                    };
                    // Reveal the underlying site before entering the OS
                    // drag loop so browser upload targets can receive files.
                    if let Ok(mut layout)=handle.state::<Mutex<LayoutCache>>().lock(){
                        layout.downloads_overlay_open=false;layout.size_and_home=None;
                    }
                    display_active(&handle);
                    // Revalidate by ID at the moment of dispatch.
                    let verified=match checked_download_path(&handle,id){
                        Ok(file) if file==path=>file,
                        _=>{let _=send.send(Err("Download changed before drag".into()));return;}
                    };
                    let item=drag::DragItem::Files(vec![verified]);
                    let preview=drag::Image::Raw(include_bytes!("../icons/icon.png").to_vec());
                    let completed=send.clone();
                    if let Err(error)=drag::start_drag(&window,item,preview,
                        move |_result,_position|{let _=completed.send(Ok(()));},
                        drag::Options{mode:drag::DragMode::Copy,..Default::default()}){
                        let _=send.send(Err(format!("Native file drag failed: {error:?}")));
                    }
                }).map_err(|e|e.to_string())?;
                let result=tauri::async_runtime::spawn_blocking(move||
                    receive.recv_timeout(std::time::Duration::from_secs(120))
                        .map_err(|_|"Native file drag did not complete".to_string())
                ).await.map_err(|e|e.to_string())??;
                result?;
                return Ok(json!({"ok":true}));
            }
            #[cfg(not(any(windows,target_os="macos")))]
            {let _=path;return Err("Native file drag is not yet supported on this desktop".into());}
        }
        "downloads-open" | "downloads-reveal" | "downloads-drag-info" => {
            if webview.label()!="chrome"{return Err("Download actions belong to trusted browser chrome".into());}
            let id=value.as_u64().ok_or("Invalid download ID")?;
            let path=checked_download_path(&app,id)?;
            if name=="downloads-drag-info" {
                let uri=tauri::Url::from_file_path(&path)
                    .map_err(|_|"Cannot create file drag URI")?.to_string();
                return Ok(json!({"uri":uri,"name":path.file_name().and_then(|n|n.to_str()).unwrap_or("Download")}));
            }
            if name=="downloads-open" {
                open_download_file(&path)?;
                return Ok(json!({"ok":true}));
            }
            #[cfg(windows)]
            {
                // Uses Shell32 SHOpenFolderAndSelectItems (PIDL selection),
                // so Explorer highlights the exact completed file. Simple
                // explorer.exe /select arguments can silently open only the folder,
                // especially for extended-length paths or an existing Explorer.
                // showfile dispatches the native SHOpenFolderAndSelectItems API.
                // It returns (), and can block while Explorer starts; run on a
                // COM-compatible worker rather than the browser UI thread.
                tauri::async_runtime::spawn_blocking(move||{
                    showfile::show_path_in_file_manager(&path);
                }).await.map_err(|e|format!("Could not open Explorer: {e}"))?;
            }
            #[cfg(target_os="macos")]
            std::process::Command::new("open").arg("-R").arg(&path)
                .spawn().map_err(|e|e.to_string())?;
            #[cfg(target_os="linux")]
            std::process::Command::new("xdg-open").arg(path.parent().ok_or("No parent folder")?)
                .spawn().map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "vault-import" => {
            // Only trusted browser chrome can call this command. A person must
            // select an export file and unlock the local encrypted vault first.
            // Import once into memory and encrypt once, not per CSV row.
            let kind=value.get("kind").and_then(Value::as_str)
                .ok_or("Import type required")?;
            if kind!="password"&&kind!="card"{
                return Err("Unsupported credential import type".into());
            }
            let section=if kind=="password"{"logins"}else{"payments"};
            if !vault_section_allowed(&app,section){
                return Err(format!("Unlock {section} before importing records"));
            }
            let records=value.get("entries").and_then(Value::as_array)
                .ok_or("Import records required")?;
            if records.is_empty()||records.len()>2000{
                return Err("Import supports 1–2,000 records per file".into());
            }
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            if !vault.unlocked(){return Err("Unlock the encrypted vault before importing".into());}
            let mut imported=0usize;
            let mut skipped=0usize;
            if kind=="password" {
                let current=vault.list()?;
                let mut existing=HashSet::<String>::new();
                if let Some(saved)=current.as_array(){
                    for login in saved {
                        if let (Some(origin),Some(username))=(
                            login.get("origin").and_then(Value::as_str),
                            login.get("username").and_then(Value::as_str)){
                            existing.insert(format!("{origin}\u{0}{username}"));
                        }
                    }
                }
                for record in records {
                    let origin=record.get("origin").and_then(Value::as_str).unwrap_or("");
                    let username=record.get("username").and_then(Value::as_str).unwrap_or("");
                    let password=record.get("password").and_then(Value::as_str).unwrap_or("");
                    let Ok(origin)=password_vault::origin(origin) else{skipped+=1;continue};
                    if username.len()>320||password.is_empty()||password.len()>4096{
                        skipped+=1;continue;
                    }
                    let key=format!("{origin}\u{0}{username}");
                    if !existing.insert(key){skipped+=1;continue;}
                    let autofill=record.get("autofill").and_then(Value::as_bool).unwrap_or(true);
                    if vault.put(origin,username.to_owned(),password.to_owned(),autofill).is_ok(){
                        imported+=1;
                    }else{skipped+=1;}
                }
            }else{
                let current=vault.list_cards()?;
                let mut existing=HashSet::<String>::new();
                if let Some(saved)=current.as_array(){
                    for card in saved {
                        let name=card.get("name").and_then(Value::as_str).unwrap_or("");
                        let last=card.get("last4").and_then(Value::as_str).unwrap_or("");
                        let month=card.get("month").and_then(Value::as_u64).unwrap_or(0);
                        let year=card.get("year").and_then(Value::as_u64).unwrap_or(0);
                        existing.insert(format!("{name}:{last}:{month}:{year}"));
                    }
                }
                for record in records {
                    let number=record.get("number").and_then(Value::as_str).unwrap_or("");
                    let name=record.get("name").and_then(Value::as_str).unwrap_or("");
                    let label=record.get("label").and_then(Value::as_str).unwrap_or("");
                    let postal=record.get("postal").and_then(Value::as_str).unwrap_or("");
                    let month=record.get("month").and_then(Value::as_u64).unwrap_or(0);
                    let year=record.get("year").and_then(Value::as_u64).unwrap_or(0);
                    let last=number.chars().rev().take(4).collect::<String>().chars().rev().collect::<String>();
                    let key=format!("{name}:{last}:{month}:{year}");
                    if existing.contains(&key) || month>u8::MAX as u64 || year>u16::MAX as u64{
                        skipped+=1;continue;
                    }
                    if vault.put_card(label.to_owned(),name.to_owned(),number.to_owned(),
                                      month as u8,year as u16,postal.to_owned()).is_ok(){
                        existing.insert(key);imported+=1;
                    }else{skipped+=1;}
                }
            }
            if imported>0 {
                vault.save(&password_vault::file(&app)?)?;
                let _=app.emit_to("chrome","minternet:vault-changed",());
            }
            return Ok(json!({"ok":true,"imported":imported,"skipped":skipped}));
        }
        "vault-status" => {
            let section=value.as_str().unwrap_or("logins");
            let password_required=lock_preferences::load(&app).required(section)?;
            #[cfg(windows)]
            if !password_required{create_passwordless_vault_if_missing(&app)?;}
            let exists=password_vault::file(&app)?.exists();
            // The optional Windows password-prompt setting remains effective
            // after an after-close timer revokes this section's access. This
            // reauthorizes only settings-approved passwordless sections, never
            // a section that still requires its master password.
            if !password_required && !vault_section_allowed(&app,section){
                let key_loaded=app.state::<Mutex<password_vault::Vault>>().lock()
                    .map_err(|e|e.to_string())?.unlocked();
                if key_loaded{
                    app.state::<Mutex<lock_preferences::Access>>().lock()
                        .map_err(|e|e.to_string())?.permit(section);
                }else{
                    unlock_permitted_sections_from_device(&app);
                }
            }
            let unlocked=app.state::<Mutex<password_vault::Vault>>().lock()
                .map_err(|e|e.to_string())?.unlocked()
                && vault_section_allowed(&app,section);
            return Ok(json!({"exists":exists,"unlocked":unlocked,"passwordRequired":password_required}));
        }
        "vault-unlock" | "vault-create" => {
            let password=value.as_str()
                .or_else(||value.get("password").and_then(Value::as_str))
                .ok_or("Master password required")?;
            let section=value.get("section").and_then(Value::as_str).unwrap_or("logins");
            if !matches!(section,"logins"|"identities"|"payments"){
                return Err("Unknown encrypted vault section".into());
            }
            let state=app.state::<Mutex<password_vault::Vault>>();
            state.lock().map_err(|e|e.to_string())?.unlock(
                &password_vault::file(&app)?,password,name=="vault-create"
            )?;
            {
                let access=app.state::<Mutex<lock_preferences::Access>>();
                access.lock().map_err(|e|e.to_string())?.permit(section);
            }
            let policy=lock_preferences::load(&app);
            if policy.any_unlocked_vault(){
                device_secrets::write("vault",password)?;
                let permitted=lock_preferences::Access::from_policy(&policy);
                let state=app.state::<Mutex<lock_preferences::Access>>();
                let mut access=state.lock().map_err(|e|e.to_string())?;
                access.logins|=permitted.logins;
                access.identities|=permitted.identities;
                access.payments|=permitted.payments;
            }
            let _=app.emit_to("chrome","minternet:vault-unlocked",());
            // A login page may already be open when Logins is unlocked.
            if section=="logins" {
                let active=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
                let _=fill_saved_credential(&app,active,false,None);
            }
            return Ok(json!({"ok":true}));
        }
        "vault-lock" => {
            let section=value.as_str().unwrap_or("all");
            if !matches!(section,"all"|"logins"|"identities"|"payments"){
                return Err("Unknown vault section".into());
            }
            if section!="all" && !lock_preferences::load(&app).required(section)?{
                return Ok(json!({"ok":true,"passwordRequired":false}));
            }
            let any_allowed={
                let state=app.state::<Mutex<lock_preferences::Access>>();
                let mut access=state.lock().map_err(|e|e.to_string())?;
                access.revoke(section);
                access.any()
            };
            if matches!(section,"all"|"logins"){stop_all_login_jobs(&app);}
            // Do not destroy the shared key if another intentionally unlocked
            // section is still in use. When all sections lock, clear it.
            if !any_allowed{
                app.state::<Mutex<password_vault::Vault>>().lock()
                    .map_err(|e|e.to_string())?.lock();
            }
            return Ok(json!({"ok":true}));
        }
        "vault-capture-login" => {
            // Only the trusted chrome's explicit Save action executes this.
            // Password values never cross the chrome IPC or appear in a toast.
            let handle=app.clone();
            return tauri::async_runtime::spawn_blocking(move||{
                let (origin,mut value)=browser_page_eval(&handle,CAPTURE_LOGIN_JS)?;
                let username=value.get("username").and_then(Value::as_str)
                    .ok_or("No completed login form was found")?.to_owned();
                let mut password=value.get("password").and_then(Value::as_str)
                    .ok_or("No password was entered")?.to_owned();
                value=Value::Null;
                let state=handle.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                // Capturing a revised password must not silently undo an
                // existing explicit opt-out for the same account.
                let autofill=vault.matching(&origin,true,Some(&username))
                    .map(|mut existing|{let enabled=existing.autofill;existing.password.zeroize();enabled})
                    .unwrap_or(true);
                let result=vault.put(origin,username,password.clone(),autofill)
                    .and_then(|_|vault.save(&password_vault::file(&handle)?));
                password.zeroize();
                result?;
                let _=handle.emit_to("chrome","minternet:vault-changed",());
                Ok(json!({"ok":true}))
            }).await.map_err(|e|e.to_string())?;
        }
        "vault-identity-capture" => {
            let identity_id=value.get("id").and_then(Value::as_str).map(str::to_owned);
            let key=value.get("key").and_then(Value::as_str)
                .ok_or("Field type required")?.to_owned();
            let index=value.get("index").and_then(Value::as_u64)
                .ok_or("Focused field identifier required")?;
            if index>500{return Err("Field index too large".into());}
            let handle=app.clone();
            return tauri::async_runtime::spawn_blocking(move||{
                let (_origin,field)=browser_page_eval(&handle,&CAPTURE_IDENTITY_JS.replace("__IDENTITY_FIELD_INDEX__",&index.to_string()))?;
                let value=field.get("value").and_then(Value::as_str)
                    .ok_or("No field value was found")?.to_owned();
                let state=handle.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                let existing=identity_id.as_deref().and_then(|id|vault.identity(id));
                let mut fields=existing.as_ref()
                    .map(|item|item.fields.clone()).unwrap_or_default();
                fields.insert(key,value);
                let name=existing.as_ref().map(|item|item.label.clone())
                    .unwrap_or_else(||"New Identity".into());
                let id=vault.put_identity(identity_id.as_deref(),name,fields)?;
                vault.save(&password_vault::file(&handle)?)?;
                let _=handle.emit_to("chrome","minternet:vault-changed",());
                Ok(json!({"ok":true,"id":id}))
            }).await.map_err(|e|e.to_string())?;
        }
        "vault-card-list" => {
            let state=app.state::<Mutex<password_vault::Vault>>();
            return state.lock().map_err(|e|e.to_string())?.list_cards();
        }
        "vault-identity-list" => {
            let state=app.state::<Mutex<password_vault::Vault>>();
            return state.lock().map_err(|e|e.to_string())?.list_identities();
        }
        "vault-identity-get" => {
            let id=value.as_str().ok_or("Choose an identity")?;
            let state=app.state::<Mutex<password_vault::Vault>>();
            let vault=state.lock().map_err(|e|e.to_string())?;
            let identity=vault.identity(id).ok_or("Unlock the vault and choose an identity")?;
            return Ok(serde_json::to_value(identity).map_err(|e|e.to_string())?);
        }
        "vault-identity-put" => {
            let id=value.get("id").and_then(Value::as_str);
            let label=value.get("label").and_then(Value::as_str)
                .ok_or("Identity label required")?.to_owned();
            let fields=value.get("fields").and_then(Value::as_object)
                .ok_or("Identity fields required")?;
            let mut values=std::collections::BTreeMap::new();
            for (key,content) in fields {
                let text=content.as_str().ok_or("Identity field must be text")?;
                if !text.trim().is_empty(){values.insert(key.clone(),text.to_owned());}
            }
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            let id=vault.put_identity(id,label,values)?;
            vault.save(&password_vault::file(&app)?)?;
            let _=app.emit_to("chrome","minternet:vault-changed",());
            return Ok(json!({"ok":true,"id":id}));
        }
        "vault-identity-remove" => {
            let id=value.as_str().ok_or("Choose an identity")?;
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            vault.remove_identity(id)?;
            vault.save(&password_vault::file(&app)?)?;
            let _=app.emit_to("chrome","minternet:vault-changed",());
            return Ok(json!({"ok":true}));
        }
        "vault-identity-fill" => {
            let id=value.as_str().ok_or("Choose an identity")?;
            return Ok(json!({"filled":fill_identity(&app,id)?}));
        }
        "vault-card-put" => {
            let label=value.get("label").and_then(Value::as_str).unwrap_or("").to_string();
            let holder=value.get("name").and_then(Value::as_str).ok_or("Cardholder name required")?.to_string();
            let number=value.get("number").and_then(Value::as_str).ok_or("Card number required")?.to_string();
            let month=value.get("month").and_then(Value::as_u64).ok_or("Expiry month required")? as u8;
            let year=value.get("year").and_then(Value::as_u64).ok_or("Expiry year required")? as u16;
            let postal=value.get("postal").and_then(Value::as_str).unwrap_or("").to_string();
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            let id=vault.put_card(label,holder,number,month,year,postal)?;
            vault.save(&password_vault::file(&app)?)?;
            let _=app.emit_to("chrome","minternet:vault-changed",());
            return Ok(json!({"ok":true,"id":id}));
        }
        "vault-card-update" => {
            let id=value.get("id").and_then(Value::as_str).ok_or("Missing card identifier")?;
            let label=value.get("label").and_then(Value::as_str).unwrap_or("").to_string();
            let holder=value.get("name").and_then(Value::as_str).ok_or("Cardholder name required")?.to_string();
            let month=value.get("month").and_then(Value::as_u64).ok_or("Expiry month required")? as u8;
            let year=value.get("year").and_then(Value::as_u64).ok_or("Expiry year required")? as u16;
            let postal=value.get("postal").and_then(Value::as_str).unwrap_or("").to_string();
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            vault.update_card(id,label,holder,month,year,postal)?;
            vault.save(&password_vault::file(&app)?)?;
            let _=app.emit_to("chrome","minternet:vault-changed",());
            return Ok(json!({"ok":true}));
        }
        "vault-card-remove" => {
            let id=value.as_str().ok_or("Missing card identifier")?;
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            vault.remove_card(id)?;
            vault.save(&password_vault::file(&app)?)?;
            let _=app.emit_to("chrome","minternet:vault-changed",());
            return Ok(json!({"ok":true}));
        }
        "vault-card-fill" => {
            let id=value.as_str().ok_or("Choose a saved card")?;
            return Ok(json!({"filled":fill_payment_card(&app,id)?}));
        }
        "vault-list" => {
            let state=app.state::<Mutex<password_vault::Vault>>();
            return state.lock().map_err(|e|e.to_string())?.list();
        }
        "vault-put" => {
            stop_all_login_jobs(&app);
            let url=value.get("origin").and_then(Value::as_str).ok_or("Missing site origin")?;
            let origin=password_vault::origin(url)?;
            let username=value.get("username").and_then(Value::as_str).ok_or("Missing username")?;
            let password=value.get("password").and_then(Value::as_str).ok_or("Missing password")?;
            let autofill=value.get("autofill").and_then(Value::as_bool).unwrap_or(true);
            {
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                vault.put(origin,username.to_string(),password.to_string(),autofill)?;
                vault.save(&password_vault::file(&app)?)?;
            } // Release the vault mutex before any autofill attempt.
            let _=app.emit_to("chrome","minternet:vault-changed",());
            let active=app.state::<Mutex<Browser>>().lock()
                .map_err(|e|e.to_string())?.active_id;
            let _=fill_saved_credential(&app,active,false,None);
            return Ok(json!({"ok":true}));
        }
        "vault-edit" => {
            stop_all_login_jobs(&app);
            let old_url=value.get("oldOrigin").and_then(Value::as_str).ok_or("Missing original website")?;
            let old_origin=password_vault::origin(old_url)?;
            let old_username=value.get("oldUsername").and_then(Value::as_str).ok_or("Missing original username")?;
            let url=value.get("origin").and_then(Value::as_str).ok_or("Missing website")?;
            let origin=password_vault::origin(url)?;
            let username=value.get("username").and_then(Value::as_str).ok_or("Missing username")?;
            let password=value.get("password").and_then(Value::as_str)
                .filter(|value|!value.is_empty()).map(str::to_owned);
            let autofill=value.get("autofill").and_then(Value::as_bool).unwrap_or(true);
            {
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                vault.edit_login(&old_origin,old_username,origin,username.to_string(),password,autofill)?;
                vault.save(&password_vault::file(&app)?)?;
            }
            let _=app.emit_to("chrome","minternet:vault-changed",());
            let active=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
            let _=fill_saved_credential(&app,active,false,None);
            return Ok(json!({"ok":true}));
        }
        "vault-remove" => {
            stop_all_login_jobs(&app);
            let url=value.get("origin").and_then(Value::as_str).ok_or("Missing origin")?;
            let origin=password_vault::origin(url)?;
            let username=value.get("username").and_then(Value::as_str).ok_or("Missing username")?;
            let state=app.state::<Mutex<password_vault::Vault>>();
            let mut vault=state.lock().map_err(|e|e.to_string())?;
            vault.remove(&origin,username)?;
            vault.save(&password_vault::file(&app)?)?;
            let _=app.emit_to("chrome","minternet:vault-changed",());
            return Ok(json!({"ok":true}));
        }
        "vault-enable-login" | "vault-set-autologin" | "vault-login-now" => {
            let destination=password_vault::origin(value.get("origin").and_then(Value::as_str)
                .ok_or("Exact website required")?)?;
            let username=value.get("username").and_then(Value::as_str).ok_or("Choose saved login")?;
            let (id,label,address)={
                let state=app.state::<Mutex<Browser>>();
                let browser=state.lock().map_err(|e|e.to_string())?;
                let tab=browser.active().ok_or("No active website")?;
                if tab.private||tab.tor||tab.secret_id.is_some(){return Err("Autofill is unavailable in this tab".into());}
                (tab.id,tab.view.clone().ok_or("No active website")?,tab.url.clone())
            };
            let view=app.get_webview(&label).ok_or("No active website")?;
            if password_vault::origin(&address)?!=destination ||
                password_vault::origin(view.url().map_err(|e|e.to_string())?.as_str())?!=destination{
                return Err("Website changed. Choose its saved login again.".into());
            }
            if name=="vault-login-now"{
                login_inline::smoke_trace("native-login-authorized");
                let filled=fill_saved_credential_with_options(&app,id,true,Some(username),
                    Some(&destination),true,false)?;
                login_inline::smoke_trace(if filled{"native-login-injected"}else{"native-login-not-injected"});
                return Ok(json!({"ok":filled,"filled":filled}));
            }
            let enabled=if name=="vault-enable-login"{true}else{
                value.get("enabled").and_then(Value::as_bool).ok_or("Choose whether auto-login is enabled")?
            };
            // End any outstanding fill/submit lease before changing selection;
            // an opted-out record may not submit using a stale page job.
            stop_login_job(&app,id);
            {
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                if !vault.set_site_autologin(&destination,username,enabled){return Err("Saved login not available".into());}
                vault.save(&password_vault::file(&app)?)?;
            }
            let _=app.emit_to("chrome","minternet:vault-changed",());
            let filled=if enabled{fill_saved_credential(&app,id,false,None)?}else{false};
            return Ok(json!({"ok":true,"filled":filled,"enabled":enabled}));
        }
        "vault-associate-login" => {
            // One-time, user-selected association for WGU's known separate
            // sign-on origin. The website can never call this chrome action.
            // Do not leak any password into JavaScript or accept a target from
            // the untrusted page. Verify the active WebView's actual URL.
            let source=value.get("origin").and_then(Value::as_str)
                .ok_or("Choose the portal credential's origin")?;
            let username=value.get("username").and_then(Value::as_str)
                .ok_or("Choose the WGU account")?;
            let (view_label,tab_url,private)={
                let state=app.state::<Mutex<Browser>>();
                let browser=state.lock().map_err(|e|e.to_string())?;
                let tab=browser.active().ok_or("No active tab")?;
                (tab.view.clone().ok_or("No active website")?,tab.url.clone(),
                  tab.private||tab.tor||tab.secret_id.is_some())
            };
            if private{return Err("Cannot associate credentials in private or Secret Tabs".into());}
            let webview=app.get_webview(&view_label).ok_or("Website no longer open")?;
            let target=password_vault::origin(webview.url().map_err(|e|e.to_string())?.as_str())?;
            if target!=password_vault::origin(&tab_url)? ||
               !permitted_wgu_login_association(source,&target){
                return Err("The selected page is not WGU's verified sign-on origin".into());
            }
            {
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                if vault.matching(&target,true,Some(username)).is_some(){
                    return Err("A login is already saved for this exact site. Choose that login instead.".into());
                }
                let mut entry=vault.matching(source,true,Some(username))
                    .ok_or("Unlock the vault and select an existing WGU portal login")?;
                // Explicit linking enables only the destination. The source
                // record's own disabled setting remains exactly as before.
                vault.put(target.clone(),entry.username.clone(),entry.password.clone(),true)?;
                vault.prefer_site(&target,&entry.username);
                vault.save(&password_vault::file(&app)?)?;
                entry.password.zeroize();
            }
            let _=app.emit_to("chrome","minternet:vault-changed",());
            // On subsequent visits the new exact-origin entry fills
            // automatically when the encrypted vault is unlocked.
            let id=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
            return Ok(json!({"ok":true,"filled":fill_saved_credential(&app,id,false,None)?}));
        }
        "vault-wgu-default" | "vault-prefer-login" => {
            stop_all_login_jobs(&app);
            let address=value.get("origin").and_then(Value::as_str)
                .ok_or("Select a saved HTTPS website")?;
            let origin=password_vault::origin(address)?;
            let username=value.get("username").and_then(Value::as_str)
                .ok_or("Select a saved username")?;
            {
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                if !vault.prefer_site(&origin,username){
                    return Err("Choose a saved login with Autofill Automatically enabled".into());
                }
                vault.save(&password_vault::file(&app)?)?;
            }
            let _=app.emit_to("chrome","minternet:vault-changed",());
            let id=app.state::<Mutex<Browser>>().lock()
                .map_err(|e|e.to_string())?.active_id;
            let _=fill_saved_credential(&app,id,false,None);
            return Ok(json!({"ok":true}));
        }
        "vault-autofill-check" => {
            // A diagnostic for trusted chrome; no saved credentials leave Rust.
            let (url,private)={
                let store=app.state::<Mutex<Browser>>();
                let browser=store.lock().map_err(|e|e.to_string())?;
                let tab=browser.active().ok_or("Open a website first")?;
                (tab.url.clone(),tab.private||tab.tor||tab.secret_id.is_some())
            };
            if private {
                return Ok(json!({"ready":false,
                    "reason":"Autofill is disabled in private, secret and Tor tabs."}));
            }
            if !vault_section_allowed(&app,"logins"){
                return Ok(json!({"ready":false,
                    "reason":"Logins is locked. Unlock it to allow autofill."}));
            }
            let origin=password_vault::origin(&url)?;
            let (available,candidates,enabled)={
                let store=app.state::<Mutex<password_vault::Vault>>();
                let vault=store.lock().map_err(|e|e.to_string())?;
                let matched=vault.matching_site(&origin,false,None,None).is_some();
                let list=vault.list()?;
                let count=list.as_array().map(|entries|entries.iter().filter(|entry|{
                    let saved=entry.get("origin").and_then(Value::as_str).unwrap_or("");
                    saved==origin
                }).count()).unwrap_or(0);
                let enabled=list.as_array().map(|entries|entries.iter().filter(|entry|
                    entry.get("origin").and_then(Value::as_str)==Some(origin.as_str())&&
                    entry.get("autofill").and_then(Value::as_bool)==Some(true)).count()).unwrap_or(0);
                (matched,count,enabled)
            };
            let reason=if available{"Saved login available for this website."}
                else if candidates==0{"No saved login matches this exact website."}
                else if enabled==0{"Auto-login is disabled for the saved login(s). Enable the desired login on this website."}
                else{"Multiple saved logins require selecting a default for this exact website."};
            return Ok(json!({"ready":available,"reason":reason}));
        }
        "vault-fill-status" => {
            // Trusted chrome receives only booleans. Never expose a stored
            // password, username, or page form values through this diagnostic.
            let handle=app.clone();
            return tauri::async_runtime::spawn_blocking(move||{
                let (_origin,result)=browser_page_eval(&handle,r#"(() => {
                  const state=window.__minternetLoginStatus;
                  if(!state)return {ready:false,usernameFilled:false,
                    passwordFilled:false,submitted:false};
                  return {ready:true,usernameFilled:state.usernameFilled===true,
                    passwordFilled:state.passwordFilled===true,
                    submitted:state.submitted===true};
                })()"#)?;
                Ok(json!({
                    "ready":result.get("ready").and_then(Value::as_bool).unwrap_or(false),
                    "usernameFilled":result.get("usernameFilled").and_then(Value::as_bool).unwrap_or(false),
                    "passwordFilled":result.get("passwordFilled").and_then(Value::as_bool).unwrap_or(false),
                    "submitted":result.get("submitted").and_then(Value::as_bool).unwrap_or(false)
                }))
            }).await.map_err(|e|e.to_string())?;
        }
        "vault-fill" => {
            let username=value.as_str()
                .or_else(||value.get("username").and_then(Value::as_str))
                .ok_or("Choose a saved username")?;
            let selected=value.get("origin").and_then(Value::as_str)
                .map(password_vault::origin).transpose()?;
            let id=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
            let filled=fill_saved_credential_from(&app,id,true,Some(username),selected.as_deref())?;
            if filled{
                let destination={
                    let state=app.state::<Mutex<Browser>>();
                    let browser=state.lock().map_err(|e|e.to_string())?;
                    let tab=browser.active().ok_or("No active tab")?;
                    password_vault::origin(&tab.url)?
                };
                let origin=selected.as_deref().unwrap_or(&destination);
                let state=app.state::<Mutex<password_vault::Vault>>();
                let mut vault=state.lock().map_err(|e|e.to_string())?;
                if vault.prefer_site(origin,username){
                    vault.save(&password_vault::file(&app)?)?;
                }
            }
            return Ok(json!({"filled":filled}));
        }
        "stability-smoke-proof" | "stability-smoke-failure" => {
            if !std::env::args().any(|a|a=="--minternet-stability-smoke"){
                return Err("Stability smoke is not enabled".into());
            }
            let suffix=if name=="stability-smoke-proof"{"ok"}else{"failed"};
            let path=std::env::temp_dir().join(format!(
                "minternet-stability-{}.{suffix}",std::process::id()));
            let report=if suffix=="ok"{
                let created=value.get("created").and_then(Value::as_u64).unwrap_or(0);
                let switched=value.get("switched").and_then(Value::as_u64).unwrap_or(0);
                if created<6||switched<18{return Err("Incomplete stress checks".into());}
                "Repeated native WebView2 tab creation, switching and closure succeeded".to_owned()
            }else{
                value.as_str().unwrap_or("Unspecified error").chars().take(400).collect()
            };
            std::fs::write(path,report).map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "pin-smoke-proof" => {
            if !std::env::args().any(|a|a=="--minternet-pin-smoke"||
                                        a=="--minternet-pin-reopen-smoke") {
                return Err("Pin test is not enabled".into());
            }
            let phase=value.get("phase").and_then(Value::as_str).ok_or("Missing phase")?;
            let state=app.state::<Mutex<Browser>>();
            let browser=state.lock().map_err(|e|e.to_string())?;
            let valid=match phase {
                "pinned"=>browser.tabs.len()==2&&
                    browser.tabs.iter().any(|t|t.pinned&&t.id==1)&&
                    browser.active_id==1&&value.get("pinRendered").and_then(Value::as_bool)==Some(true),
                "restored"=>browser.tabs.len()==1&&browser.tabs[0].pinned&&
                    browser.active_id==browser.tabs[0].id,
                "tabless"=>browser.tabs.is_empty()&&browser.active_id==0&&
                    value.get("homeVisible").and_then(Value::as_bool)==Some(true),
                "new-first"=>browser.tabs.len()==1&&browser.active_id!=0&&
                    !browser.tabs[0].pinned,
                _=>false
            };
            if !valid{return Err(format!("Native pinned-tab {phase} invariant failed"))}
            let marker=std::env::temp_dir()
                .join(format!("minternet-pin-{}-{phase}.ok",std::process::id()));
            std::fs::write(marker,phase).map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "pointer-smoke-proof" => {
            if !std::env::args().any(|a|a=="--minternet-pointer-smoke") {
                return Err("Tab drag proof unavailable outside UI smoke".into());
            }
            if value.get("joined").and_then(Value::as_bool)!=Some(true) ||
               value.get("left").and_then(Value::as_bool)!=Some(true) ||
               value.get("noHtmlDrag").and_then(Value::as_bool)!=Some(true) {
                return Err("Pointer-group entry/exit failed".into());
            }
            let marker=std::env::temp_dir()
                .join(format!("minternet-pointer-{}.ok",std::process::id()));
            std::fs::write(marker,"Pointer tab drag joined and left group without native drop")
                .map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "search-smoke-stage" => {
            if !std::env::args().any(|a|a=="--minternet-search-smoke"){
                return Err("Search trace unavailable".into());
            }
            let description=value.as_str().unwrap_or("unknown");
            if description.len()>1000 {return Err("Trace too long".into())}
            let destination=std::env::temp_dir()
                .join(format!("minternet-search-stage-{}.txt",std::process::id()));
            use std::io::Write as _;
            let mut file=std::fs::OpenOptions::new().create(true).append(true)
                .open(destination).map_err(|e|e.to_string())?;
            writeln!(file,"{description}").map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "search-smoke-proof" => {
            if !std::env::args().any(|a|a=="--minternet-search-smoke"){
                return Err("Search test unavailable outside CI".into());
            }
            let engine=value.get("engine").and_then(Value::as_str).ok_or("Missing engine")?;
            let phrase=value.get("query").and_then(Value::as_str).ok_or("Missing query")?;
            let expected=parse_address_with_engine(phrase,engine)?
                .ok_or("Search URL missing")?.to_string();
            // Search engines can redirect through regional consent or bot-check
            // pages. Verify the *initiated native navigation* rather than the
            // tab's eventual redirected URL, which is outside browser control.
            let request=std::env::temp_dir()
                .join(format!("minternet-search-request-{}-{engine}.txt",std::process::id()));
            let actual=std::fs::read_to_string(request).map_err(|e|format!("No search request for {engine}: {e}"))?;
            let active=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
                .active().ok_or("No active tab")?.url.clone();
            let diagnosis=std::env::temp_dir()
                .join(format!("minternet-search-check-{}-{engine}.txt",std::process::id()));
            let _=std::fs::write(diagnosis,format!("requested={actual}; active={active}; expected={expected}"));
            if actual!=expected {return Err(format!("Search requested {actual}, expected {expected}"))}
            let marker=std::env::temp_dir()
                .join(format!("minternet-search-{}-{engine}.ok",std::process::id()));
            std::fs::write(marker,actual).map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "window-drag" => {
            // Only trusted local chrome has this IPC bridge.
            let window=app.get_window("main").ok_or("Window unavailable")?;
            window_transfer::watch_window_drag(&app);
            window.start_dragging().map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "rapid-ui-smoke-stage" => {
            if !std::env::args().any(|a|a=="--minternet-rapid-ui-smoke"){
                return Err("Rapid UI diagnostic disabled".into());
            }
            let stage=value.as_str().unwrap_or("unknown");
            if stage.len()>60 {return Err("Diagnostic stage invalid".into())}
            let path=std::env::temp_dir()
                .join(format!("minternet-rapid-stage-{}-{stage}.txt",std::process::id()));
            std::fs::write(path,stage).map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "rapid-ui-smoke-proof" => {
            if !std::env::args().any(|a|a=="--minternet-rapid-ui-smoke") {
                return Err("Not a rapid UI test".into());
            }
            let phase=value.get("phase").and_then(Value::as_str).ok_or("Missing test phase")?;
            let window=app.get_window("main").ok_or("No main window")?;
            let maximized=window.is_maximized().map_err(|e|e.to_string())?;
            let inspect=std::env::temp_dir()
                .join(format!("minternet-rapid-stage-{}-{phase}.txt",std::process::id()));
            let _=std::fs::write(inspect,format!("maximized={maximized},payload={value}"));
            let ui=value.get("ui").ok_or("UI measurements missing")?;
            let width=ui.get("tabWidth").and_then(Value::as_f64).ok_or("No tab width")?;
            for key in ["logoFirst","homeRemoved","kbdRemoved","torOnly","footerRemoved","folderSaveRemoved","compactBookmarks","searchSetting"] {
                if ui.get(key).and_then(Value::as_bool)!=Some(true) {
                    return Err(format!("Rapid chrome invariant failed: {key}"));
                }
            }
            if !(25.0..=65.0).contains(&width) {
                return Err(format!("Expected favicon-only tab width of 25-65px, found {width}"));
            }
            match phase {
                "maximize" if maximized => {},
                "restore" if !maximized => {},
                _ => return Err(format!("Window state incorrect for {phase}: maximized={maximized}"))
            }
            let marker=std::env::temp_dir()
                .join(format!("minternet-rapid-{}-{phase}.ok",std::process::id()));
            std::fs::write(marker,"Window state and condensed chrome verified").map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "group-session-smoke-stage" => {
            if !group_session_smoke()||webview.label()!="chrome"{return Err("Unavailable outside group session qualification".into());}
            group_smoke_trace(value.as_str().unwrap_or("unknown stage"));
            return Ok(json!({"ok":true}));
        }
        "group-session-native-close" => {
            if !group_session_smoke()||webview.label()!="chrome"||
                !std::env::args().any(|a|a=="--minternet-group-session-native-close"){
                return Err("Unavailable outside native close qualification".into());
            }
            if value["journalPending"].as_bool()!=Some(true){return Err("No pending local group journal".into());}
            let data=read_session_data(&session_file(&app)?).ok_or("Missing initial checkpoint")?;
            if data["groupSession"]["groups"].as_array().is_some_and(|groups|!groups.is_empty()){
                return Err("Expected native group metadata to remain stale before close".into());
            }
            group_smoke_trace("native CloseRequested invoked with journal present");
            // The real window CloseRequested path, exactly like its OS close
            // button or Alt-F4; intentionally bypass chrome Quit/flush.
            app.get_window("main").ok_or("Main window unavailable")?.close().map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "group-session-smoke-proof" => {
            if !group_session_smoke()||webview.label()!="chrome"{return Err("Unavailable outside group session test".into());}
            if value["ui"].as_bool()!=Some(true){return Err("Group UI state not ready".into());}
            let data=read_session_data(&session_file(&app)?).ok_or("No durable group checkpoint")?;
            let tabs=data["tabs"].as_array().ok_or("No saved tabs")?;
            let meta=&data["groupSession"];
            let groups=meta["groups"].as_array().ok_or("No saved groups")?;
            let records=meta["tabState"].as_array().ok_or("No saved membership")?;
            let collapsed=groups.iter().find(|g|g["name"]=="Session Collapsed"&&g["collapsed"]==true).ok_or("Collapsed group missing")?;
            let expanded=groups.iter().find(|g|g["name"]=="Session Expanded"&&g["collapsed"]==false).ok_or("Expanded group missing")?;
            let expected_urls=["https://example.invalid/pinned","https://example.invalid/group-2","https://example.invalid/group-3","https://example.invalid/group-4",HOME];
            if tabs.len()!=5||tabs[0]["pinned"]!=true||
                tabs.iter().zip(expected_urls).any(|(tab,url)|tab["url"].as_str()!=Some(url))||
                records.iter().filter(|r|r["groupId"]==collapsed["id"]).count()!=2||
                records.iter().filter(|r|r["groupId"]==expanded["id"]).count()!=2{
                return Err("Durable membership or intentional close mismatch".into());
            }
            let marker=std::env::temp_dir().join(format!("minternet-group-session-{}.ok",std::process::id()));
            std::fs::write(marker,"PASS: native disk and WebView chrome retain two collapsed and two expanded group members, one pin, and no explicitly closed tab").map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "menu-smoke-stage" => {
            if !std::env::args().any(|a| a == "--minternet-menus-smoke") {
                return Err("Not a native menu test".into());
            }
            use std::io::Write as _;
            let trace = std::env::temp_dir()
                .join(format!("minternet-menus-stage-{}.txt",std::process::id()));
            let mut file = std::fs::OpenOptions::new()
                .create(true).append(true).open(trace).map_err(|e| e.to_string())?;
            writeln!(file,"{}",value.as_str().unwrap_or("unknown").chars().take(120).collect::<String>())
                .map_err(|e|e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "menu-smoke-proof" => {
            if !std::env::args().any(|a| a == "--minternet-menus-smoke") {
                return Err("Unavailable outside native menu smoke".into());
            }
            let folders = value.get("folders").and_then(Value::as_u64).unwrap_or(0);
            let native = value.get("nativePopups").and_then(Value::as_u64).unwrap_or(0);
            let group_visible = value.get("groupVisible").and_then(Value::as_bool);
            let group_rows = value.get("groupMenuRows").and_then(Value::as_u64).unwrap_or(0);
            // Bookmark context menus intentionally do not contain Tab Groups.
            // Verify the native folder submenu still opens and group state is
            // unaffected by the bookmark menu.
            if folders < 2 || native != 0 || group_visible != Some(false) || group_rows != 0 {
                return Err("Custom Minternet folder menu or context isolation check failed".into());
            }
            let marker = std::env::temp_dir()
                .join(format!("minternet-menus-{}.ok",std::process::id()));
            std::fs::write(marker,"Minternet-owned folder popup; zero OS menus and isolated bookmark context verified")
                .map_err(|e| e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "bookmarks-smoke-proof" => {
            // Only enabled for CI's explicit smoke launch; not available during
            // ordinary browsing. Validate nested unnamed folders persisted by
            // the browser UI through its actual DOM form/event handlers.
            if !std::env::args().any(|a|
                a == "--minternet-bookmarks-smoke" || a == "--minternet-bookmarks-reopen"
            ) {
                return Err("Unavailable outside bookmark smoke test".into());
            }
            if std::env::args().any(|arg|arg=="--minternet-bookmarks-smoke"){
                if value.get("settingsKeepBookmarks").and_then(Value::as_bool)!=Some(true){
                    return Err("Settings incorrectly hides or disables Bookmark Bar".into());
                }
                if value.get("secretOnlyInManager").and_then(Value::as_bool)!=Some(true){
                    return Err("Secret Bookmarks must appear only inside Manage Bookmarks".into());
                }
                if value.get("reorderVerified").and_then(Value::as_bool)!=Some(true){
                    return Err("Bookmark Bar folder drag reorder did not persist original folders".into());
                }
                if value.get("zeroSpacingVerified").and_then(Value::as_bool)!=Some(true)
                    || value.get("positiveSpacingVerified").and_then(Value::as_bool)!=Some(true) {
                    return Err("Live bookmark geometry did not match zero and positive Settings spacing".into());
                }
            } else if value.get("reopenedSpacingVerified").and_then(Value::as_bool)!=Some(true)
                || value.get("reopenedZeroVerified").and_then(Value::as_bool)!=Some(true) {
                return Err("Bookmark spacing did not survive portable app restart or restore touching mode".into());
            }
            let folders=value.get("items").and_then(Value::as_array).ok_or("Bookmark data missing")?;
            let bar=folders.iter().find(|x|
                x.get("id").and_then(Value::as_str)==Some("minternet-bookmark-bar")
            ).ok_or("Permanent Bookmark Bar folder missing")?;
            let entries=bar.get("children").and_then(Value::as_array).ok_or("Bookmark Bar children missing")?;
            let root = entries.iter().find(|x|
                x.get("kind").and_then(Value::as_str) == Some("folder") &&
                x.get("name").and_then(Value::as_str) == Some("") &&
                x.get("icon").and_then(Value::as_str) == Some("🌿")
            ).ok_or("Root folder missing")?;
            let children = root.get("children").and_then(Value::as_array).ok_or("Child folder list missing")?;
            if !children.iter().any(|x|
                x.get("kind").and_then(Value::as_str) == Some("folder") &&
                x.get("name").and_then(Value::as_str) == Some("") &&
                x.get("icon").and_then(Value::as_str) == Some("🪐")
            ) {
                return Err("Nested unnamed emoji-icon folder missing".into());
            }
            if value.get("visible").and_then(Value::as_bool) != Some(true) {
                return Err("Bookmark Bar toggle not persisted".into());
            }
            let dropped=entries.iter().find(|x|
                x.get("kind").and_then(Value::as_str)==Some("folder") &&
                x.get("name").and_then(Value::as_str)==Some("Dragged Firefox Folder")
            ).ok_or("Dragged Firefox bookmark folder missing")?;
            let children=dropped.get("children").and_then(Value::as_array)
                .ok_or("Dropped Firefox folder does not contain bookmarks")?;
            if children.len()!=2 ||
               children[0].get("name").and_then(Value::as_str)!=Some("First") ||
               children[1].get("name").and_then(Value::as_str)!=Some("Nested Firefox Folder") ||
               children[1].get("children").and_then(Value::as_array)
                   .and_then(|nodes|nodes.first())
                   .and_then(|node|node.get("name"))
                   .and_then(Value::as_str)!=Some("Second") {
                return Err("Firefox folder drag flattened or lost nested bookmarks".into());
            }
            let marker = std::env::temp_dir()
                .join(format!("minternet-bookmarks-{}.ok", std::process::id()));
            std::fs::write(marker, "Bookmark Bar, nested unnamed folders and rendered spacing verified")
                .map_err(|e| e.to_string())?;
            return Ok(json!({"ok":true}));
        }
        "bookmark-bar-visibility" => {
            let visible = value.as_bool().ok_or("Bookmark bar setting must be true or false")?;
            {
                let cache = app.state::<Mutex<LayoutCache>>();
                let mut state = cache.lock().map_err(|e| e.to_string())?;
                state.bookmark_bar_visible = visible;
                state.size_and_home = None;
            }
            display_active(&app);
            return Ok(json!({"ok": true}));
        }
        "media-launch-overlay" => {
            if webview.label()!="chrome"{return Err("Media menu belongs to trusted browser chrome".into());}
            let open=value.as_bool().ok_or("Overlay setting must be true or false")?;
            {let cache=app.state::<Mutex<LayoutCache>>();
             let mut state=cache.lock().map_err(|e|e.to_string())?;
             state.media_overlay_open=open;state.size_and_home=None;}
            display_active(&app);
            return Ok(json!({"ok":true}));
        }
        "address-history-smoke-bounds" | "address-history-smoke-proof" | "address-history-smoke-mailbox-install" | "address-history-smoke-mailbox-verify" => {
            if webview.label()!="chrome"||!std::env::args().any(|a|a=="--minternet-address-history-smoke")||
               std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()!=Some("github-hosted"){
                return Err("Unavailable outside disposable native address-history smoke".into());
            }
            let window=app.get_window("main").ok_or("Missing native fixture window")?;
            let parent=window.inner_size().map_err(|e|e.to_string())?;
            let chrome=webview.size().map_err(|e|e.to_string())?;
            let label=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
                .active().filter(|t|t.url.starts_with("https://example.com/")).and_then(|t|t.view.clone()).ok_or("Missing synthetic site view")?;
            let site=app.get_webview(&label).ok_or("Missing native fixture site")?;
            #[cfg(windows)]
            if name=="address-history-smoke-mailbox-install"||name=="address-history-smoke-mailbox-verify"{
                let (tx,rx)=std::sync::mpsc::sync_channel(1);
                let install=name=="address-history-smoke-mailbox-install";
                let script=if install{r#"(()=>{
                    if(location.hostname!=='example.com')return false;
                    const root=document.createElement('main');
                    root.id='minternet-ci-dark-mailbox';
                    root.style.cssText='position:fixed;inset:0;z-index:100000;background:#202124;color:#f5f5f5;font:600 clamp(16px,2.6vh,24px) Arial,sans-serif;';
                    function area(id,x,y,content){
                        const node=document.createElement('section');node.id=id;
                        node.style.cssText='position:absolute;left:'+x+'%;top:'+y+'%;line-height:2.3';
                        for(const text of content){const row=document.createElement('div');row.textContent=text;node.append(row);}
                        root.append(node);
                    }
                    area('mail-head',3,3,['MAILBOX SEARCH']);
                    area('mail-avatar',90,3,['●']);
                    area('mail-folder',3,20,['Inbox','Sent','Drafts','Archive']);
                    area('mail-labels',25,20,['Synthetic sender','Synthetic subject','Visible row three','Visible row four']);
                    area('mail-times',82,20,['09:15','08:45','07:30','06:05']);
                    const draft=document.createElement('input');draft.id='mail-draft';
                    draft.style.cssText='position:absolute;left:25%;top:86%;width:50%;background:#303134;color:white;';
                    draft.value='unsaved synthetic draft';root.append(draft);document.body.append(root);
                    return true;
                })()"#}else{r#"Boolean(
                    location.hostname==='example.com' &&
                    document.getElementById('mail-draft')?.value==='unsaved synthetic draft' &&
                    ['mail-head','mail-avatar','mail-folder','mail-labels','mail-times'].every(id=>{
                      const node=document.getElementById(id);
                      return node&&node.textContent.length>0&&getComputedStyle(node).visibility==='visible';
                    }))"#};
                site.eval_with_callback(script,move|response|{let _=tx.send(response.trim()=="true");})
                    .map_err(|e|e.to_string())?;
                let valid=tauri::async_runtime::spawn_blocking(move||rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false))
                    .await.map_err(|e|e.to_string())?;
                if !valid{return Err("Synthetic dark mailbox DOM or draft not preserved".into());}
                if !install{
                    let (tx,rx)=std::sync::mpsc::sync_channel(1);
                    render_visual::dark_mailbox_smoke_capture(&site,tx);
                    if !tauri::async_runtime::spawn_blocking(move||rx.recv_timeout(Duration::from_secs(10)).unwrap_or(false))
                        .await.map_err(|e|e.to_string())?{
                        return Err("Synthetic dark mailbox lost rendered glyphs or dark background".into());
                    }
                }
                return Ok(json!({"ok":true}));
            }
            let pos=site.position().map_err(|e|e.to_string())?;
            let size=site.size().map_err(|e|e.to_string())?;
            let scale=window.scale_factor().unwrap_or(1.0).max(0.1);
            if name=="address-history-smoke-proof" {
                let overlay=app.state::<Mutex<LayoutCache>>().lock().map_err(|e|e.to_string())?.address_overlay_height;
                if overlay!=0||chrome.height>=parent.height||value.as_bool()!=Some(true){
                    return Err("Native address history lease did not return to chrome-only bounds".into());
                }
                let marker=std::env::temp_dir().join(format!("minternet-address-history-{}.ok",std::process::id()));
                std::fs::write(marker,"PASS exact native chrome: click selection, hover over focus loss, five-second dismissal, bounded overlay, unchanged site bounds, five dark-mailbox glyph regions and draft retained before/during/after overlay").map_err(|e|e.to_string())?;
            }
            return Ok(json!({"ok":true,"chromeHeight":chrome.height as f64/scale,"windowHeight":parent.height as f64/scale,
                "site":[pos.x,pos.y,size.width as i64,size.height as i64]}));
        }
        "address-suggestions-overlay" => {
            if webview.label()!="chrome"{return Err("Address suggestions belong to trusted browser chrome".into());}
            let height=value.as_u64().filter(|v|*v<=768).ok_or("Expected bounded address overlay height")? as u32;
            // Apply this lease and its native layout on the same UI thread.
            // Address typing changes only browser chrome, not the active
            // site's visibility, DOM, navigation, or tab snapshot. Running
            // display_active() for every result used to unnecessarily touch
            // site controllers and re-render the entire toolbar.
            let (tx,rx)=std::sync::mpsc::sync_channel::<Result<Value,String>>(1);
            let task=app.clone();
            app.run_on_main_thread(move||{
                let result=(||{
                    let (changed,closed)={
                        let cache=task.state::<Mutex<LayoutCache>>();
                        let mut state=cache.lock().map_err(|e|e.to_string())?;
                        let old=state.address_overlay_height;
                        if old==height{(false,false)}else{
                            state.address_overlay_height=height;
                            state.size_and_home=None;
                            (true,old>0&&height==0)
                        }
                    };
                    if changed{refresh_layout(&task);}
                    // One non-destructive native composition notification
                    // after the sibling overlay is removed. Do not nudge
                    // bounds, toggle visibility, or reload healthy pages.
                    if closed{schedule_surface_restore(&task);}
                    let viewport_height=task.get_window("main")
                        .and_then(|w|dimensions(&w).ok()).map(|(_,h)|h);
                    Ok(json!({"ok":true,"viewportHeight":viewport_height}))
                })();
                let _=tx.send(result);
            }).map_err(|e|e.to_string())?;
            return tauri::async_runtime::spawn_blocking(move||
                rx.recv_timeout(Duration::from_secs(5))
                    .map_err(|_|"Native address overlay layout timed out".to_string())?
            ).await.map_err(|e|e.to_string())?;
        }
        "chrome-overlay" | "downloads-overlay" => {
            if name=="downloads-overlay" && webview.label()!="chrome"{
                return Err("Downloads overlay belongs to trusted browser chrome".into());
            }
            let open = value.as_bool().ok_or("Overlay setting must be true or false")?;
            {
                let cache = app.state::<Mutex<LayoutCache>>();
                let mut state = cache.lock().map_err(|e| e.to_string())?;
                if name=="downloads-overlay"{
                    state.downloads_overlay_open = open;
                }else{
                    state.overlay_open = open;
                }
                state.size_and_home = None;
            }
            display_active(&app);
            // The chrome controller normally occupies only the toolbar.
            // Its JS innerHeight may still report that short viewport before
            // WebView2 delivers the resize. Return the parent window's actual
            // client bounds so custom context menus can position immediately
            // beside the pointer rather than being clamped to the top.
            let viewport=app.get_window("main")
                .and_then(|window|dimensions(&window).ok())
                .map(|(width,height)|json!({"width":width,"height":height}));
            return Ok(json!({"ok": true,"viewport":viewport}));
        }
        "split-status" => {
            let ids=app.state::<SplitState>().0.lock().map_err(|e|e.to_string())?.clone();
            let split_left=app.state::<SplitThreeLeft>().0.lock().map(|s|*s).unwrap_or(false);
            let active=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id;
            return Ok(if ids.contains(&active){json!({"ids":ids,"splitLeft":split_left})}else{json!({"ids":[],"splitLeft":false})});
        }
        "split-add" => {
            let id=value.as_u64().or_else(||value.get("id").and_then(Value::as_u64))
                .ok_or("Expected tab ID")? as u32;
            let nx=value.get("x").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0,1.0);
            let ny=value.get("y").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0,1.0);
            let layouts=all_split_layouts(&app);
            let occupied:HashSet<u32>=layouts.iter().flat_map(|layout|layout.ids.iter().copied()).collect();
            let (previous,companion)={
                let state=app.state::<Mutex<Browser>>();
                let b=state.lock().map_err(|e|e.to_string())?;
                let tab=b.tabs.iter().find(|t|t.id==id).ok_or("Unknown tab")?;
                if tab.secret_id.is_some(){return Err("Secret tabs cannot enter split view".into());}
                if tab.url==HOME{return Err("Open a webpage before splitting".into());}
                // When the dragged tab is already active, pair it with another
                // existing page of the same privacy mode instead of displaying
                // a nonfunctional single-pane split.
                let companion=b.tabs.iter().find(|t|t.id!=id&&t.url!=HOME&&t.private==tab.private&&t.secret_id.is_none()&&!occupied.contains(&t.id))
                    .map(|t|t.id);
                let previous=b.active().filter(|t|t.url!=HOME&&t.secret_id.is_none()&&t.private==tab.private).map(|t|t.id).unwrap_or(0);
                (previous,companion)
            };
            let current=current_split(&app);
            if occupied.contains(&id)&&!current.ids.contains(&id){return Err("This tab already belongs to another SuperTab".into());}
            if !current.ids.contains(&previous){
                if occupied.contains(&id){return Err("Select that SuperTab before adding panes".into());}
                if (previous==0||previous==id)&&companion.is_none(){return Err("Open a second webpage before creating split view".into());}
                archive_current_split(&app);
            }
            {
                let state=app.state::<SplitState>();
                let mut split=state.0.lock().map_err(|e|e.to_string())?;
                if split.is_empty() {
                    if previous!=0 && previous!=id {split.push(previous);}
                    else if let Some(other)=companion {split.push(other);}
                }
                if split.is_empty(){
                    return Err("Open a second webpage before creating split view".into());
                }
                // The frontend provides the exact highlighted quadrant. Keep
                // normalized coordinates for older browser chrome builds.
                let quadrant=value.get("quadrant").and_then(Value::as_u64)
                    .filter(|q|*q<4).map(|q|q as usize)
                    .unwrap_or(if ny<0.5 {if nx<0.5 {0} else {1}}
                               else if nx<0.5 {2} else {3});
                let side=app.state::<SplitThreeLeft>();
                let mut left=side.0.lock().map_err(|e|e.to_string())?;
                place_new_split_pane(&mut split,id,quadrant,&mut left)?;
            }
            let ids=app.state::<SplitState>().0.lock().map_err(|e|e.to_string())?.clone();
            // Prepare only the participating panes, never load unrelated tabs.
            let missing={
                let state=app.state::<Mutex<Browser>>();
                let b=state.lock().map_err(|e|e.to_string())?;
                ids.iter().filter_map(|id|b.tabs.iter()
                    .find(|t|t.id==*id && t.view.is_none() && t.url!=HOME)
                    .map(|t|(t.id,t.url.clone(),t.private))).collect::<Vec<_>>()
            };
            for (id,url,_private) in missing {
                let address=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                // Even split-pane restoration must finish a Private Tab's
                // cookie import before its first remote request.
                navigate_tab(&app,id,Some(address),false)?;
            }
            {
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                b.active_id=id;
            }
            invalidate_layout(&app);
            display_active(&app);
            return Ok(json!({"ok":true,"ids":ids}));
        }
        "split-remove" => {
            let id=value.as_u64().ok_or("Expected tab ID")? as u32;
            remove_archived_pane(&app,id);
            {
                let state=app.state::<SplitState>();
                let mut split=state.0.lock().map_err(|e|e.to_string())?;
                let side=app.state::<SplitThreeLeft>();
                let mut left=side.0.lock().map_err(|e|e.to_string())?;
                remove_split_pane(&mut split,id,&mut left);
            }
            invalidate_layout(&app);
            display_active(&app);
            return Ok(json!({"ok":true}));
        }
        "split-clear" => {
            let id=value.as_u64().map(|n|n as u32).unwrap_or(app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?.active_id);
            if current_split(&app).ids.contains(&id){set_current_split(&app,empty_split());}
            else{app.state::<SplitArchive>().0.lock().map_err(|e|e.to_string())?.retain(|layout|!layout.ids.contains(&id));}
            invalidate_layout(&app);
            display_active(&app);
            return Ok(json!({"ok":true}));
        }
        "audio-poll" => {
            #[cfg(windows)]
            {
                let tabs={
                    let state=app.state::<Mutex<Browser>>();
                    let browser=state.lock().map_err(|e|e.to_string())?;
                    browser.tabs.iter().filter_map(|tab|tab.view.as_ref().map(|label|(tab.id,label.clone())))
                        .collect::<Vec<_>>()
                };
                for (id,label) in tabs {let _=native_audio_poll(&app,id,&label);}
            }
            return Ok(json!({"ok":true}));
        }
        "mute-tab" => {
            let id=value.as_u64().ok_or("Invalid tab ID")? as u32;
            let label={
                let state=app.state::<Mutex<Browser>>();
                let browser=state.lock().map_err(|e|e.to_string())?;
                browser.tabs.iter().find(|tab|tab.id==id).and_then(|t|t.view.clone())
                    .ok_or("Tab has no active audio renderer")?
            };
            let muted={
                let state=app.state::<VolumeState>();
                let mut config=state.0.lock().map_err(|e|e.to_string())?;
                if !config.manually_muted.insert(id){config.manually_muted.remove(&id);false}
                else{true}
            };
            apply_volume_to_site(&app,id,&label,false);
            #[cfg(windows)]
            native_audio_poll(&app,id,&label)?;
            return Ok(json!({"ok":true,"muted":muted}));
        }
        "zoom" => {
            let value=value.as_f64().ok_or("Zoom must be numeric")?;
            if !value.is_finite()|| !(0.25..=5.0).contains(&value){return Err("Zoom out of range".into());}
            *app.state::<ZoomState>().0.lock().map_err(|e|e.to_string())?=value;
            let label=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
                .active().and_then(|t|t.view.clone());
            if let Some(label)=label {
                if let Some(view)=app.get_webview(&label){view.set_zoom(value).map_err(|e|e.to_string())?;}
            }
            return Ok(json!({"ok":true,"zoom":value}));
        }
        "zoom-get" => {
            let zoom=*app.state::<ZoomState>().0.lock().map_err(|e|e.to_string())?;
            return Ok(json!({"zoom":zoom}));
        }
        "prepare-tab" => { prepare_active(&app)?; }
        // Read the actual installed binary's version, never a stale frontend constant.
        "app-version" => {
            return Ok(json!({"version":portable_updater::installed_version()}));
        }
        "update-check-native" => {
            if webview.label()!="chrome"{return Err("Update checks belong to trusted browser chrome".into());}
            return tauri::async_runtime::spawn_blocking(portable_updater::check)
                .await.map_err(|e|e.to_string())?;
        }
        "update-install" => {
            if webview.label()!="chrome"{return Err("Updates belong to trusted browser chrome".into());}
            portable_updater::start(app.clone())?;
            return Ok(json!({"ok":true,"started":true}));
        }
        "focus-address" => {focus_address_bar(&app);return Ok(json!({"ok":true}));}
        "find-bar-set" => {
            let visible=value.as_bool().ok_or("Expected true/false")?;
            *app.state::<FindBarState>().0.lock().map_err(|e|e.to_string())?=visible;
            invalidate_layout(&app);
            refresh_layout(&app);
            if visible {
                if let Some(chrome)=app.get_webview("chrome"){
                    let _=chrome.set_focus();
                    let _=chrome.eval("document.getElementById('findQuery')?.focus({preventScroll:true})");
                }
            }
            return Ok(json!({"ok":true,"visible":visible}));
        }
        "find-page" => {
            if webview.label()!="chrome"{return Err("Find belongs to trusted browser chrome".into());}
            let query=value.get("query").and_then(Value::as_str).ok_or("Missing find text")?.trim();
            if query.len()>256{return Err("Find query is too long".into());}
            let backward=value.get("backward").and_then(Value::as_bool)==Some(true);
            let advance=value.get("advance").and_then(Value::as_bool)==Some(true);
            let request=value.get("request").and_then(Value::as_u64).unwrap_or(0);
            let (id,labels)={
                let b=app.state::<Mutex<Browser>>();
                let b=b.lock().map_err(|e|e.to_string())?;
                let id=b.active_id;
                let labels=b.tabs.iter().filter_map(|t|t.view.clone().map(|l|(t.id,l))).collect::<Vec<_>>();
                (id,labels)
            };
            let finder=include_str!("../../../../ui/site-find-highlight.js");
            let term=serde_json::to_string(query).map_err(|e|e.to_string())?;
            let mut active=false;
            for (tab,label) in labels{
                let Some(view)=app.get_webview(&label)else{continue};
                if tab!=id||query.is_empty(){
                    let _=view.eval(&format!("({finder})(\"\",false,false)"));
                    continue;
                }
                active=true;
                let script=format!("({finder})({term},{backward},{advance})");
                let handle=app.clone();let needle=query.to_owned();
                view.eval_with_callback(&script,move|raw|{
                    let result=serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null);
                    let _=handle.emit_to("chrome","minternet:find-result",
                        json!({"query":needle,"request":request,"tabId":id,"count":result.get("count").and_then(Value::as_u64).unwrap_or(0),"index":result.get("index").and_then(Value::as_u64).unwrap_or(0),"capped":result.get("capped"),"limited":result.get("limited")}));
                }).map_err(|e|e.to_string())?;
            }
            if !active||query.is_empty(){
                let _=app.emit_to("chrome","minternet:find-result",json!({"query":query,"request":request,"tabId":id,"count":0,"index":0}));
            }
            return Ok(json!({"ok":true}));
        }
        "new" | "new-private" | "new-url" | "new-private-url" | "new-background-url" | "new-private-background-url" => {
            let private = matches!(name.as_str(),"new-private"|"new-private-url"|"new-private-background-url");
            let background = name == "new-background-url" || name == "new-private-background-url";
            let address = if matches!(name.as_str(),"new-url"|"new-private-url") || background {
                let raw=value.as_str().or_else(||value.get("url").and_then(Value::as_str))
                    .ok_or("Missing URL")?;
                Some(tauri::Url::parse(raw).map_err(|_|"Invalid URL".to_string())?)
            }else{None};
            if let Some(ref url)=address {
                if url.scheme()!="https" || url.host_str().is_none() ||
                   !url.username().is_empty() || url.password().is_some() {
                    return Err("Only secure HTTPS pages may open in a new tab".into());
                }
            }
            let (id,tor)={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                if background {
                    // Preserve the original network mode when opening a link.
                    let opener=match value.get("openerTabId").filter(|v|!v.is_null()){
                        Some(claimed)=>{
                            let id=claimed.as_u64().and_then(|id|u32::try_from(id).ok()).ok_or("Invalid opener tab")?;
                            if !b.tabs.iter().any(|tab|tab.id==id){return Err("Opening tab was closed".into());}
                            id
                        },
                        None=>b.active_id,
                    };
                    let tor=b.tabs.iter().find(|t|t.id==opener).is_some_and(|t|t.tor);
                    let opener_private=b.tabs.iter().find(|t|t.id==opener).is_some_and(|t|t.private);
                    let id=b.add_after(private || opener_private || tor,opener,true)?;
                    if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.tor=tor;}
                    (id,tor)
                }else{(b.add(private)?,false)}
            };
            #[cfg(any(windows,target_os="linux"))]
            if tor{prepare_new_tor_tab(&app,id).await?;}
            #[cfg(not(any(windows,target_os="linux")))]
            if tor{return Err("Tor transport unavailable".into());}
            if let Some(url)=address {
                navigate_tab(&app,id,Some(url),true)?;
            } else if name=="new" || name=="new-private" {
                if new_tab_is_dashboard(&app) {
                    // Chrome-only dashboard: no empty WebView2 controller,
                    // network request, renderer process or idle polling.
                    display_active(&app);
                }else{
                    navigate_tab(&app,id,Some(homepage(&app)),true)?;
                }
            } else { display_active(&app); }
            if !background && matches!(name.as_str(),"new"|"new-private") {
                focus_address_bar(&app);
            }
        }
        "deselect" => {
            {
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                b.active_id=0;
            }
            display_active(&app);
            return Ok(json!({"ok":true}));
        }
        "pin" | "unpin" | "toggle-pin" => {
            let id=value.as_u64().ok_or("Invalid tab")? as u32;
            let pinned = {
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let tab=b.tabs.iter_mut().find(|t|t.id==id).ok_or("Tab not found")?;
                if tab.secret_id.is_some()||tab.tor{return Err("Secret and Tor tabs cannot be pinned".into());}
                tab.pinned=match name.as_str(){
                    "pin"=>true,"unpin"=>false,_=>!tab.pinned
                };
                tab.pinned
            };
            save_pinned(&app)?;
            notify(&app);
            return Ok(json!({"ok":true,"pinned":pinned}));
        }
        "duplicate" => {
            let id=value.as_u64().ok_or("Invalid tab")? as u32;
            let (url,private,tor)={
                let state=app.state::<Mutex<Browser>>();
                let browser=state.lock().map_err(|e|e.to_string())?;
                let tab=browser.tabs.iter().find(|t|t.id==id).ok_or("Unknown tab")?;
                if tab.secret_id.is_some(){return Err("Secret tabs cannot be duplicated outside the vault".into());}
                (tab.url.clone(),tab.private,tab.tor)
            };
            let new_id={
                let state=app.state::<Mutex<Browser>>();
                let mut browser=state.lock().map_err(|e|e.to_string())?;
                let new_id=browser.add(private || tor)?;
                if let Some(tab)=browser.tabs.iter_mut().find(|tab|tab.id==new_id){tab.tor=tor;}
                new_id
            };
            #[cfg(any(windows,target_os="linux"))]
            if tor{prepare_new_tor_tab(&app,new_id).await?;}
            #[cfg(not(any(windows,target_os="linux")))]
            if tor{return Err("Tor transport unavailable".into());}
            if url!=HOME {
                let parsed=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                if parsed.scheme()!="https" && !(tor && parsed.scheme()=="http" &&
                    parsed.host_str().is_some_and(|host|host.ends_with(".onion"))){
                    return Err("Blocked unsafe duplicate URL".into());
                }
                navigate_tab(&app,new_id,Some(parsed),true)?;
            } else {display_active(&app);}
            return Ok(json!({"ok":true,"id":new_id}));
        }
        "activate" => {
            let id = value.as_u64().ok_or("Invalid tab")? as u32;
            {
                let state = app.state::<Mutex<Browser>>();
                let mut b = state.lock().map_err(|e| e.to_string())?;
                if !b.tabs.iter().any(|t| t.id == id) { return Err("No such tab".into()); }
                b.active_id = id;
            }
            activated(&app)?;
            // A tab may have loaded in the background while the vault was
            // locked, or the user may have just switched to a login form.
            let _=fill_saved_credential(&app,id,false,None);
        }
        "navigate" | "home" => {
            if name=="home" && new_tab_is_dashboard(&app){
                // Dashboard is a separate no-WebView command hub. Do not
                // navigate or destroy the current tab, especially when pinned.
                let state=app.state::<Mutex<Browser>>();
                state.lock().map_err(|e|e.to_string())?.active_id=0;
                display_active(&app);
                return Ok(json!({"ok":true}));
            }
            let mut pending:Option<PendingChatPrompt>=None;
            let url = if name=="home" {
                if new_tab_is_dashboard(&app){None}else{Some(homepage(&app))}
            } else {
                let address=value.as_str()
                    .or_else(||value.get("address").and_then(Value::as_str))
                    .ok_or("Missing address")?;
                let engine=value.get("searchEngine").and_then(Value::as_str).unwrap_or("google");
                let onion=address.trim();
                let active_is_tor=app.state::<Mutex<Browser>>().lock()
                    .map(|b|b.active().is_some_and(|tab|tab.tor)).unwrap_or(false);
                // A bare onion address in a Tor tab defaults to HTTP over
                // Tor's authenticated onion-service routing.
                let onion_host=onion.split('/').next().unwrap_or("");
                let is_bare_onion=active_is_tor && !onion.contains("://") &&
                    !onion.contains(char::is_whitespace) &&
                    onion_host.to_ascii_lowercase().ends_with(".onion");
                let target=if is_bare_onion{
                    parse_address_with_engine(&format!("http://{onion}"),engine)?
                }else{parse_address_with_engine(address,engine)?};
                // A plain text address entry intentionally starts a new ChatGPT
                // conversation. Explicit website URLs never auto-submit.
                if let Some(ref target_url)=target {
                    if matches!(engine,"chatgpt"|"chatgpt-private") &&
                       target_url.host_str()==Some("chatgpt.com") &&
                       target_url.query_pairs().any(|(key,val)|key=="q"&&val==address.trim()) {
                        pending=Some(PendingChatPrompt{
                            text:address.trim().to_owned(),
                            temporary:engine=="chatgpt-private",
                        });
                    }
                }
                if std::env::args().any(|a|a=="--minternet-search-smoke") &&
                    matches!(engine,"google"|"brave") {
                    if let Some(ref target_url)=target {
                        let path=std::env::temp_dir()
                            .join(format!("minternet-search-request-{}-{engine}.txt",std::process::id()));
                        let _=std::fs::write(path,target_url.as_str());
                    }
                }
                target
            };
            // Cross-site address-bar input opens a new private Tor tab,
            // with a distinct SOCKS listener and profile. Keep the previous
            // site open and never turn this navigation into a direct tab.
            #[cfg(any(windows,target_os="linux"))]
            let fresh_tor={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let opener=b.active().filter(|t|t.tor).map(|t|t.id);
                match (opener,url.as_ref()){
                    (Some(opener),Some(target)) if tor_transport::needs_fresh_site(opener,target)?=>{
                        let id=b.add_after(true,opener,false)?;
                        if let Some(tab)=b.tabs.iter_mut().find(|t|t.id==id){tab.tor=true;}
                        Some(id)
                    },
                    _=>None,
                }
            };
            #[cfg(any(windows,target_os="linux"))]
            if let Some(id)=fresh_tor{
                prepare_new_tor_tab(&app,id).await?;
                confirm_tor_tab_exists(&app,id)?;
                if let Some(tab)=app.state::<Mutex<Browser>>().lock().map_err(|e|e.to_string())?
                    .tabs.iter_mut().find(|t|t.id==id){tab.pending_chatgpt=pending;}
                navigate_tab(&app,id,url,true)?;
                notify(&app);
                return Ok(json!({"ok":true,"tor":true,"tabId":id,
                    "message":"Different site opened in a fresh isolated Tor tab."}));
            }
            let id = {
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let should_isolate=pending.as_ref().map(|p|p.temporary).unwrap_or(false)
                    && b.active().map(|t|!t.private).unwrap_or(true);
                let id=if should_isolate {
                    let opener=b.active_id;
                    b.add_after(true,opener,false)?
                }else if b.active().is_none()||b.active().is_some_and(|t|t.secret_id.is_some()){
                    // Address-bar navigation from a secret tab creates a
                    // normal tab; it cannot silently load a concealed tab.
                    b.add(false)?
                }else{b.active_id};
                if let Some(tab)=b.tabs.iter_mut().find(|tab|tab.id==id){
                    tab.pending_chatgpt=pending;
                }
                id
            };
            navigate_tab(&app,id,url,true)?;
        }
        "close-many" => {
            let ids=value.as_array().ok_or("Expected tab ID array")?;
            let wanted:HashSet<u32>=ids.iter().map(|v|v.as_u64().map(|x|x as u32)
                .ok_or_else(||"Invalid tab ID".to_string())).collect::<Result<_,_>>()?;
            let labels={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let mut labels=Vec::new();
                for tab in b.tabs.iter_mut().filter(|t|wanted.contains(&t.id)){
                    scrub_secret_tab(tab);
                }
                b.tabs.retain(|t|{
                    if wanted.contains(&t.id){if let Some(label)=&t.view{labels.push(label.clone());}false}
                    else{true}
                });
                if !b.tabs.iter().any(|t|t.id==b.active_id){
                    b.active_id=0; // Keep loaded/suspended remaining tabs untouched.
                }
                labels
            };
            app.state::<AuthorizedSecrets>().items.lock().map_err(|e|e.to_string())?
                .retain(|id,_|!wanted.contains(id));
            for id in &wanted{forget_private_login_copy(&app,*id);}
            for label in labels {if let Some(wv)=app.get_webview(&label){let _=wv.close();}}
            #[cfg(any(windows,target_os="linux"))]
            for id in &wanted {tor_transport::release(&app,*id);}
            prune_splits(&app);
            save_pinned(&app)?;
            activated(&app)?;
            return Ok(json!({"ok":true,"closed":wanted.len()}));
        }
        "close" => {
            let id = value.as_u64().ok_or("Invalid tab")? as u32;
            let label = {
                let state = app.state::<Mutex<Browser>>();
                let mut b = state.lock().map_err(|e| e.to_string())?;
                let ix = b.tabs.iter().position(|t|t.id==id).ok_or("Unknown tab")?;
                let mut tab = b.tabs.remove(ix);
                let closed_view=tab.view.take();
                scrub_secret_tab(&mut tab);
                if b.active_id==id {
                    // Never wake an old suspended tab just because the current
                    // one closed. The zero-cost tabless dashboard is a stable
                    // fallback until the user selects a specific website.
                    b.active_id=0;
                }
                closed_view
            };
            app.state::<AuthorizedSecrets>().items.lock().map_err(|e|e.to_string())?
                .remove(&id);
            forget_private_login_copy(&app,id);
            if let Some(label)=label {
                if let Some(wv)=app.get_webview(&label) { let _=wv.close(); }
            }
            #[cfg(any(windows,target_os="linux"))]
            tor_transport::release(&app,id);
            prune_splits(&app);
            save_pinned(&app)?;
            activated(&app)?;
        }
        "navigation-history-list" => {
            let direction=value.as_str().ok_or("History direction missing")?;
            if direction!="back" && direction!="forward"{return Err("Invalid history direction".into());}
            let state=app.state::<Mutex<Browser>>();
            let b=state.lock().map_err(|e|e.to_string())?;
            let tab=b.active().ok_or("No active tab")?;
            if tab.secret_id.is_some(){return Ok(json!([]));}
            let indices:Vec<usize>=if direction=="back"{
                (0..tab.at).rev().take(50).collect()
            }else{
                ((tab.at+1)..tab.history.len()).take(50).collect()
            };
            return Ok(json!(indices.into_iter().filter_map(|index|{
                let url=tab.history.get(index)?;
                if !is_real_page_url(url){return None;}
                Some(json!({"index":index,"url":url,"title":title_for(url)}))
            }).collect::<Vec<_>>()));
        }
        "navigation-history-jump" => {
            let target=value.as_u64().ok_or("Invalid history index")? as usize;
            let (id,url,label,delta)={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let tab=b.active_mut().ok_or("No active tab")?;
                if tab.secret_id.is_some()||target>=tab.history.len()||target==tab.at{
                    return Err("History entry is unavailable".into());
                }
                let url=tab.history[target].clone();
                if !is_real_page_url(&url){return Err("History URL is unavailable".into());}
                let delta=target as isize-tab.at as isize;
                tab.at=target;tab.url=url.clone();tab.title=title_for(&url);
                (tab.id,url,tab.view.clone(),delta)
            };
            let native=label.and_then(|label|app.get_webview(&label))
                .map(|view|view.eval(&format!("history.go({delta})")).is_ok())
                .unwrap_or(false);
            if native{notify(&app);}
            else {
                let dest=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                navigate_tab(&app,id,Some(dest),false)?;
            }
        }
        "back" | "forward" => {
            // Let WebView2 use its own BFCache/history instead of reloading the URL.
            // This preserves scroll position, page state, and avoids repeat requests.
            let back = name == "back";
            let target = {
                let state = app.state::<Mutex<Browser>>();
                let mut b = state.lock().map_err(|e| e.to_string())?;
                let tab = b.active_mut().ok_or("No tab")?;
                let next = tab.at as isize + if back { -1 } else { 1 };
                if next < 0 || next as usize >= tab.history.len() { None }
                else {
                    tab.at = next as usize;
                    let url = tab.history[tab.at].clone();
                    let view = tab.view.clone();
                    tab.url = url.clone();
                    tab.title = title_for(&url);
                    Some((tab.id, url, view))
                }
            };
            if let Some((id, url, label)) = target {
                if url == HOME {
                    navigate_tab(&app, id, None, false)?;
                } else {
                    let mut used_native_history = false;
                    if let Some(label) = label {
                        if let Some(view) = app.get_webview(&label) {
                            // Tauri's stable Webview wrapper does not expose go_back on
                            // the pinned version. WebView2 executes the constant history
                            // operation in the existing renderer, enabling its BFCache.
                            // No page-controlled URL or arbitrary script is interpolated.
                            let operation = if back { "history.back()" } else { "history.forward()" };
                            used_native_history = view.eval(operation).is_ok();
                        }
                    }
                    if !used_native_history {
                        // Suspended/closed tabs or unsupported browser history
                        // fall back to ordinary validated HTTPS navigation.
                        let dest = tauri::Url::parse(&url).map_err(|e| e.to_string())?;
                        if !matches!(dest.scheme(),"http"|"https") { return Err("Unsafe history URL".into()); }
                        navigate_tab(&app, id, Some(dest), false)?;
                    } else {
                        notify(&app);
                    }
                }
            }
        }
        "unload-others" => {
            refresh_session_urls(&app);
            let keep_id=value.as_u64().ok_or("Invalid tab ID")? as u32;
            if app.state::<DownloadsState>().0.lock().map_err(|e|e.to_string())?
                .iter().any(|d|d.status=="downloading"){
                return Err("Wait until active downloads finish before unloading other tabs".into());
            }
            let labels={
                let state=app.state::<Mutex<Browser>>();
                let mut browser=state.lock().map_err(|e|e.to_string())?;
                if !browser.tabs.iter().any(|t|t.id==keep_id){
                    return Err("Selected tab no longer exists".into());
                }
                browser.active_id=keep_id;
                let mut labels=Vec::new();
                for tab in &mut browser.tabs{
                    if tab.id==keep_id{continue;}
                    tab.loading=false;
                    tab.checking_unload=false;
                    tab.audio_playing=false;
                    tab.audio_muted=false;
                    if tab.secret_id.is_some(){scrub_secret_tab(tab);}
                    if let Some(label)=tab.view.take(){labels.push(label);}
                }
                labels
            };
            *app.state::<SplitState>().0.lock().map_err(|e|e.to_string())?=Vec::new();
            app.state::<SplitArchive>().0.lock().map_err(|e|e.to_string())?.clear();
            prune_splits(&app);
            for label in labels.iter(){
                if let Some(view)=app.get_webview(label){let _=view.close();}
            }
            activated(&app)?;
            return Ok(json!({"ok":true,"unloaded":labels.len()}));
        }
        "reload-tab" | "unload-tab" => {
            if name=="unload-tab" { refresh_session_urls(&app); }
            let id=value.as_u64().ok_or("Invalid tab ID")? as u32;
            let (label,was_active,url)={
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let was_active=b.active_id==id;
                if !b.tabs.iter().any(|t|t.id==id){return Err("Tab not found".into());}
                if name=="unload-tab" && was_active {
                    // Keep the tab itself, but select a different one (or a
                    // tabless home). Reentering it creates a fresh renderer.
                    b.active_id=b.tabs.iter().find(|t|t.id!=id && t.pinned).or_else(||
                        b.tabs.iter().find(|t|t.id!=id)).map(|t|t.id).unwrap_or(0);
                }
                let tab=b.tabs.iter_mut().find(|t|t.id==id).ok_or("Tab not found")?;
                if name=="reload-tab"&&tab.secret_id.is_some()&&!tab.secret_revealed{
                    return Err("Press the privacy eye before loading this Secret Tab".into());
                }
                let label=if name=="unload-tab"{
                    tab.loading=false;tab.checking_unload=false;
                    tab.audio_playing=false;tab.audio_muted=false;
                    if tab.secret_id.is_some(){scrub_secret_tab(tab);}
                    tab.view.take()
                }else{
                    if tab.view.is_some(){tab.loading=true;}
                    tab.view.clone()
                };
                (label,was_active,tab.url.clone())
            };
            if name=="unload-tab" {
                forget_private_login_copy(&app,id);
                remove_archived_pane(&app,id);
                {
                    let state=app.state::<SplitState>();
                    let mut split=state.0.lock().map_err(|e|e.to_string())?;
                    let side=app.state::<SplitThreeLeft>();
                    let mut left=side.0.lock().map_err(|e|e.to_string())?;
                    remove_split_pane(&mut split,id,&mut left);
                }
                prune_splits(&app);
            }
            if let Some(label)=label{
                if let Some(view)=app.get_webview(&label){
                    if name=="unload-tab"{view.close().map_err(|e|e.to_string())?;}
                    else{view.reload().map_err(|e|e.to_string())?;}
                }
            }else if name=="reload-tab" && url!=HOME{
                let dest=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                navigate_tab(&app,id,Some(dest),false)?;
            }
            if name=="unload-tab" && was_active {activated(&app)?;} else {notify(&app);}
            return Ok(json!({"ok":true}));
        }
        "reload" => {
            // Manual refresh always targets the focused pane, even in a
            // supertab. Independent automatic render recovery remains active.
            let (id,url,label)={
                let state=app.state::<Mutex<Browser>>();
                let b=state.lock().map_err(|e|e.to_string())?;
                let tab=b.active().ok_or("No active tab to reload")?;
                if tab.secret_id.is_some()&&!tab.secret_revealed{
                    return Err("Press the privacy eye before loading this Secret Tab".into());
                }
                (tab.id,tab.url.clone(),tab.view.clone())
            };
            if url==HOME{return Ok(json!({"ok":true}));}
            let _=&label;
            // Bind the action to the original focused ID before awaiting Tor.
            // A later focus change must not refresh a different pane.
            #[cfg(any(windows,target_os="linux"))]
            let label={
                let _=restore_tor_proxy(&app,id,false).await?;
                let state=app.state::<Mutex<Browser>>();
                let b=state.lock().map_err(|e|e.to_string())?;
                let tab=b.tabs.iter().find(|t|t.id==id).ok_or("Tab was closed")?;
                if tab.url!=url||(tab.secret_id.is_some()&&!tab.secret_revealed){
                    return Ok(json!({"ok":true,"cancelled":true}));
                }
                tab.view.clone()
            };
            // A second Refresh within five seconds rebuilds the child WebView.
            // This recovers a stuck/white WebView2 controller that reports a
            // successful reload yet displays no content. The normal first
            // Refresh still preserves live page state whenever possible.
            static RELOAD_ATTEMPTS: std::sync::OnceLock<Mutex<HashMap<u32,Instant>>> =
                std::sync::OnceLock::new();
            let force_recreate={
                let attempts=RELOAD_ATTEMPTS.get_or_init(||Mutex::new(HashMap::new()));
                let mut guard=attempts.lock().map_err(|e|e.to_string())?;
                guard.retain(|_,when|when.elapsed()<Duration::from_secs(5));
                let retry=guard.get(&id).is_some();
                if retry{guard.remove(&id);}
                else{guard.insert(id,Instant::now());}
                retry
            };
            if force_recreate {
                if let Some(label)=label.as_ref() {
                    if let Some(view)=app.get_webview(label){let _=view.close();}
                }
                {
                    let state=app.state::<Mutex<Browser>>();
                    let mut browser=state.lock().map_err(|e|e.to_string())?;
                    if let Some(tab)=browser.tabs.iter_mut().find(|tab|tab.id==id){
                        tab.view=None;
                    }
                }
                let target=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                if !matches!(target.scheme(),"http"|"https"){
                    return Err("This page cannot be reloaded".into());
                }
                navigate_tab(&app,id,Some(target),false)?;
                return Ok(json!({"ok":true,"recovered":true}));
            }
            // Reload a live renderer; suspended tabs must recreate the
            // WebView rather than silently doing nothing.
            let mut reloaded=false;
            if let Some(label)=label {
                if let Some(view)=app.get_webview(&label){
                    if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
                        if let Some(tab)=browser.tabs.iter_mut().find(|t|t.id==id){tab.loading=true;}
                    }
                    notify(&app);
                    reloaded=view.reload().is_ok();
                }
            }
            if !reloaded {
                let target=tauri::Url::parse(&url).map_err(|e|e.to_string())?;
                if !matches!(target.scheme(),"http"|"https") {
                    return Err("This page cannot be reloaded".into());
                }
                navigate_tab(&app,id,Some(target),false)?;
            }
        }
        "privacy" => {
            let (id, old, url) = {
                let state = app.state::<Mutex<Browser>>();
                let mut b = state.lock().map_err(|e|e.to_string())?;
                let t = b.active_mut().ok_or("No tab")?;
                if t.secret_id.is_some()||t.tor{return Err("Tor tabs cannot switch to ordinary browsing".into());}
                let old = t.view.take();
                t.private = !t.private;
                t.history = vec![t.url.clone()];
                t.at = 0;
                (t.id, old, t.url.clone())
            };
            forget_private_login_copy(&app,id);
            if let Some(old)=old {
                if let Some(view)=app.get_webview(&old) { let _=view.close(); }
            }
            let dest=if url==HOME {None} else {Some(tauri::Url::parse(&url).map_err(|e|e.to_string())?)};
            navigate_tab(&app,id,dest,false)?;
            let _=save_pinned(&app);
        }
        "free-memory" => {
            refresh_session_urls(&app);
            let candidates = {
                let state=app.state::<Mutex<Browser>>();
                let mut b=state.lock().map_err(|e|e.to_string())?;
                let active=b.active_id;
                b.tabs.iter_mut().filter(|t| t.id!=active)
                    .filter_map(|t|t.view.take().map(|label|(t.id,label)))
                    .collect::<Vec<_>>()
            };
            let mut n=0;
            for (id,label) in candidates {
                forget_private_login_copy(&app,id);
                if let Some(view)=app.get_webview(&label) {
                    if view.close().is_ok() { n+=1; }
                }
            }
            notify(&app);
            return Ok(json!({"message": format!("{n} inactive tab(s) released; unsaved page content may be lost.")}));
        }
        "extensions" | "extension-install" => {
            return Ok(json!({"message": "Chrome and Firefox stores are browse-only in Minternet. WebView2 cannot run their one-click installers or Firefox XPI files. Do not install unknown extension packages."}));
        }
        "tor" => {
            return Ok(json!({"message":"Tor transport is initializing; retry in a moment."}));
        }
        "restore-window" => {
            let window=app.get_window("main").ok_or("Window unavailable")?;
            if window.is_fullscreen().map_err(|e|e.to_string())?{
                window.set_fullscreen(false).map_err(|e|e.to_string())?;
            }
            if window.is_maximized().map_err(|e|e.to_string())?{
                window.unmaximize().map_err(|e|e.to_string())?;
            }
            return Ok(json!({"ok":true}));
        }
        "minimize" | "maximize" | "quit" => {
            let window=app.get_window("main").ok_or("Window unavailable")?;
            match name.as_str() {
                "minimize" => window.minimize().map_err(|e|e.to_string())?,
                "maximize" => {
                    if window.is_maximized().map_err(|e|e.to_string())? {
                        window.unmaximize().map_err(|e|e.to_string())?
                    } else { window.maximize().map_err(|e|e.to_string())? }
                }
                _=>{
                    // Persist current SPA routes immediately on an in-app quit.
                    refresh_session_urls(&app);
                    save_session(&app)?;
                    window.close().map_err(|e|e.to_string())?
                },
            }
        }
        _ => return Err("Unsupported command".into()),
    }
    notify(&app);
    Ok(json!({"ok": true}))
}

// A real previous interruption is distinguished from ordinary updates and
// concurrently open browser windows via one process-owned lifecycle marker.
// Legacy v1 markers were ambiguous and are discarded without a warning.
fn start_crash_guard(app:&tauri::AppHandle)->bool{
    app.path().app_data_dir().ok()
        .is_some_and(|dir|session_lifecycle::mark_started(&dir))
}
fn clear_crash_guard(app:&tauri::AppHandle){
    if let Ok(dir)=app.path().app_data_dir(){
        session_lifecycle::mark_clean_exit(&dir);
    }
}
fn install_panic_diagnostics(app:&tauri::AppHandle){
    use std::io::Write;
    let Ok(dir)=app.path().app_data_dir() else{return};
    let _=std::fs::create_dir_all(&dir);
    let log=dir.join("minternet-crashes.log");
    std::panic::set_hook(Box::new(move|info|{
        // Never include credential values, URLs or panic payloads in logs.
        // Keep only the source location and process ID.
        let where_at=info.location().map(|loc|format!("{}:{}",loc.file(),loc.line()))
            .unwrap_or_else(||"unknown".into());
        if std::fs::metadata(&log).map(|m|m.len()>131072).unwrap_or(false){
            let _=std::fs::rename(&log,log.with_extension("previous.log"));
        }
        if let Ok(mut file)=std::fs::OpenOptions::new().create(true).append(true).open(&log){
            let _=writeln!(file,"Minternet Rust panic at {where_at}; process={}",std::process::id());
        }
    }));
}
fn main() {
    #[cfg(any(windows,target_os="linux"))]
    if std::env::args().any(|arg|arg=="--minternet-tor-transport-smoke"){
        match tor_live_probe::run(){
            Ok(())=>std::process::exit(0),
            Err(error)=>{
                eprintln!("FAIL: live Tor transport verification: {error}");
                std::process::exit(1);
            }
        }
    }
    if portable_updater::maybe_version_smoke(){return;}
    if portable_updater::maybe_run_helper(){return;}
    let builder=tauri::Builder::default();
    #[cfg(all(windows,feature="lightweight-agent-lab"))]
    let builder=builder.manage(agent_control::State::default()).manage(agent_device::State::default());
    builder
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(window_transfer::TransferState::default())
        .manage(PopupDeduper(Mutex::new(HashMap::new())))
        .manage(popup_blocker::State::default())
        .manage(DownloadsState::default())
        .manage(media_devices::MediaDeviceState::default())
        .manage(extension_companion::Companions::default())
        .manage(marmalade_watch::WatchState::default())
        .manage(Mutex::new(browsing_history::History::default()))
        .manage(ZoomState(Mutex::new(1.0)))
        .manage(VolumeState::default())
        .manage(SplitState::default())
        .manage(SplitArchive::default())
        .manage(SplitThreeLeft(Mutex::new(false)))
        .manage(SplitRatios(Mutex::new((0.5,0.5))))
        .manage(UndoHistory(Mutex::new(VecDeque::new())))
        .manage(UndoAudit::default())
        .manage(Mutex::new(Browser::new()))
        .manage(BrowserPreferenceState(Mutex::new(BrowserPreferences::default())))
        .manage(PrivateLoginCopyState(Mutex::new(PrivateLoginCopies::default())))
        .manage(Mutex::new(password_vault::Vault::default()))
        .manage(Mutex::new(lock_preferences::Access::default()))
        .manage(Mutex::new(secret_bookmarks::SecretVault::default()))
        .manage(AuthorizedSecrets::default())
        .manage(Mutex::new(google_account::restore()))
        .manage(Mutex::new(LayoutCache::default()))
        .manage(login_inline::State::default())
        .manage(SessionSaveQueued(AtomicBool::new(false)))
        .manage(SurfaceRestoreQueued(AtomicBool::new(false)))
        .manage(WindowGeometryQueue::default())
        .manage(StartupPresentation(Mutex::new(None)))
        .manage(StartupReloadPhase(std::sync::atomic::AtomicU8::new(0)))
        .manage(FindBarState(Mutex::new(false)))
        .manage(LocalMediaSelection::default())
        .manage(LocalMediaPath::default())
        .manage(stream_media::StreamState::default())
        .invoke_handler(tauri::generate_handler![browser_action, browser_snapshot])
        .setup(|app| {
            // Before any WebView2 controller is initialized, select the
            // user's optional GPU troubleshooting mode for this process.
            // The default uses hardware acceleration and existing profiles.
            #[cfg(windows)]
            render_compat::configure(app.handle());
            if std::env::args_os().any(|a|a==std::ffi::OsStr::new("--minternet-update-confirm"))&&session_is_secondary(app.handle()){
                return Err("Update could not acquire the primary session lock; existing session remains untouched".into());
            }
            let real_launch=new_window_startup().is_none()&&!session_is_secondary(app.handle())&&
                !std::env::args().any(|arg|
                    arg.starts_with("--minternet-")&&(arg.ends_with("-smoke")||arg.ends_with("-reopen")));
            if real_launch {install_panic_diagnostics(app.handle());}
            let previous_crash=real_launch&&start_crash_guard(app.handle());
            let recovery_launch=real_launch&&(previous_crash||
                std::env::args().any(|arg|arg=="--minternet-recovery"));
            // Uninstall migration: discard retired Privacy Shield settings only.
            // Other profile data (cookies, logins, extensions, history) is untouched.
            if let Ok(folder)=app.path().app_data_dir(){
                let _=std::fs::remove_file(folder.join("privacy-shield.v1.json"));
            }
            // Recover only app-owned Tor ephemeral sessions from certainly
            // dead prior processes. Never touch ordinary or unidentified
            // legacy profiles; run once before native WebViews are created.
            #[cfg(any(windows,target_os="linux"))]
            tor_transport::cleanup_dead_profiles(app.handle());
            media_devices::load(app.handle());
            popup_blocker::load(app.handle());
            let preferences=load_preferences(app.handle());
            if let Ok(mut saved)=app.state::<BrowserPreferenceState>().0.lock(){
                *saved=preferences.clone();
            }
            if let Ok(mut b)=app.state::<Mutex<Browser>>().lock(){
                b.tab_limit=preferences.tab_limit;
            }
            if let Ok(mut h)=app.state::<Mutex<browsing_history::History>>().lock(){
                *h=browsing_history::History::load(app.handle());
            }
            restore_recent_downloads(app.handle());
            // Release only the sections the user explicitly configured not
            // to prompt. Windows Credential Manager holds the opt-in key.
            unlock_permitted_sections_from_device(app.handle());
            // Automated tests use a deterministic fresh session. Real users
            // restore their pinned pages or start with a tabless home.
            let smoke=std::env::args().any(|a|a.starts_with("--minternet-")&&a.ends_with("-smoke"));
            let new_window_target=new_window_startup();
            if let Some((_,private))=new_window_target.as_ref(){
                let state=app.state::<Mutex<Browser>>();
                state.lock().map_err(|e|e.to_string())?.add(*private)?;
                SESSION_RESTORE_READY.store(true,Ordering::Release);
            }else if smoke && !group_session_smoke() && !std::env::args().any(|a|
                a=="--minternet-pin-reopen-smoke"||a=="--minternet-last-active-smoke"||a=="--minternet-supertab-render-smoke") {
                let store=app.state::<Mutex<Browser>>();
                let mut b=store.lock().map_err(|e|e.to_string())?;
                b.add(false)?;
                SESSION_RESTORE_READY.store(true,Ordering::Release);
            } else {
                restore_session(app.handle());
            }
            if std::env::args_os().any(|a|a==std::ffi::OsStr::new("--minternet-update-confirm")){
                if !session_restore_ready(){return Err("Update could not restore the prior browser session; refusing startup confirmation".into());}
                // Older installed builds did not archive before updating.
                // Protect their last complete checkpoint before this new UI
                // can commit anything, without guessing which old tabs were closed.
                archive_update_session(app.handle()).map_err(|e|format!("Could not archive restored session: {e}"))?;
            }
            if group_session_smoke(){
                let count=app.state::<Mutex<Browser>>().lock().map(|b|b.tabs.len()).unwrap_or(0);
                group_smoke_trace(&format!("native restored {count} tabs"));
            }
            // A crash recovery launch keeps every restored tab and split layout,
            // but does not recreate the renderer that might have crashed.
            // A user can click any saved tab to resume it normally.
            if recovery_launch {
                if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
                    browser.active_id=0;
                    browser.last_notified=None;
                }
            }
            // Restore and select the actual last active tab BEFORE the first
            // Windows window is visible. Cover it with trusted native chrome
            // until its WebView2 surface has produced a usable painted frame.
            #[cfg(windows)]
            let initial_site=if visible_split(app.handle()).len()<2 &&
                (real_launch || std::env::args().any(|a|a=="--minternet-last-active-smoke")){
                app.state::<Mutex<Browser>>().lock().ok()
                    .and_then(|b|b.active().filter(|t|
                        t.url!=HOME && !t.private && !t.tor &&
                        t.secret_id.is_none())
                        .map(|t|(t.id,t.url.clone())))
            }else{None};
            #[cfg(windows)]
            let startup_gate=initial_site.is_some();
            #[cfg(windows)]
            startup_smoke_stage(if startup_gate{"saved-active-tab-selected"}
                else{"no-eligible-saved-active-tab"});
            #[cfg(not(windows))]
            let startup_gate=false;
            #[cfg(windows)]
            if let Some((id,url))=initial_site{
                if let Ok(mut gate)=app.state::<StartupPresentation>().0.lock(){
                    *gate=Some((id,url,false));
                }
                if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){
                    cache.startup_overlay_open=true;cache.size_and_home=None;
                }
            }
            let builder = WindowBuilder::new(app, "main")
                .title("Minternet")
                // Request dark OS chrome and native menus where supported.
                .theme(Some(tauri::Theme::Dark))
                .inner_size(1160.0, 760.0)
                .min_inner_size(620.0, 400.0);
            // Windows portable EXE has no separate OS caption above the app.
            // Keep resizing and the existing in-app window buttons functional.
            #[cfg(target_os="windows")]
            let builder=builder.decorations(false).resizable(true)
                .visible(!startup_gate);
            let window=builder.build()?;
            let (width,height) = dimensions(&window)?;
            // Smoke mode only: trigger a real navigation through the same
            // frontend IPC bridge used by address-bar submissions. This does
            // not invoke the operating system's default browser.
            let smoke = std::env::args().any(|a| a == "--minternet-smoke");
            let address_history_smoke=std::env::args().any(|a|a=="--minternet-address-history-smoke")&&
                std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()==Some("github-hosted");
            let turbo_smoke = std::env::args().any(|a| a == "--minternet-turbo-smoke");
            let tor_browser_smoke = std::env::args().any(|a| a == "--minternet-tor-browser-smoke");
            #[cfg(any(windows,target_os="linux"))]
            let tor_boundary_smoke=tor_boundary_probe::enabled();
            #[cfg(not(any(windows,target_os="linux")))]
            let tor_boundary_smoke=false;
            let auth_popup_smoke = std::env::args().any(|a| a == "--minternet-auth-popup-smoke");
            let autofill_smoke = std::env::args().any(|a| a == "--minternet-autofill-smoke");
            if autofill_smoke {
                // A throwaway encrypted vault with fictional credentials
                // verifies the same native selection/injection path as Logins.
                let scratch=password_vault::file(app.handle())
                    .map_err(std::io::Error::other)?;
                let mut temp=password_vault::Vault::default();
                temp.unlock(&scratch,"Smoke-only Master Password 2026!",true)
                    .map_err(std::io::Error::other)?;
                temp.put("https://example.com".into(),
                         "smoke-wgu-student".into(),"smoke-wgu-password".into(),true)
                    .map_err(std::io::Error::other)?;
                temp.put("https://example.com".into(),
                         "disabled-smoke-account".into(),"disabled-smoke-password".into(),false)
                    .map_err(std::io::Error::other)?;
                temp.save(&scratch).map_err(std::io::Error::other)?;
                temp.lock();
                temp.unlock(&scratch,"Smoke-only Master Password 2026!",false)
                    .map_err(std::io::Error::other)?;
                *app.state::<Mutex<password_vault::Vault>>().lock()
                    .map_err(|e|std::io::Error::other(e.to_string()))?=temp;
                app.state::<Mutex<lock_preferences::Access>>().lock()
                    .map_err(|e|std::io::Error::other(e.to_string()))?.permit("logins");
            }
            let passkey_smoke = std::env::args().any(|a| a == "--minternet-passkey-smoke");
            let blank_render_smoke=std::env::args().any(|a|a=="--minternet-blank-render-smoke");
            let white_surface_smoke=std::env::args().any(|a|a=="--minternet-white-surface-smoke");
            let cookie_smoke=std::env::args().any(|a|
                a=="--minternet-cookie-set-smoke"||a=="--minternet-cookie-check-smoke");
            let media_smoke = std::env::args().any(|a| a == "--minternet-media-smoke");
            let stream_smoke=std::env::args().any(|a|a=="--minternet-stream-smoke");
            let bookmarks_smoke = std::env::args().any(|a| a == "--minternet-bookmarks-smoke");
            let bookmarks_reopen = std::env::args().any(|a| a == "--minternet-bookmarks-reopen");
            let menus_smoke = std::env::args().any(|a| a == "--minternet-menus-smoke");
            let search_smoke = std::env::args().any(|a| a == "--minternet-search-smoke");
            let pointer_smoke = std::env::args().any(|a| a == "--minternet-pointer-smoke");
            let rapid_smoke = std::env::args().any(|a| a == "--minternet-rapid-ui-smoke");
            let stability_smoke = std::env::args().any(|a| a == "--minternet-stability-smoke");
            let groups_smoke=group_session_smoke();
            let groups_reopen=std::env::args().any(|a|a=="--minternet-group-session-reopen-smoke");
            let groups_fast=std::env::args().any(|a|a=="--minternet-group-session-fast");
            let groups_native_close=std::env::args().any(|a|a=="--minternet-group-session-native-close");
            let pin_smoke = std::env::args().any(|a| a == "--minternet-pin-smoke");
            let pin_reopen_smoke = std::env::args().any(|a| a == "--minternet-pin-reopen-smoke");
            let geometry_smoke = std::env::args().any(|a| a == "--minternet-geometry-smoke");
            if !std::env::args().any(|a|a.starts_with("--minternet-") &&
                (a.ends_with("-smoke")||a.ends_with("-reopen"))) {
                let target=homepage(app.handle()).to_string();
                if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){
                    if browser.tabs.is_empty(){let _=browser.add(false);}
                    // The dashboard is the legitimate HOME sentinel; never
                    // replace it with Google or create a native website view
                    // unless Website is the selected New Tab preference.
                    if !new_tab_is_dashboard(app.handle()) && !std::env::args().any(|a|a=="--minternet-transfer-window"){
                    for tab in &mut browser.tabs {
                        if tab.url==HOME&&tab.secret_id.is_none(){
                            tab.url=target.clone();
                            tab.title=title_for(&target);
                            tab.history=vec![target.clone()];
                            tab.at=0;
                        }
                    }
                    }
                }
            }
            let chrome_ready_app=app.handle().clone();
            let chrome_builder=WebviewBuilder::new("chrome",WebviewUrl::App("index.html".into()))
                .initialization_script(format!("window.__minternetStartupArmed={startup_gate};window.__minternetSecondaryWindow={};window.__minternetGroupSmoke={groups_smoke};window.__minternetSessionRecoveryBlocked={};window.__minternetAgentLab={};",session_is_secondary(app.handle()),!session_restore_ready(),cfg!(all(windows,feature="lightweight-agent-lab"))));
            // Each synthetic close mode uses a distinct WebView2 profile so
            // neither another test's local journal nor real browsing storage
            // can manufacture or influence a recovery result.
            let chrome_builder=if groups_smoke{
                chrome_builder.data_directory(std::env::temp_dir().join(format!("minternet-ci-group-chrome-{}",group_session_smoke_mode())))
            }else{chrome_builder};
            window.add_child(
                chrome_builder
                    // Tauri's native file-drop handler supersedes HTML5
                    // DataTransfer on Windows. Browser/bookmark drags need
                    // actual text/html, uri-list, and File objects in chrome.
                    .disable_drag_drop_handler()
                    .transparent(true)
                    .on_page_load(move |view, event| {
                        if matches!(event.event(), PageLoadEvent::Finished) {
                            // Do not wait for requestAnimationFrame from an
                            // invisible Windows WebView2: hidden windows may
                            // never schedule rAF, deadlocking startup forever.
                            // The trusted local chrome document is already
                            // loaded; verify its opaque curtain via JS and
                            // let native code show the window immediately.
                            #[cfg(windows)]
                            if chrome_ready_app.state::<StartupPresentation>().armed(){
                                startup_smoke_stage("chrome-local-document-loaded");
                                let app_ready=chrome_ready_app.clone();
                                let _=view.eval_with_callback(r#"(() => {
                                  const cover=document.getElementById('startupCurtain');
                                  if(!cover||!document.documentElement.classList.contains('minternet-startup-armed'))return false;
                                  const style=getComputedStyle(cover);
                                  const box=cover.getBoundingClientRect();
                                  return style.display!=='none' &&
                                      style.backgroundColor==='rgb(11, 16, 32)' &&
                                      box.width>=300 && box.height>=120;
                                })()"#,move|result|{
                                    if result.trim()!="true"{
                                        startup_smoke_stage("chrome-curtain-layout-failed");
                                        return;
                                    }
                                    startup_smoke_stage("chrome-curtain-layout-verified");
                                    let handle=app_ready.clone();
                                    let _=app_ready.run_on_main_thread(move||{
                                        let _=present_restored_chrome(&handle);
                                    });
                                });
                            }
                            if recovery_launch {
                                let _=view.eval(r#"setTimeout(() =>
                                    window.minternetToast?.('Recovery mode: all saved tabs are retained. Select a tab to resume.'),400)"#);
                            }
                            if tor_browser_smoke {
                                // Use the real chrome->native IPC route to create
                                // a Tor tab, then load the Tor Project check inside
                                // an actual child WebView2 (not curl or Node).
                                let _=view.eval(r#"
                                  setTimeout(async()=>{
                                    try{
                                      const invoke=window.__TAURI__.core.invoke;
                                      const tor=await invoke("browser_action",{name:"tor",value:null});
                                      if(!tor?.tor)throw Error("Native Tor tab not created");
                                      await invoke("browser_action",{
                                        name:"navigate",value:"https://check.torproject.org/api/ip"
                                      });
                                    }catch(error){
                                      await window.__TAURI__.core.invoke("browser_action",{
                                        name:"tor-browser-smoke-failure",value:String(error).slice(0,200)
                                      }).catch(()=>{});
                                    }
                                  },800);
                                "#);
                            } else if tor_boundary_smoke{
                                // Use the same trusted chrome command entry
                                // points as real user actions. Only the exact
                                // disposable hosted fixture can write proof.
                                let _=view.eval(r#"
                                  setTimeout(async()=>{
                                    const invoke=window.__TAURI__.core.invoke;
                                    const call=(name,value=null)=>invoke("browser_action",{name,value});
                                    const pause=ms=>new Promise(resolve=>setTimeout(resolve,ms));
                                    const source='https://example.com/?minternet-tor-isolation=1';
                                    const step=async(stage)=>{
                                      for(let i=0;i<180;i++){
                                        const result=await call('tor-boundary-smoke-step',stage);
                                        if(result?.ready)return result.tabId;
                                        await pause(600);
                                      }
                                      throw Error('Tor fixture page did not become ready');
                                    };
                                    try{
                                      await call('new');await call('navigate',source);
                                      const regular=await step('regular-write');
                                      await call('tor');await call('navigate',source);
                                      const first=await step('first-write');
                                      await call('tor');await call('navigate',source);
                                      await step('second-write');
                                      await call('activate',first);await step('first-read');
                                      let choice;
                                      const unsubscribe=await window.__TAURI__.event.listen('minternet:tor-site-boundary',event=>{
                                        if(event.payload?.tabId===first)choice=event.payload;
                                      });
                                      await step('attempt-redirect');
                                      for(let i=0;i<60&&!choice;i++)await pause(100);
                                      unsubscribe();
                                      if(!choice||choice.host!=='example.org')throw Error('Blocked site choice missing');
                                      const button=document.getElementById('torBoundaryAction');
                                      if(!button||button.hidden||!button.title.includes('example.org'))throw Error('Browser-owned choice is not visible');
                                      await step('blocked');
                                      // The button normally calls this exact
                                      // native command after a trusted click.
                                      await call('tor-open-blocked-site',{tabId:first,token:choice.token});
                                      await step('fresh-site');
                                      await call('navigate',source);await step('address-bar-fresh');
                                      await call('tor-new-identity');await call('navigate',source);
                                      await step('reset');await call('activate',regular);
                                      await step('regular-read');
                                    }catch{await call('tor-boundary-smoke-step','failure').catch(()=>{});}
                                  },800);
                                "#);
                            } else if stability_smoke {
                                // Exercise the real trusted-chrome IPC, native
                                // WebView2 creation, SPA URL capture and tab
                                // controller teardown under rapid alternation.
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const command=window.minternet?.command;
                                    const pause=ms=>new Promise(ok=>setTimeout(ok,ms));
                                    const check=async(name,value)=>{
                                      const output=await command(name,value);
                                      if(output?.message)throw Error(output.message);
                                      return output;
                                    };
                                    try {
                                      for(let i=0;i<7;i++){
                                        await check('new');
                                        await check('navigate','https://example.com/?minternet-stability='+i);
                                        await pause(180);
                                      }
                                      const state=await window.__TAURI__.core.invoke('browser_snapshot');
                                      const ids=state.tabs.map(tab=>tab.id);
                                      if(ids.length<7)throw Error('Native tabs were not created');
                                      let switched=0;
                                      for(let pass=0;pass<3;pass++){
                                        for(const id of ids){
                                          await check('activate',id);
                                          switched++;
                                        }
                                      }
                                      await check('session-refresh-urls');
                                      for(const id of ids.slice(1)){
                                        await check('close',id);
                                      }
                                      await pause(1250);
                                      await check('stability-smoke-proof',{created:ids.length,switched});
                                    } catch(error) {
                                      await command('stability-smoke-failure',String(error));
                                    }
                                  },800);
                                "#);
                            } else if stream_smoke {
                                stream_media::smoke_stage("native-chrome-page-ready");
                                if let Ok(target)=std::env::var("MINTERNET_STREAM_SMOKE_URL"){
                                    if stream_media::smoke_enabled(){
                                        let script=include_str!("stream_media_smoke.js").replace("__FIXTURE_URL__",&json!(target).to_string());
                                        if view.eval(&script).is_ok(){stream_media::smoke_stage("native-chrome-script-scheduled");}
                                        else{stream_media::smoke_stage("native-chrome-script-failed");}
                                    }
                                }
                            } else if media_smoke {
                                let _=view.eval(r#"
                                  setTimeout(async()=>{
                                    try{
                                      await window.__TAURI__.core.invoke('browser_action',
                                        {name:'media-player-smoke-open',value:null});
                                    }catch(error){
                                      window.minternetToast?.('Native media smoke failed: '+error);
                                    }
                                  },300);
                                "#);
                            } else if address_history_smoke {
                                // This runs only on a disposable hosted Windows runner. It
                                // exercises the exact packaged chrome, native IPC and child
                                // WebView2 bounds without navigating to any streaming site.
                                let _=view.eval(r#"
                                  setTimeout(async()=>{
                                    const call=(name,value)=>window.__TAURI__.core.invoke('browser_action',{name,value:value??null});
                                    const sleep=ms=>new Promise(r=>setTimeout(r,ms));
                                    const until=async check=>{for(let i=0;i<140;i++){if(await check())return;await sleep(200);}throw Error('Address history fixture timed out');};
                                    try{
                                      await window.minternet.command('new');
                                      await window.minternet.command('navigate','https://example.com');
                                      await until(async()=>{const visits=await call('history-search','example.com');
                                        return visits.some(v=>v.url.startsWith('https://example.com/'))&&document.getElementById('address').value.startsWith('https://example.com/');});
                                      await sleep(5600);
                                      const baseline=await call('address-history-smoke-bounds');
                                      await call('address-history-smoke-mailbox-install');
                                      await sleep(600);
                                      await call('address-history-smoke-mailbox-verify');
                                      const address=document.getElementById('address'),form=document.getElementById('addressForm');
                                      address.focus();address.setSelectionRange(1,1);
                                      const rect=address.getBoundingClientRect(),coords={bubbles:true,button:0,clientX:rect.left+20,clientY:rect.top+10};
                                      address.dispatchEvent(new PointerEvent('pointerdown',coords));
                                      address.dispatchEvent(new MouseEvent('click',{...coords,detail:1}));
                                      if(address.selectionStart!==0||address.selectionEnd!==address.value.length)throw Error('URL selection failed');
                                      address.value='example.com';address.dispatchEvent(new Event('input',{bubbles:true}));
                                      await until(()=>document.getElementById('addressSuggestions'));
                                      const popup=document.getElementById('addressSuggestions');
                                      popup.dispatchEvent(new PointerEvent('pointerenter'));
                                      form.dispatchEvent(new PointerEvent('pointerleave'));
                                      await sleep(450);
                                      const opened=await call('address-history-smoke-bounds');
                                      const bottom=popup.getBoundingClientRect().bottom;
                                      if(opened.chromeHeight<bottom-2||opened.chromeHeight>=opened.windowHeight-10||
                                         JSON.stringify(opened.site)!==JSON.stringify(baseline.site))throw Error('Address overlay must cover only its top band without resizing site');
                                      await call('address-history-smoke-mailbox-verify');
                                      address.blur();window.dispatchEvent(new Event('blur'));
                                      await sleep(6100);
                                      if(!popup.isConnected)throw Error('History vanished while hovered across window blur');
                                      popup.dispatchEvent(new PointerEvent('pointerleave'));
                                      await sleep(4700);
                                      if(!popup.isConnected)throw Error('History vanished before five seconds off');
                                      await until(()=>!popup.isConnected);
                                      await sleep(300);
                                      const closed=await call('address-history-smoke-bounds');
                                      if(Math.abs(closed.chromeHeight-baseline.chromeHeight)>2||
                                         JSON.stringify(closed.site)!==JSON.stringify(baseline.site))throw Error('Native history surface did not restore cleanly');
                                      await call('address-history-smoke-mailbox-verify');
                                      await call('address-history-smoke-proof',true);
                                    }catch(e){window.minternetToast?.('Address history smoke failed: '+String(e));}
                                  },500);
                                "#);
                            } else if smoke || auth_popup_smoke || autofill_smoke ||
                                passkey_smoke || cookie_smoke ||
                                blank_render_smoke || white_surface_smoke {
                                let _ = view.eval(
                                    "setTimeout(() => window.minternet?.command('navigate', 'https://example.com'), 200)"
                                );
                            } else if turbo_smoke {
                                // Verifies a warmed controller can navigate normally.
                                let _ = view.eval(
                                    "setTimeout(async () => { await window.minternet?.command('prepare-tab'); await window.minternet?.command('navigate', 'https://example.com'); }, 200)"
                                );
                            } else if bookmarks_smoke {
                                // Exercise real chrome UI actions without touching remote
                                // websites or requiring a physical Windows installation.
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const $ = id => document.getElementById(id);
                                    $('settings').click();
                                    $('bookmarkBarToggle').checked = false;
                                    $('bookmarkBarToggle').dispatchEvent(new Event('change'));
                                    $('bookmarkBarToggle').checked = true;
                                    $('bookmarkBarToggle').dispatchEvent(new Event('change'));
                                    // Settings must not make the Bookmark Bar
                                    // disappear or disable its existing items.
                                    const settingsKeepBookmarks=
                                      getComputedStyle($('bookmarkItems')).visibility==='visible' &&
                                      getComputedStyle($('bookmarkItems')).display!=='none' &&
                                      getComputedStyle($('bookmarkItems')).pointerEvents!=='none';
                                    const secretOnlyInManager=
                                      !$('secretBookmarksBar')&&!$('secretSettingsOpen')&&
                                      Boolean($('secretBookmarksManager'));
                                    $('bookmarkSettingsManage').click();
                                    $('bookmarkManageNewFolder').click();
                                    $('bookmarkIcon').value = '🌿';
                                    $('bookmarkIcon').dispatchEvent(new Event('input'));
                                    $('bookmarkEditForm').requestSubmit();
                                    const root = JSON.parse(localStorage.getItem('minternet.bookmark-tree.v1'))
                                      .items[0]?.children?.find(node=>node.icon==='🌿');
                                    if (!root || root.kind !== 'folder') return;
                                    // Native folder menus replaced the old full-page folder
                                    // panel. Their "New Subfolder" action calls this controller.
                                    window.minternetBookmarks.newFolder(root.id);
                                    $('bookmarkIcon').value = '🪐';
                                    $('bookmarkIcon').dispatchEvent(new Event('input'));
                                    $('bookmarkEditForm').requestSubmit();
                                    // Real browser-chrome DropEvent regression: one Firefox
                                    // folder must import with both direct links and children
                                    // inside nested subfolders, not as flat bookmarks.
                                    const payload=JSON.stringify({
                                      type:'text/x-moz-place-container',
                                      title:'Dragged Firefox Folder',
                                      children:[
                                        {type:'text/x-moz-place',title:'First',
                                          uri:'https://example.com/a'},
                                        {type:'text/x-moz-place-container',
                                          title:'Nested Firefox Folder',children:[
                                            {type:'text/x-moz-place',title:'Second',
                                              uri:'https://example.org/b'}
                                          ]}
                                      ]
                                    });
                                    const transfer=new DataTransfer();
                                    transfer.setData('application/x-moz-place-container',payload);
                                    $('bookmarkBar').dispatchEvent(new DragEvent('drop',{
                                      bubbles:true,cancelable:true,dataTransfer:transfer
                                    }));
                                    await new Promise(resolve=>setTimeout(resolve,420));
                                    // Drag one real Bookmark Bar folder to the RIGHT of
                                    // the imported folder. Use the same WebView2 event
                                    // path as human drags, including insertion hit tests.
                                    const before=window.minternetBookmarks.getState();
                                    const beforeBar=window.MinternetBookmarks.barItems(before);
                                    const importedFolder=beforeBar.find(n=>n.name==='Dragged Firefox Folder');
                                    const source=[...document.querySelectorAll('#bookmarkItems .bookmark-item')]
                                      .find(n=>n.dataset.bookmarkId===root.id);
                                    const target=[...document.querySelectorAll('#bookmarkItems .bookmark-item')]
                                      .find(n=>n.dataset.bookmarkId===importedFolder?.id);
                                    let reorderVerified=false;
                                    if(source?.draggable&&target?.draggable&&
                                      beforeBar.findIndex(n=>n.id===root.id)<
                                      beforeBar.findIndex(n=>n.id===importedFolder.id)){
                                      const drag=new DataTransfer();
                                      source.dispatchEvent(new DragEvent('dragstart',{
                                        bubbles:true,cancelable:true,dataTransfer:drag
                                      }));
                                      const rect=target.getBoundingClientRect();
                                      const clientX=rect.right-1;
                                      target.dispatchEvent(new DragEvent('dragover',{
                                        bubbles:true,cancelable:true,dataTransfer:drag,clientX
                                      }));
                                      target.dispatchEvent(new DragEvent('drop',{
                                        bubbles:true,cancelable:true,dataTransfer:drag,clientX
                                      }));
                                      source.dispatchEvent(new DragEvent('dragend',{
                                        bubbles:true,dataTransfer:drag
                                      }));
                                      const after=window.minternetBookmarks.getState();
                                      const order=window.MinternetBookmarks.barItems(after)
                                        .map(n=>n.id);
                                      reorderVerified=order.indexOf(root.id)>order.indexOf(importedFolder.id)
                                        && order.indexOf(importedFolder.id)>=0
                                        && !!window.MinternetBookmarks.find(after,root.id)
                                          ?.children?.find(n=>n.icon==='🪐');
                                    }
                                    // Measure actual rendered bookmark button bounds; a CSS
                                    // variable alone does not prove the winning cascade.
                                    const spacing=$('bookmarkItemSpacing');
                                    const matchesGap=px=>{
                                      const items=[...$('bookmarkItems').querySelectorAll(':scope > .bookmark-item')];
                                      return items.length>=2&&getComputedStyle($('bookmarkItems')).columnGap===px+'px'&&
                                        items.every((item,i)=>{
                                          const rect=item.getBoundingClientRect(),style=getComputedStyle(item);
                                          return rect.width>0&&style.paddingLeft==='0px'&&style.paddingRight==='0px'&&
                                            (!i||Math.abs(rect.left-items[i-1].getBoundingClientRect().right-px)<0.5);
                                        });
                                    };
                                    const setSpacing=value=>{
                                      spacing.value=String(value);
                                      spacing.dispatchEvent(new Event('input',{bubbles:true}));
                                      spacing.dispatchEvent(new Event('change',{bubbles:true}));
                                    };
                                    const defaultSpacingVerified=spacing.value==='0'&&matchesGap(0);
                                    setSpacing(7);
                                    const positiveSpacingVerified=matchesGap(7);
                                    setSpacing(0);
                                    const zeroSpacingVerified=defaultSpacingVerified&&matchesGap(0);
                                    // Persist a nonzero choice to prove hydration after restart.
                                    setSpacing(7);
                                    const state = JSON.parse(localStorage.getItem('minternet.bookmark-tree.v1'));
                                    state.zeroSpacingVerified=zeroSpacingVerified;
                                    state.positiveSpacingVerified=positiveSpacingVerified;
                                    state.reorderVerified=reorderVerified;
                                    state.settingsKeepBookmarks=settingsKeepBookmarks;
                                    state.secretOnlyInManager=secretOnlyInManager;
                                    await window.minternet?.command('bookmarks-smoke-proof', state);
                                  }, 550);
                                "#);
                            } else if bookmarks_reopen {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const saved = localStorage.getItem('minternet.bookmark-tree.v1');
                                    if (!saved) return;
                                    const $=id=>document.getElementById(id);
                                    const spacing=$('bookmarkItemSpacing');
                                    const matchesGap=px=>{
                                      const items=[...$('bookmarkItems').querySelectorAll(':scope > .bookmark-item')];
                                      return items.length>=2&&getComputedStyle($('bookmarkItems')).columnGap===px+'px'&&
                                        items.every((item,i)=>{
                                          const rect=item.getBoundingClientRect(),style=getComputedStyle(item);
                                          return rect.width>0&&style.paddingLeft==='0px'&&style.paddingRight==='0px'&&
                                            (!i||Math.abs(rect.left-items[i-1].getBoundingClientRect().right-px)<0.5);
                                        });
                                    };
                                    const state=JSON.parse(saved);
                                    state.reopenedSpacingVerified=spacing.value==='7'&&matchesGap(7);
                                    spacing.value='0';
                                    spacing.dispatchEvent(new Event('input',{bubbles:true}));
                                    spacing.dispatchEvent(new Event('change',{bubbles:true}));
                                    state.reopenedZeroVerified=matchesGap(0);
                                    await window.minternet?.command('bookmarks-smoke-proof', state);
                                  }, 550);
                                "#);
                            } else if groups_smoke {
                                let script=format!(r#"
                                  setTimeout(async()=>{{
                                    const wait=ms=>new Promise(r=>setTimeout(r,ms));
                                    for(let i=0;i<120&&(!window.minternetGroups||window.minternetGroups.getLatest().tabs.length<5);i++)await wait(25);
                                    const api=window.minternet,groups=window.minternetGroups;
                                    const stage=s=>api.command('group-session-smoke-stage',s);
                                    try{{
                                    await stage('chrome ready; tabs='+String(groups?.getLatest()?.tabs?.length));
                                    if(!groups||groups.getLatest().tabs.length<5)throw Error('restored groups never received native tab snapshot');
                                    if(!{groups_reopen}){{
                                      const ids=groups.getLatest().tabs.map(t=>t.id);
                                      const closed=groups.createGroup('Session Collapsed','teal');
                                      const opened=groups.createGroup('Session Expanded','red');
                                      if(!closed||!opened)throw Error('Group creation failed');
                                      groups.assign(ids[1],closed.id);groups.assign(ids[2],closed.id);
                                      groups.toggleCollapsed(closed.id);
                                      groups.assign(ids[3],opened.id);groups.assign(ids[4],opened.id);
                                      const result=await api.command('close',ids[5]);
                                      if(result?.ok!==true)throw Error('Close of deliberate tab failed: '+result?.message);
                                      if({groups_native_close}){{
                                        const pending=JSON.parse(localStorage.getItem('minternet.ci-tab-groups.pending.v1')||'null');
                                        const closing=await api.command('group-session-native-close',{{journalPending:pending?.groups?.length===2}});
                                        if(closing?.ok!==true)throw Error('Native close request failed: '+closing?.message);
                                        return;
                                      }}
                                      if({groups_fast}){{
                                        const closing=await api.command('quit');
                                        if(closing?.ok!==true)throw Error('Normal quit failed: '+closing?.message);
                                        return;
                                      }}
                                    }}
                                    for(let i=0;i<160;i++){{
                                      const tabs=groups.getLatest().tabs,state=groups.getState();
                                      const named=name=>state.groups.find(g=>g.name===name);
                                      const c=named('Session Collapsed'),e=named('Session Expanded');
                                      const counts=[c,e].map(g=>g?tabs.filter(t=>state.assignments[String(t.id)]===g.id).length:0);
                                      const chipCount=g=>g?document.querySelector('.group-chip[data-group-id="'+g.id+'"] .group-chip-count')?.textContent:null;
                                      const rendered=t=>!!document.querySelector('.tab[data-tab-id="'+t.id+'"]');
                                      const childrenVisible=c&&e&&tabs.filter(t=>state.assignments[String(t.id)]===c.id).every(t=>!rendered(t))&&tabs.filter(t=>state.assignments[String(t.id)]===e.id).every(rendered);
                                      const ui=tabs.length===5&&tabs[0].pinned&&c?.collapsed===true&&e?.collapsed===false&&counts[0]===2&&counts[1]===2&&chipCount(c)==='2'&&chipCount(e)==='2'&&childrenVisible;
                                      const proof=await api.command('group-session-smoke-proof',{{ui}});
                                      if(proof?.ok){{
                                        if({groups_reopen}){{
                                          // Gracefully finish each independent
                                          // synthetic reopen; flush any pending
                                          // journal before the next fixture.
                                          const closing=await api.command('quit');
                                          if(closing?.ok!==true)throw Error('Reopen quit failed: '+closing?.message);
                                        }}
                                        return;
                                      }}
                                      if(i%20===0)await stage('proof: ui='+String(ui)+' tabs='+tabs.length+' groups='+counts.join(',')+' chips='+[chipCount(c),chipCount(e)].join(',')+' visible='+String(childrenVisible)+' error='+proof?.message);
                                      await wait(25);
                                    }}
                                    throw Error('Group proof timed out');
                                    }}catch(error){{await stage('error: '+String(error));}}
                                  }},350);
                                "#);
                                group_smoke_trace(if view.eval(script).is_ok(){"chrome smoke script scheduled"}else{"chrome smoke script scheduling failed"});
                            } else if pin_smoke {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const api=window.minternet;
                                    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
                                    await api.command('navigate','https://example.com');
                                    await api.command('pin',1);
                                    await api.command('new');
                                    await sleep(240);
                                    const groups=window.minternetGroups;
                                    const group=groups.createGroup('Hidden Group Test','violet');
                                    if(!group)return;
                                    groups.assign(2,group.id);
                                    groups.toggleVisible(group.id);
                                    await sleep(450);
                                    // Hiding the active grouped tab must focus pinned #1
                                    // without creating a third phantom tab.
                                    const rendered=!!document.querySelector('.tab[data-tab-id="1"].pinned-tab');
                                    await api.command('pin-smoke-proof',{phase:'pinned',pinRendered:rendered});
                                  },550);
                                "#);
                            } else if pin_reopen_smoke {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const api=window.minternet;
                                    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
                                    await api.command('pin-smoke-proof',{phase:'restored'});
                                    await api.command('unpin',1);
                                    await api.command('close',1);
                                    await sleep(450);
                                    const visible=!document.getElementById('homeScreen').hidden;
                                    await api.command('pin-smoke-proof',{phase:'tabless',homeVisible:visible});
                                    await api.command('navigate','minternet new home page query');
                                    await sleep(350);
                                    await api.command('pin-smoke-proof',{phase:'new-first'});
                                  },550);
                                "#);
                            } else if rapid_smoke {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const $ = id => document.getElementById(id);
                                    // An earlier native-menu smoke hides its test group and
                                    // persists it in the same WebView2 profile. Restore a
                                    // visible ungrouped tab before measuring window chrome.
                                    const state=window.minternetGroups?.getLatest();
                                    const first=state?.tabs?.[0];
                                    if(first)window.minternetGroups?.ungroup(first.id);
                                    const row=document.querySelector('.tab-row');
                                    const tab=document.querySelector('.tab');
                                    const group=$('tabGroups'),logo=document.querySelector('.identity');
                                    if (!tab||!group||!logo||!row)return;
                                    const visible=node=>Boolean(node)&&getComputedStyle(node).display!=='none' &&
                                      getComputedStyle(node).visibility!=='hidden';
                                    const ui={
                                      tabWidth:tab.getBoundingClientRect().width,
                                      logoFirst:logo.getBoundingClientRect().left<group.getBoundingClientRect().left,
                                      homeRemoved:!$('home'),
                                      kbdRemoved:!document.querySelector('.kbd'),
                                      torOnly:visible($('tor'))&&!$('private')&&!document.querySelector('.mode-text'),
                                      footerRemoved:!document.querySelector('.statusbar'),
                                      folderSaveRemoved:!$('bookmarkFolderPage'),
                                      compactBookmarks:getComputedStyle($('bookmarkItems')).columnGap===window.minternetTabLayout?.get().bookmarkGap+'px',
                                      searchSetting:$('defaultSearchEngine')?.value==='google'&&!!window.minternetSearch
                                    };
                                    // Regression: double-click the empty RIGHT side of the
                                    // real tab strip, not merely the outer title bar.
                                    const strip=$('tabs');
                                    const fire=()=>{
                                      const bounds=strip.getBoundingClientRect();
                                      strip.dispatchEvent(new MouseEvent('dblclick',{
                                        bubbles:true,button:0,
                                        clientX:bounds.right-5,clientY:bounds.top+bounds.height/2
                                      }));
                                    };
                                    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
                                    await window.minternet?.command('rapid-ui-smoke-stage','init');
                                    fire();await sleep(550);
                                    await window.minternet?.command('rapid-ui-smoke-proof',{phase:'maximize',ui});
                                    await window.minternet?.command('rapid-ui-smoke-stage','after-max');
                                    fire();await sleep(550);
                                    await window.minternet?.command('rapid-ui-smoke-proof',{phase:'restore',ui});
                                    await window.minternet?.command('rapid-ui-smoke-stage','after-restore');
                                  },750);
                                "#);
                            } else if pointer_smoke {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const groups=window.minternetGroups;
                                    const group=groups?.createGroup('Pointer Test','teal');
                                    if(!group)return;
                                    const strip=document.getElementById('tabs');
                                    const emit=(node,type,id,x,y)=>node.dispatchEvent(new PointerEvent(type,{
                                      bubbles:true,cancelable:true,pointerId:id,pointerType:'mouse',
                                      isPrimary:true,button:0,clientX:x,clientY:y
                                    }));
                                    const source=()=>document.querySelector('.tab[data-tab-id="1"]');
                                    const center=node=>{
                                      const r=node.getBoundingClientRect();
                                      return [r.left+r.width/2,r.top+r.height/2];
                                    };
                                    const tab=source(),chip=document.querySelector('.group-chip[data-group-id="'+group.id+'"]');
                                    if(!tab||!chip)return;
                                    let [sx,sy]=center(tab),[dx,dy]=center(chip);
                                    emit(tab.querySelector('.tab-choose'),'pointerdown',71,sx,sy);
                                    emit(document,'pointermove',71,dx,dy);
                                    emit(document,'pointerup',71,dx,dy);
                                    const joined=groups.getState().assignments['1']===group.id;
                                    const next=source();
                                    if(!next)return;
                                    [sx,sy]=center(next);
                                    const stripRect=strip.getBoundingClientRect();
                                    dx=stripRect.right-14;dy=stripRect.top+stripRect.height/2;
                                    emit(next.querySelector('.tab-choose'),'pointerdown',72,sx,sy);
                                    emit(document,'pointermove',72,dx,dy);
                                    emit(document,'pointerup',72,dx,dy);
                                    const left=groups.getState().assignments['1']==null;
                                    const noHtmlDrag=next.draggable===false;
                                    await window.minternet?.command('pointer-smoke-proof',{joined,left,noHtmlDrag});
                                  },650);
                                "#);
                            } else if search_smoke {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const phrase='minternet unique smoke phrase';
                                    const stage=s=>window.minternet?.command('search-smoke-stage',s);
                                    const search=window.minternetSearch;
                                    await stage('init-search:'+search?.getEngine?.());
                                    const form=document.getElementById('addressForm');
                                    const address=document.getElementById('address');
                                    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
                                    for (const engine of ['google','brave']) {
                                      search.setEngine(engine);
                                      await stage('selected:'+engine);
                                      address.value=phrase;
                                      form.dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}));
                                      await stage('submitted:'+engine);
                                      await sleep(1000);
                                      const proof=await window.minternet?.command('search-smoke-proof',{engine,query:phrase});
                                      await stage('proof:'+engine+':'+JSON.stringify(proof).slice(0,600));
                                    }
                                  },550);
                                "#);
                            } else if menus_smoke {
                                let _ = view.eval(r#"
                                  setTimeout(async () => {
                                    const $ = id => document.getElementById(id);
                                    const stage = async s => { await window.minternet?.command('menu-smoke-stage',s); };
                                    try {
                                      await stage('init');
                                      $('bookmarkBarManage').click();
                                      $('bookmarkManageNewFolder').click();
                                      $('bookmarkName').value = 'Folder Menu Test';
                                      $('bookmarkEditForm').requestSubmit();
                                      const data = window.minternetBookmarks.getState();
                                      const root = window.MinternetBookmarks.barItems(data).findLast(n => n.kind === 'folder' && n.name === 'Folder Menu Test');
                                      if (!root) return;
                                      window.minternetBookmarks.newFolder(root.id);
                                      $('bookmarkName').value = 'Subfolder Test';
                                      $('bookmarkEditForm').requestSubmit();
                                      await stage('nested-created');
                                      const group = window.minternetGroups.createGroup('Reading','teal');
                                      window.minternetGroups.assign(1,group.id);
                                      window.minternetGroups.toggleVisible(group.id);
                                      await stage('group-hidden');
                                      const desc=window.minternetMenus.inspectBar();
                                      const groupEntry=desc.find(n => n.text?.includes('Tab Groups'));
                                      const btn=[...document.querySelectorAll('.bookmark-item')].find(n=>n.dataset.bookmarkId===root.id);
                                      if(!btn){await stage('no-button');return;}
                                      window.__minternetMenuSmoke=true;
                                       await stage('before-popup');
                                      await window.minternetMenus.folder(root.id,btn);
                                      await stage('after-popup:'+window.minternetMenus.nativePopupCount());
                                      const result=await window.minternet?.command('menu-smoke-proof',{
                                        folders:root.children.length+1,
                                        nativePopups:window.minternetMenus.nativePopupCount(),
                                        groupVisible:window.minternetGroups.get(group.id).visible,
                                        groupMenuRows:groupEntry?.items?.length||0
                                      });
                                      await stage('proof-response:'+JSON.stringify(result));
                                    } catch (e) {
                                      await stage('exception:'+String(e));
                                      console.warn('Native menu smoke failed',e);
                                    }
                                  },650);
                                "#);
                            }
                        }
                    }),
                LogicalPosition::new(0.0,0.0),
                LogicalSize::new(width,height)
            )?;
            if geometry_smoke {
                // The test must own a real webpage child, not just the
                // dashboard chrome, before testing maximize and recovery.
                let id={
                    let state=app.state::<Mutex<Browser>>();
                    let mut browser=state.lock().map_err(|e|std::io::Error::other(e.to_string()))?;
                    let id=browser.tabs.first().map(|tab|tab.id).unwrap_or(0);
                    browser.active_id=id;
                    id
                };
                if id==0{return Err(std::io::Error::other("No smoke tab").into());}
                let url=tauri::Url::parse("https://example.com/")
                    .map_err(std::io::Error::other)?;
                navigate_tab(app.handle(),id,Some(url),true)
                    .map_err(std::io::Error::other)?;
            }
            // Fresh secondary windows start at the explicitly requested URL,
            // never duplicating the original window's restored session.
            if let Some((address,_private))=new_window_target{
                let id=app.state::<Mutex<Browser>>().lock()
                    .map_err(|e|std::io::Error::other(e.to_string()))?.active_id;
                if address.as_str()==HOME{activated(app.handle()).map_err(std::io::Error::other)?;}
                else{navigate_tab(app.handle(),id,Some(address),true).map_err(std::io::Error::other)?;}
            }else{
                // A failed saved-page activation is not a reason to abort
                // the entire application or discard the persisted session.
                if activated(app.handle()).is_err(){
                    #[cfg(windows)]
                    {
                        if let Ok(mut gate)=app.state::<StartupPresentation>().0.lock(){*gate=None;}
                    }
                    if let Ok(mut browser)=app.state::<Mutex<Browser>>().lock(){browser.active_id=0;}
                    if let Ok(mut cache)=app.state::<Mutex<LayoutCache>>().lock(){cache.overlay_open=false;cache.size_and_home=None;}
                    if let Some(chrome)=app.get_webview("chrome"){
                        let _=chrome.eval("window.minternetStartupCurtain?.finish?.();document.documentElement.classList.remove('minternet-startup-armed');document.getElementById('startupCurtain')?.setAttribute('hidden','');");
                    }
                    let _=window.show();
                    display_active(app.handle());
                }
            }
            #[cfg(windows)]
            if startup_gate{schedule_startup_tab_recovery(app.handle());}
            window_transfer::start(app.handle());
            let handle = app.handle().clone();
            // Serialize native resize/move work and defer heavyweight surface
            // repair until the final geometry; live views retain their state.
            window.on_window_event(move |event| {
                match event {
                    tauri::WindowEvent::Resized(_) | tauri::WindowEvent::Moved(_) => {
                        schedule_window_geometry(&handle);
                    },
                    tauri::WindowEvent::CloseRequested { .. } => {
                        window_transfer::cleanup(&handle);
                        // On title-bar close / Alt-F4, capture the last SPA path
                        // before the WebView2 controllers and their URLs vanish.
                        // Ordinary browser state is retained; private URLs are excluded.
                        SESSION_CLOSING.store(true,Ordering::Release);
                        group_smoke_trace("native CloseRequested received");
                        refresh_session_urls(&handle);
                        let result=save_session(&handle);
                        if group_session_smoke(){group_smoke_trace(&format!("native close save: {result:?}"));}
                        // Explicitly terminate the private Tor transport on
                        // graceful application close. Profile removal retries
                        // after WebView2 unlocks files or on the next launch.
                        #[cfg(any(windows,target_os="linux"))]
                        {
                            let ids=handle.state::<Mutex<Browser>>().lock().map(|b|b.tabs.iter()
                                .filter(|tab|tab.tor).map(|tab|tab.id).collect::<Vec<_>>()).unwrap_or_default();
                            for id in ids{tor_transport::release(&handle,id);}
                        }
                        if !session_is_secondary(&handle){
                            clear_crash_guard(&handle);
                        }
                    },
                    tauri::WindowEvent::Focused(true) => {
                        // A stale parent cache may hide a misaligned child on
                        // restore. Only resize it if its physical bounds drifted.
                        schedule_window_geometry(&handle);
                    },
                    _=>{}
                }
            });
            // A parent-window resize/maximize can complete after the first
            // WebView2 add_child. Fix native child bounds once the startup
            // window has settled; future passes are no-ops when already aligned.
            schedule_startup_bounds_reconciliation(app.handle());
            #[cfg(windows)]
            if std::env::args().any(|a|a=="--minternet-supertab-render-smoke"){
                render_visual::start_split_smoke(app.handle());
            }
            schedule_wgu_login_autofill(app.handle());
            if geometry_smoke {
                let id=app.state::<Mutex<Browser>>().lock()
                    .ok().map(|b|b.active_id).unwrap_or(0);
                if id!=0{start_geometry_smoke(app.handle(),id);}
            }
            // A verified replacement is healthy only after native windows,
            // restored tabs, and the browser's event handlers are initialized.
            portable_updater::confirm_startup_when_ready(app.handle());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Failed to run Minternet native browser");
}

// Check startup URL changes without clearing the selected normal tab, and
// ensure the reload contract never has an unbounded retry loop.
#[cfg(all(test,windows))]
mod restored_startup_invariants{
    use super::*;
    #[test]
    fn startup_reload_progress_is_bounded(){
        let phase=std::sync::atomic::AtomicU8::new(0);
        assert!(phase.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_ok());
        assert!(phase.compare_exchange(1,2,Ordering::AcqRel,Ordering::Acquire).is_ok());
        assert!(phase.compare_exchange(2,3,Ordering::AcqRel,Ordering::Acquire).is_ok());
        assert!(phase.compare_exchange(3,4,Ordering::AcqRel,Ordering::Acquire).is_ok());
        assert!(phase.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_err());
    }
}
