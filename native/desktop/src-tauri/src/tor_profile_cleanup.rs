//! Lifecycle cleanup for *only* Minternet-owned, ephemeral Tor directories.
//! Never infer ownership from age, an old random name, or a normal profile.
//! A live/unknown process, malformed marker, symlink or uncertain directory
//! layout is retained. File locks are retried after the next launch.
use std::{fs,io::{self,Read,Write},path::{Path,PathBuf}};

const MARKER:&str=".minternet-tor-ephemeral-v1";
fn valid_tag(tag:&str)->bool{
    tag.len()==32&&tag.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))
}
fn marker_text(pid:u32,tag:&str)->String{
    format!("minternet-tor-ephemeral-v1\npid={pid}\nnonce={tag}\n")
}
fn session_name(pid:u32,tag:&str)->String{format!("session-{pid}-{tag}")}
fn owner(name:&str)->Option<(u32,&str)>{
    let (pid,tag)=name.strip_prefix("session-")?.split_once('-')?;
    let parsed=pid.parse::<u32>().ok()?;
    if parsed==0||pid!=parsed.to_string()||!valid_tag(tag){return None;}
    Some((parsed,tag))
}
fn tab_name(name:&str)->bool{
    let Some(id)=name.strip_prefix("tab-")else{return false;};
    id.parse::<u32>().ok().is_some_and(|n|n!=0&&id==n.to_string())
}
fn no_reparse(metadata:&fs::Metadata)->bool{
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions/mount points and other Windows reparse points must not
        // be mistaken for ordinary directories or ownership markers.
        metadata.file_attributes()&0x400==0
    }
    #[cfg(not(windows))]
    {!metadata.file_type().is_symlink()}
}
fn directory(path:&Path)->bool{
    fs::symlink_metadata(path).ok().is_some_and(|m|m.file_type().is_dir()&&no_reparse(&m))
}
fn safe_remove_tab(path:&Path)->io::Result<()>{
    if !directory(path){return Err(fail());}
    #[cfg(windows)]
    {
        // Conservatively retain a subtree containing any reparse point.
        // No recursive enumeration ever crosses an uncertain link target.
        let mut stack=vec![path.to_path_buf()];
        let mut count=0usize;
        while let Some(dir)=stack.pop(){
            if !directory(&dir){return Err(fail());}
            for item in fs::read_dir(dir)?{
                let item=item?;count+=1;
                if count>100_000{return Err(fail());}
                let metadata=fs::symlink_metadata(item.path())?;
                if !no_reparse(&metadata){return Err(fail());}
                if metadata.file_type().is_dir(){stack.push(item.path());}
            }
        }
    }
    fs::remove_dir_all(path)
}
fn own_marker(path:&Path,pid:u32,tag:&str)->bool{
    if !directory(path)||!valid_tag(tag){return false;}
    let marker=path.join(MARKER);
    let Ok(metadata)=fs::symlink_metadata(&marker)else{return false;};
    if !metadata.file_type().is_file()||!no_reparse(&metadata)||metadata.len()>160{return false;}
    let Ok(file)=fs::File::open(marker)else{return false;};
    let mut text=String::new();
    file.take(161).read_to_string(&mut text).is_ok()&&text==marker_text(pid,tag)
}
fn exact_children(session:&Path)->Option<Vec<PathBuf>>{
    let mut tabs=Vec::new();
    for entry in fs::read_dir(session).ok()?{
        let entry=entry.ok()?;
        let name=entry.file_name();
        let name=name.to_str()?;
        if name==MARKER{
            let metadata=fs::symlink_metadata(entry.path()).ok()?;
            if !metadata.file_type().is_file()||!no_reparse(&metadata){return None;}
        }else{
            if !tab_name(name)||!directory(&entry.path()){return None;}
            tabs.push(entry.path());
        }
    }
    Some(tabs)
}
fn fail()->io::Error{io::Error::new(io::ErrorKind::PermissionDenied,"Tor profile ownership could not be established")}

/// Only a newly created directory gets a new ownership marker. Never
/// retroactively bless an existing unmarked renderer directory as ours.
pub fn ensure_session(root:&Path,pid:u32,tag:&str)->io::Result<PathBuf>{
    if pid==0||!valid_tag(tag){return Err(fail());}
    fs::create_dir_all(root)?;
    if !directory(root){return Err(fail());}
    let session=root.join(session_name(pid,tag));
    match fs::create_dir(&session){
        Ok(())=>{
            let marker=session.join(MARKER);
            let mut file=fs::OpenOptions::new().create_new(true).write(true).open(marker)?;
            file.write_all(marker_text(pid,tag).as_bytes())?;
            file.sync_all()?;
        },
        Err(error) if error.kind()==io::ErrorKind::AlreadyExists=>{},
        Err(error)=>return Err(error),
    }
    if !own_marker(&session,pid,tag){return Err(fail());}
    Ok(session)
}
pub fn session_path(root:&Path,pid:u32,tag:&str)->PathBuf{root.join(session_name(pid,tag))}
pub fn profile_path(root:&Path,pid:u32,tag:&str,id:u32)->PathBuf{
    session_path(root,pid,tag).join(format!("tab-{id}"))
}
pub fn ensure_profile(root:&Path,pid:u32,tag:&str,id:u32)->io::Result<PathBuf>{
    if id==0{return Err(fail());}
    let session=ensure_session(root,pid,tag)?;
    let path=session.join(format!("tab-{id}"));
    match fs::symlink_metadata(&path){
        Ok(meta) if !meta.file_type().is_dir()||!no_reparse(&meta)=>Err(fail()),
        Ok(_)=>Ok(path),
        Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(path),
        Err(e)=>Err(e)
    }
}
/// A distinct WebView2 user data folder for each SOCKS generation. This
/// prevents a still-running old WebView2 process from sharing incompatible
/// proxy options with the replacement controller. The owned tab remains
/// the sole cleanup boundary for all its generations.
pub fn ensure_generation(tab:&Path,generation:&str)->io::Result<PathBuf>{
    if !valid_tag(generation){return Err(fail());}
    match fs::create_dir(tab){
        Ok(())=>{},
        Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>{},
        Err(e)=>return Err(e)
    }
    if !directory(tab){return Err(fail());}
    let path=tab.join(format!("proxy-{generation}"));
    match fs::create_dir(&path){
        Ok(())=>{},
        Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>{},
        Err(e)=>return Err(e)
    }
    if !directory(&path){return Err(fail());}
    Ok(path)
}
/// Scoped tab cleanup never touches the session marker or other tabs.
/// Recheck exact owner marker and reject top-level symlinks every attempt.
pub fn cleanup_tab(root:&Path,pid:u32,tag:&str,id:u32)->io::Result<()>{
    let session=session_path(root,pid,tag);
    if !directory(root)||!own_marker(&session,pid,tag)||id==0{return Err(fail());}
    let path=profile_path(root,pid,tag,id);
    match fs::symlink_metadata(&path){
        Ok(meta) if meta.file_type().is_dir()&&no_reparse(&meta)=>safe_remove_tab(&path),
        Ok(_)=>Err(fail()),
        Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(()),
        Err(e)=>Err(e)
    }
}
// The owner marker is removed only AFTER all renderer subtrees were removed.
// A locked WebView2 file leaves proof of ownership intact for subsequent runs.
// The deletion hook enables a deterministic lock/failure regression test.
fn cleanup_session_with(session:&Path,pid:u32,tag:&str,
    remove:impl Fn(&Path)->io::Result<()>)->io::Result<()>{
    if !own_marker(session,pid,tag){return Err(fail());}
    let tabs=exact_children(session).ok_or_else(fail)?;
    for tab in tabs{remove(&tab)?;}
    if !own_marker(session,pid,tag)||!exact_children(session).is_some_and(|tabs|tabs.is_empty()){
        return Err(fail());
    }
    fs::remove_file(session.join(MARKER))?;
    fs::remove_dir(session)
}
fn cleanup_session(session:&Path,pid:u32,tag:&str)->io::Result<()>{
    cleanup_session_with(session,pid,tag,safe_remove_tab)
}
/// Reap only fully identified sessions belonging to a certainly dead owner.
/// Existing random-only session names from prior releases are deliberately
/// left alone because their owner cannot be established safely.
pub fn cleanup_dead(root:&Path,current:u32,live:impl Fn(u32)->bool)->usize{
    if !directory(root){return 0;}
    let Ok(entries)=fs::read_dir(root)else{return 0;};
    let mut removed=0;
    let mut eligible=0;
    for item in entries.flatten(){
        if eligible>=64{break;}
        let name=item.file_name();
        let Some(name)=name.to_str()else{continue;};
        let Some((pid,tag))=owner(name)else{continue;};
        if pid==current||live(pid)||!directory(&item.path()){continue;}
        eligible+=1;
        if cleanup_session(&item.path(),pid,tag).is_ok(){removed+=1;}
    }
    removed
}

#[cfg(test)]
mod tests{
    use super::*;
    const TAG:&str="1234567890abcdef1234567890abcdef";
    const CHILD_ENV:&str="MINTERNET_OWNED_TOR_TEST_CHILD";
    fn test_root()->PathBuf{
        let root=std::env::temp_dir().join(format!("minternet-tor-cleanup-test-{}-{:032x}",std::process::id(),rand::random::<u128>()));
        fs::create_dir_all(&root).unwrap();root
    }
    fn make(root:&Path,pid:u32)->PathBuf{
        let tab=ensure_profile(root,pid,TAG,1).unwrap();
        fs::create_dir_all(&tab).unwrap();fs::write(tab.join("synthetic-cache"),b"synthetic").unwrap();
        tab.parent().unwrap().to_path_buf()
    }
    #[test] fn only_exact_dead_owned_tor_dirs_are_removed(){
        let root=test_root();
        let own=make(&root,1001);let active=make(&root,1002);let current=make(&root,1003);
        let unknown=root.join("session-1004-1234567890abcdef1234567890abcdef");
        fs::create_dir_all(&unknown).unwrap();fs::write(unknown.join("ordinary"),b"keep").unwrap();
        let malformed=make(&root,1005);fs::write(malformed.join(MARKER),b"wrong owner").unwrap();
        let unexpected=make(&root,1006);fs::write(unexpected.join("unrecognized-user-file"),b"keep").unwrap();
        let legacy=root.join("session-1234567890abcdef1234567890abcdef");fs::create_dir_all(&legacy).unwrap();
        let ordinary=root.join("Default");fs::create_dir_all(&ordinary).unwrap();
        assert_eq!(cleanup_dead(&root,1003,|pid|pid==1002),1);
        assert!(!own.exists());
        for retained in [active,current,unknown,malformed,unexpected,legacy,ordinary]{assert!(retained.exists());}
        fs::remove_dir_all(root).unwrap();
    }
    #[test] fn uncertain_marker_cannot_be_adopted_and_other_tabs_are_untouched(){
        let root=test_root();let existing=session_path(&root,1001,TAG);
        fs::create_dir_all(&existing).unwrap();assert!(ensure_profile(&root,1001,TAG,1).is_err());
        fs::remove_dir(&existing).unwrap();
        let session=make(&root,1001);
        let second=ensure_profile(&root,1001,TAG,2).unwrap();fs::create_dir_all(&second).unwrap();
        cleanup_tab(&root,1001,TAG,1).unwrap();
        assert!(own_marker(&session,1001,TAG));assert!(second.exists());assert!(!session.join("tab-1").exists());
        assert!(cleanup_tab(&root,1002,TAG,2).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test] fn each_proxy_generation_stays_within_owned_tab_and_cleanup_removes_both(){
        let root=test_root();let session=make(&root,1001);
        let tab=session.join("tab-1");
        let first=ensure_generation(&tab,TAG).unwrap();
        let second=ensure_generation(&tab,"fedcba0987654321fedcba0987654321").unwrap();
        assert_ne!(first,second);assert_eq!(first.parent(),Some(tab.as_path()));
        fs::write(first.join("synthetic-cookie"),b"first").unwrap();
        assert!(!second.join("synthetic-cookie").exists());
        assert_eq!(ensure_generation(&tab,TAG).unwrap(),first);
        assert!(ensure_generation(&tab,"../ordinary").is_err());
        cleanup_tab(&root,1001,TAG,1).unwrap();
        assert!(!first.exists()&&!second.exists());assert!(own_marker(&session,1001,TAG));
        fs::remove_dir_all(root).unwrap();
    }
    #[test] fn locked_files_retain_owner_marker_and_allow_later_recovery(){
        let root=test_root();let session=make(&root,1001);
        assert!(cleanup_session_with(&session,1001,TAG,|_|Err(io::Error::new(io::ErrorKind::PermissionDenied,"locked"))).is_err());
        assert!(own_marker(&session,1001,TAG));assert!(session.join("tab-1/synthetic-cache").exists());
        assert_eq!(cleanup_dead(&root,0,|_|false),1);assert!(!session.exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test] fn actual_windows_file_lock_keeps_owner_marker_until_unlocked(){
        use std::os::windows::fs::OpenOptionsExt;
        let root=test_root();let session=make(&root,1001);
        let locked=fs::OpenOptions::new().read(true).share_mode(0).open(session.join("tab-1/synthetic-cache")).unwrap();
        assert!(cleanup_session(&session,1001,TAG).is_err());assert!(own_marker(&session,1001,TAG));
        drop(locked);
        assert_eq!(cleanup_dead(&root,0,|_|false),1);assert!(!session.exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test] fn windows_junction_is_not_followed_or_deleted_as_owned_profile(){
        let root=test_root();let other=test_root();let sentinel=other.join("must-survive");
        fs::write(&sentinel,b"keep").unwrap();
        let session=make(&root,1001);
        let link=session.join("tab-1").join("junction");
        // Use PowerShell's structured Junction operation instead of cmd.exe
        // parsing mixed separators as mklink switches. Only generated paths
        // are supplied through environment variables; no path interpolation.
        let output=std::process::Command::new("powershell.exe")
            .args(["-NoProfile","-NonInteractive","-Command",
                "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MINTERNET_TEST_JUNCTION -Target $env:MINTERNET_TEST_TARGET | Out-Null"])
            .env("MINTERNET_TEST_JUNCTION",&link).env("MINTERNET_TEST_TARGET",&other)
            .output().unwrap();
        assert!(output.status.success(),"disposable junction fixture creation failed: {}",String::from_utf8_lossy(&output.stderr));
        assert!(!no_reparse(&fs::symlink_metadata(&link).unwrap()),"fixture must be a real Windows reparse point");
        assert_eq!(fs::read(link.join("must-survive")).unwrap(),b"keep","junction must actually resolve to the external sentinel");
        assert!(cleanup_session(&session,1001,TAG).is_err());
        assert!(own_marker(&session,1001,TAG));assert!(sentinel.exists());
        fs::remove_dir(&link).unwrap();
        assert_eq!(cleanup_dead(&root,0,|_|false),1);assert!(sentinel.exists());
        fs::remove_dir_all(root).unwrap();fs::remove_dir_all(other).unwrap();
    }
    #[cfg(unix)]
    #[test] fn top_level_symlink_is_retained_and_nested_symlink_never_deletes_target(){
        use std::os::unix::fs::symlink;
        let root=test_root();let other=test_root();let sentinel=other.join("must-survive");fs::write(&sentinel,b"keep").unwrap();
        let session=make(&root,1001);symlink(&other,session.join("tab-1/linked")).unwrap();
        let fake=session_path(&root,1002,TAG);symlink(&other,&fake).unwrap();
        assert_eq!(cleanup_dead(&root,0,|_|false),1);
        assert!(sentinel.exists());assert!(fs::symlink_metadata(fake).unwrap().file_type().is_symlink());
        fs::remove_dir_all(root).unwrap();fs::remove_dir_all(other).unwrap();
    }
    // Spawn a real test child, create its own profile, keep a file open, and
    // wait for an explicit clean-exit signal. The parent can also kill it.
    #[test] fn owned_child_fixture(){
        let Some(root)=std::env::var_os(CHILD_ENV)else{return;};
        let root=PathBuf::from(root);let pid=std::process::id();
        let session=make(&root,pid);
        let held=fs::File::open(session.join("tab-1/synthetic-cache")).unwrap();
        fs::write(root.join(format!("ready-{pid}")),b"ready").unwrap();
        for _ in 0..200{
            if root.join(format!("clean-{pid}")).exists(){drop(held);cleanup_session(&session,pid,TAG).unwrap();return;}
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("Fixture parent did not finish");
    }
    fn start_child(root:&Path)->std::process::Child{
        let mut child=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","tor_profile_cleanup::tests::owned_child_fixture","--nocapture"])
            .env(CHILD_ENV,root).spawn().unwrap();
        let ready=root.join(format!("ready-{}",child.id()));
        for _ in 0..180{
            if ready.exists(){return child;}
            if child.try_wait().unwrap().is_some(){panic!("Fixture child exited before ready");}
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _=child.kill();let _=child.wait();panic!("Fixture child timed out")
    }
    #[test] fn actual_process_exit_and_crash_recovery_leave_ordinary_data_intact(){
        let root=test_root();let normal=root.join("ordinary-profile");fs::create_dir_all(&normal).unwrap();
        fs::write(normal.join("sentinel"),b"untouched").unwrap();
        let mut clean=start_child(&root);let pid=clean.id();let session=session_path(&root,pid,TAG);
        assert!(super::super::session_lifecycle::is_running(pid));assert_eq!(cleanup_dead(&root,std::process::id(),super::super::session_lifecycle::is_running),0);
        fs::write(root.join(format!("clean-{pid}")),b"exit").unwrap();
        assert!(clean.wait().unwrap().success());assert!(!session.exists());
        let mut crash=start_child(&root);let pid=crash.id();let session=session_path(&root,pid,TAG);
        assert!(session.exists());crash.kill().unwrap();let _=crash.wait().unwrap();
        assert!(!super::super::session_lifecycle::is_running(pid));
        assert_eq!(cleanup_dead(&root,std::process::id(),super::super::session_lifecycle::is_running),1);
        assert!(!session.exists());assert_eq!(fs::read(normal.join("sentinel")).unwrap(),b"untouched");
        fs::remove_dir_all(root).unwrap();
    }
}
