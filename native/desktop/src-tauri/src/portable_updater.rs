//! Windows portable updater. Never executes an unverified GitHub asset.
//! The downloaded and SHA-256-checked new EXE becomes a short-lived helper.
//! Only after the old process exits may it replace the same on-disk filename.
use std::{fs,io::{Read,Write},path::{Path,PathBuf},process::Command,sync::atomic::{AtomicBool,Ordering},time::{Duration,SystemTime,UNIX_EPOCH}};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use tauri::{AppHandle,Emitter,Manager};
use std::sync::Arc;

static RUNNING:AtomicBool=AtomicBool::new(false);
const API:&str="https://api.github.com/repos/marcusdhaynes/Minternet/releases/latest";
const RELEASE_LIST_API:&str="https://api.github.com/repos/marcusdhaynes/Minternet/releases?per_page=100";
const MAX_EXE:u64=50_000_000;

// Small CI-only marker. The EXE itself reports the compiled build identity,
// allowing Actions to reject packages whose embedded version differs from
// their GitHub Release tag. This never opens a browser or modifies user data.
pub fn maybe_version_smoke()->bool{
    if !std::env::args_os().any(|a|a==std::ffi::OsStr::new("--minternet-build-version-smoke")) {
        return false;
    }
    let marker=std::env::temp_dir()
        .join(format!("minternet-version-{}.txt",std::process::id()));
    let _=fs::write(marker,installed_version());
    true
}
pub fn installed_version()->String {
    let version=env!("CARGO_PKG_VERSION");
    match (option_env!("MINTERNET_BUILD_RUN_ID"),option_env!("MINTERNET_BUILD_SHA")) {
        (Some(run),Some(sha)) if run.parse::<u64>().is_ok()&&sha.len()>=8 =>
            format!("{version}-build.{run}-g{}",&sha[..8]),
        _=>version.to_string()
    }
}
fn version_key(value:&str)->Option<(u64,u64,u64,u64)>{
    let raw=value.trim_start_matches('v');
    let (base,extra)=raw.split_once("-build.").unwrap_or((raw,"0"));
    let mut parts=base.split('.');
    let a=parts.next()?.parse().ok()?;
    let b=parts.next()?.parse().ok()?;
    let c=parts.next()?.parse().ok()?;
    if parts.next().is_some(){return None;}
    let serial=extra.split('-').next()?.parse().ok()?;
    Some((a,b,c,serial))
}
fn latest_asset(data:&Value)->Result<(String,String,String),String>{
    let tag=data.get("tag_name").and_then(Value::as_str).ok_or("Release has no tag")?;
    if !tag.starts_with('v')||version_key(tag).is_none(){return Err("Release tag is invalid".into());}
    let current=installed_version();
    if version_key(tag)<=version_key(&current){
        return Err(format!("Already at the latest installed build ({current})"));
    }
    let assets=data.get("assets").and_then(Value::as_array).ok_or("Release has no assets")?;
    let prefix=format!("Minternet-Windows-Portable-{tag}.exe");
    let mut binary=None;
    let mut checksum=None;
    for asset in assets {
        let Some(name)=asset.get("name").and_then(Value::as_str) else{continue};
        let Some(url)=asset.get("browser_download_url").and_then(Value::as_str) else{continue};
        let exact=format!("https://github.com/marcusdhaynes/Minternet/releases/download/{tag}/{name}");
        if url!=exact{continue;}
        if name==prefix {binary=Some(url.to_string());}
        if name=="SHA256SUMS.txt" {checksum=Some(url.to_string());}
    }
    let binary=binary.ok_or("Release is missing its matching portable Windows EXE")?;
    let checksum=checksum.ok_or("Release is missing SHA256SUMS.txt")?;
    Ok((prefix,binary,checksum))
}
fn installable(release:&Value)->bool{
    if release.get("draft").and_then(Value::as_bool)==Some(true) ||
       release.get("prerelease").and_then(Value::as_bool)==Some(true){return false;}
    let Some(tag)=release.get("tag_name").and_then(Value::as_str) else{return false};
    if !tag.starts_with('v')||version_key(tag).is_none(){return false;}
    let expected=format!("Minternet-Windows-Portable-{tag}.exe");
    let Some(assets)=release.get("assets").and_then(Value::as_array) else{return false};
    let valid=|name:&str|assets.iter().any(|asset|
        asset.get("name").and_then(Value::as_str)==Some(name) &&
        asset.get("browser_download_url").and_then(Value::as_str)
            .is_some_and(|url|url==format!("https://github.com/marcusdhaynes/Minternet/releases/download/{tag}/{name}"))
    );
    valid(&expected)&&valid("SHA256SUMS.txt")
}
fn newest_installable(releases:&[Value])->Option<&Value>{
    releases.iter().filter(|value|installable(value)).max_by_key(|value|
        value.get("tag_name").and_then(Value::as_str).and_then(version_key)
    )
}
fn fetch_newest_published()->Result<Value,String>{
    // GitHub's /latest label can lag behind the highest build number.
    // Worse, hundreds of unfinished legacy draft releases can fill the
    // first 100-result page. Keep scanning until TWO pages with verified
    // Windows builds are found (or GitHub has no further pages). Never
    // claim "up to date" based on an all-draft page.
    let mut candidates=Vec::new();
    let mut errors=Vec::new();
    match remote_json(API){
        Ok(value)=>candidates.push(value),
        Err(error)=>errors.push(error),
    }
    let mut verified_pages=0u8;
    for page in 1..=10{
        let endpoint=format!("{RELEASE_LIST_API}&page={page}");
        match remote_json(&endpoint){
            Ok(Value::Array(items))=>{
                let has_verified=items.iter().any(installable);
                let last_page=items.len()<100;
                candidates.extend(items);
                if has_verified{verified_pages+=1;}
                if last_page||verified_pages>=2{break;}
            },
            Ok(value)=>{
                candidates.push(value);
                break;
            },
            Err(error)=>{
                errors.push(error);
                break;
            }
        }
    }
    newest_installable(&candidates).cloned().ok_or_else(||
        if errors.len()>=2{"GitHub Releases could not be checked".to_string()}
        else{"No verified Windows release with EXE and SHA256SUMS is published".to_string()}
    )
}
pub fn check()->Result<Value,String>{
    fetch_newest_published()
}
fn remote(url:&str)->Result<ureq::Response,String>{
    let asset=url.starts_with("https://github.com/");
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(12))
        .timeout_read(Duration::from_secs(45))
        .timeout_write(Duration::from_secs(20))
        .build().get(url)
        .set("User-Agent","Minternet-Portable-Updater")
        .set("Accept",if asset{"application/octet-stream"}else{"application/vnd.github+json"})
        .timeout(Duration::from_secs(if asset{300}else{45}))
        .call().map_err(|e|format!("GitHub request failed: {e}"))
}
// Use the Windows-supplied HTTPS client as an independent transport fallback.
// Do not read user curl configuration or allow insecure protocols/redirects.
// The existing exact filename, executable header and SHA-256 checks still gate execution.
#[cfg(windows)]
fn system_curl(url:&str,limit:u64)->Result<Command,String>{
    use std::os::windows::process::CommandExt;
    if !url.starts_with("https://api.github.com/repos/marcusdhaynes/Minternet/releases")
        && !url.starts_with("https://github.com/marcusdhaynes/Minternet/releases/download/"){
        return Err("Untrusted update endpoint".into());
    }
    let root=std::env::var_os("SystemRoot").ok_or("Windows directory unavailable")?;
    let mut command=Command::new(PathBuf::from(root).join("System32").join("curl.exe"));
    command.creation_flags(0x08000000);
    command.args(["-q","--fail","--silent","--show-error","--location",
        "--proto","=https","--proto-redir","=https","--connect-timeout","12",
        "--max-time","300","--max-filesize",&limit.to_string(),
        "--user-agent","Minternet-Portable-Updater","--url",url]);
    Ok(command)
}
fn remote_bytes(url:&str,limit:u64)->Result<Vec<u8>,String>{
    let primary:Result<Vec<u8>,String>=(||{
        let mut data=Vec::new();
        remote(url)?.into_reader().take(limit+1).read_to_end(&mut data)
            .map_err(|e|format!("GitHub response interrupted: {e}"))?;
        if data.len() as u64>limit{return Err("Update response exceeds size limit".into());}
        Ok(data)
    })();
    match primary {
        Ok(data)=>Ok(data),
        Err(error)=>{
            #[cfg(windows)] {
                let output=system_curl(url,limit)?.output()
                    .map_err(|e|format!("{error}; Windows HTTPS fallback unavailable: {e}"))?;
                if !output.status.success() || output.stdout.len() as u64>limit{
                    return Err(format!("{error}; Windows HTTPS fallback failed: {}",String::from_utf8_lossy(&output.stderr).trim()));
                }
                return Ok(output.stdout);
            }
            #[cfg(not(windows))]
            Err(error)
        }
    }
}
fn remote_json(url:&str)->Result<Value,String>{
    serde_json::from_slice(&remote_bytes(url,16_000_000)?)
        .map_err(|e|format!("Invalid release metadata: {e}"))
}
#[cfg(windows)]
fn download_exe(app:&AppHandle,url:&str,path:&Path)->Result<u64,String>{
    let primary:Result<u64,String>=(||{
        let mut response=remote(url)?.into_reader().take(MAX_EXE+1);
        let mut output=fs::File::create(path).map_err(|e|e.to_string())?;
        let bytes=std::io::copy(&mut response,&mut output).map_err(|e|format!("Download interrupted: {e}"))?;
        output.flush().map_err(|e|e.to_string())?;
        if !(100_000..=MAX_EXE).contains(&bytes){return Err("Downloaded EXE has an invalid size".into());}
        Ok(bytes)
    })();
    match primary {
        Ok(bytes)=>Ok(bytes),
        Err(error)=>{
            let _=fs::remove_file(path);
            report(app,"downloading","Connection interrupted. Retrying with Windows HTTPS…");
            let output=system_curl(url,MAX_EXE)?.arg("--output").arg(path).output()
                .map_err(|e|format!("{error}; Windows HTTPS fallback unavailable: {e}"))?;
            if !output.status.success(){
                let _=fs::remove_file(path);
                return Err(format!("{error}; Windows HTTPS fallback failed: {}",String::from_utf8_lossy(&output.stderr).trim()));
            }
            fs::metadata(path).map(|m|m.len()).map_err(|e|e.to_string())
        }
    }
}
fn sha256_file(path:&Path)->Result<String,String>{
    let mut file=fs::File::open(path).map_err(|e|e.to_string())?;
    let mut digest=Sha256::new();
    let mut block=[0u8;65536];
    loop{
        let n=file.read(&mut block).map_err(|e|e.to_string())?;
        if n==0{break;}
        digest.update(&block[..n]);
    }
    Ok(format!("{:x}",digest.finalize()))
}
fn expected_hash(text:&str,name:&str)->Result<String,String>{
    for line in text.lines(){
        let mut fields=line.split_whitespace();
        let Some(hash)=fields.next() else{continue};
        let Some(file)=fields.next() else{continue};
        if file.trim_start_matches('*')==name &&
           hash.len()==64 && hash.bytes().all(|c|c.is_ascii_hexdigit()) {
            return Ok(hash.to_ascii_lowercase());
        }
    }
    Err("Release checksum does not list the exact Windows executable".into())
}
fn report(app:&AppHandle,kind:&str,message:&str){
    let _=app.emit_to("chrome","minternet:update",json!({"kind":kind,"message":message}));
}
#[cfg(windows)]
fn prepare(app:&AppHandle)->Result<(),String>{
    let target=std::env::current_exe().map_err(|e|e.to_string())?
        .canonicalize().map_err(|e|e.to_string())?;
    if !target.is_file() || target.extension().and_then(|s|s.to_str())
        .is_none_or(|s|!s.eq_ignore_ascii_case("exe")) {
        return Err("Portable update requires an installed Windows EXE".into());
    }
    if super::session_is_secondary(app){
        return Err("Close the main browser window and restart Minternet before installing an update from a secondary window.".into());
    }
    let parent=target.parent().ok_or("Executable has no parent directory")?;
    let probe=parent.join(format!(".minternet-update-probe-{}",std::process::id()));
    fs::write(&probe,b"write-permission-test").map_err(|e|
        format!("Cannot replace the EXE in its present folder: {e}"))?;
    fs::remove_file(&probe).map_err(|e|e.to_string())?;
    report(app,"checking","Checking published Windows release…");
    let release=fetch_newest_published()?;
    let (name,url,hash_url)=latest_asset(&release)?;
    report(app,"downloading","Downloading verified Windows update…");
    let hashes=String::from_utf8(remote_bytes(&hash_url,65_536)?)
        .map_err(|e|format!("Cannot read release checksum: {e}"))?;
    let expected=expected_hash(&hashes,&name)?;
    let folder=std::env::temp_dir().join(format!("Minternet-update-{}-{}",std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()));
    fs::create_dir_all(&folder).map_err(|e|e.to_string())?;
    let staged=folder.join("Minternet-update-helper.exe");
    let bytes=download_exe(app,&url,&staged).map_err(|error|{
        let _=fs::remove_dir_all(&folder);
        error
    })?;
    if !(100_000..=MAX_EXE).contains(&bytes){
        let _=fs::remove_file(&staged);
        return Err("Downloaded EXE has an invalid size".into());
    }
    let mut header=[0u8;2];
    fs::File::open(&staged).and_then(|mut f|f.read_exact(&mut header))
        .map_err(|e|e.to_string())?;
    if &header!=b"MZ" {let _=fs::remove_file(&staged);return Err("Update is not a Windows executable".into());}
    if sha256_file(&staged)?!=expected {
        let _=fs::remove_file(&staged);
        return Err("Update SHA-256 verification failed; original EXE was not changed".into());
    }
    report(app,"restarting","Verified. Replacing Minternet at its current location…");
    let handle=app.clone();
    // WebView state and session persistence belong on the UI thread.
    app.run_on_main_thread(move||{
        super::refresh_session_urls(&handle);
        if let Err(error)=super::save_session(&handle).and_then(|_|super::archive_update_session(&handle)){
            report(&handle,"error",&format!("Could not preserve the browser session: {error}"));
            return;
        }
        let args=["--minternet-apply-update".to_string(),target.to_string_lossy().into_owned(),
            std::process::id().to_string(),expected];
        if let Err(error)=Command::new(&staged).args(&args).spawn(){
            report(&handle,"error",&format!("Unable to start update helper: {error}"));
            return;
        }
        // A separately running, SHA-verified new binary now handles the
        // replacement and rollback; only this point exits the old browser.
        // app.exit bypasses WindowEvent::CloseRequested. Mark this
        // intentional update restart clean BEFORE exiting the old binary,
        // otherwise the replacement wrongly announces a crash.
        super::clear_crash_guard(&handle);
        // Ask WebView2 to close its normal browser window before terminating
        // the process so its persistent cookie jar and localStorage can flush.
        // The helper can only replace the EXE once this process exits. If an
        // OAuth popup or secondary window holds the process open, close the
        // remaining app after a brief bounded flush interval.
        let window_closed=handle.get_window("main")
            .is_some_and(|window|window.close().is_ok());
        if window_closed {
            let closing=handle.clone();
            std::thread::spawn(move||{
                std::thread::sleep(Duration::from_millis(450));
                closing.exit(0);
            });
        }else{
            handle.exit(0);
        }
    }).map_err(|e|e.to_string())?;
    Ok(())
}
#[cfg(not(windows))]
fn prepare(_app:&AppHandle)->Result<(),String>{
    Err("Automatic portable EXE replacement is supported on Windows only".into())
}
pub fn start(app:AppHandle)->Result<(),String>{
    if RUNNING.swap(true,Ordering::AcqRel){return Err("An update is already running".into());}
    std::thread::spawn(move||{
        let result=prepare(&app);
        if let Err(error)=result{report(&app,"error",&error);}
        RUNNING.store(false,Ordering::Release);
    });
    Ok(())
}
/// Called before creating the Tauri GUI when running from the staged executable.
pub fn maybe_run_helper()->bool{
    let mut args=std::env::args_os();
    let _program=args.next();
    if args.next().as_deref()!=Some(std::ffi::OsStr::new("--minternet-apply-update")) {
        return false;
    }
    #[cfg(windows)] {
        let target=args.next().map(PathBuf::from);
        let parent=args.next().and_then(|n|n.to_string_lossy().parse::<u32>().ok());
        let expected=args.next().map(|s|s.to_string_lossy().into_owned());
        let fallback=target.clone();
        let old_pid=parent;
        let status=match (target,parent,expected){
            (Some(target),Some(parent),Some(expected)) =>
                run_helper(&target,parent,&expected),
            _=>Err("Malformed update helper arguments".into())
        };
        if let Err(ref error)=status{
            // A Windows-subsystem application has no visible stderr. Preserve
            // the actual failing OS operation for diagnostics and CI.
            if let Some(pid)=old_pid {
                let marker=std::env::temp_dir()
                    .join(format!("minternet-update-helper-{pid}.failed"));
                let _=fs::write(marker,error.as_bytes());
            }
            eprintln!("Minternet update failed: {error}");
            // Never leave a previously usable EXE closed when a write-lock,
            // antivirus, permission, or startup failure aborts installation.
            if let Some(target)=fallback.filter(|p|
                !old_pid.is_some_and(super::session_lifecycle::is_running) && p.is_file() && p.extension().and_then(|x|x.to_str()).is_some_and(|x|x.eq_ignore_ascii_case("exe"))) {
                let _=Command::new(target).spawn();
            }
        }
        // GitHub Actions must be able to distinguish a verified successful
        // replacement from a rollback or failed update.
        std::process::exit(if status.is_ok(){0}else{1});
    }
    #[cfg(not(windows))]
    return true;
}
#[cfg(windows)]
fn run_helper(target:&Path,old_pid:u32,expected:&str)->Result<(),String>{
    // Only accept the exact portable target under an existing parent directory.
    if old_pid==0 || old_pid==std::process::id() || !target.is_absolute() || !target.is_file(){
        return Err("Invalid update target".into());
    }
    if expected.len()!=64 || !expected.bytes().all(|b|b.is_ascii_hexdigit()){
        return Err("Invalid checksum".into());
    }
    let self_exe=std::env::current_exe().map_err(|e|e.to_string())?;
    if sha256_file(&self_exe)?!=expected.to_ascii_lowercase(){
        return Err("Staged updater no longer matches verified SHA-256".into());
    }
    let filename=target.file_name().ok_or("Missing executable name")?.to_string_lossy();
    let backup=target.with_file_name(format!("{filename}.backup-{old_pid}"));
    let marker=self_exe.parent().ok_or("Missing helper folder")?.join("startup-confirmed");
    // Never overwrite a pre-existing backup or silently discard user files.
    if backup.exists(){return Err("A previous update backup exists; refusing unsafe overwrite".into());}
    // Windows permits renaming some running image files. A successful rename
    // is NOT proof that the old browser released its primary session lock.
    // Never launch replacement while its old process is still running.
    let deadline=std::time::Instant::now()+Duration::from_secs(30);
    while super::session_lifecycle::is_running(old_pid){
        if std::time::Instant::now()>=deadline{
            return Err("Original Minternet process has not fully exited; update deferred without changing the EXE".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut moved=false;
    let mut last_error=String::new();
    for _ in 0..240{
        match fs::rename(target,&backup){
            Ok(())=>{moved=true;break;},
            Err(error)=>{
                last_error=error.to_string();
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    if !moved{return Err(format!(
        "Original EXE could not be renamed at {}: {last_error}",target.display()));}
    if let Err(error)=fs::copy(&self_exe,target){
        // A failed copy may leave a partially written EXE at the original
        // name. Remove it BEFORE restoring the backup (Windows rename will
        // otherwise refuse to replace the corrupt target).
        let _=fs::remove_file(target);
        fs::rename(&backup,target).map_err(|rollback|
            format!("EXE copy failed ({error}); original backup remains at {} because restore failed: {rollback}",backup.display()))?;
        return Err(format!("Cannot place updated EXE; original restored: {error}"));
    }
    if sha256_file(target)?!=expected.to_ascii_lowercase(){
        let _=fs::remove_file(target);
        let _=fs::rename(&backup,target);
        return Err("Installed checksum mismatch; original restored".into());
    }
    let launched=Command::new(target)
        .arg("--minternet-update-confirm")
        .arg(&marker)
        .spawn();
    let mut child=match launched{
        Ok(child)=>child,
        Err(error)=>{
            let _=fs::remove_file(target);
            let _=fs::rename(&backup,target);
            return Err(format!("Relaunch failed, original restored: {error}"));
        }
    };
    let mut confirmed=false;
    for _ in 0..120{
        if marker.exists(){confirmed=true;break;}
        if child.try_wait().map_err(|e|e.to_string())?.is_some(){break;}
        std::thread::sleep(Duration::from_millis(500));
    }
    if !confirmed{
        let _=child.kill();
        let _=child.wait();
        let failed=target.with_file_name(format!("{filename}.failed-{old_pid}"));
        let _=fs::rename(target,&failed);
        fs::rename(&backup,target)
            .map_err(|e|format!("Automatic rollback failed: {e}; backup is at {}",backup.display()))?;
        return Err("New EXE failed startup confirmation; original version restored".into());
    }
    let _=fs::remove_file(&marker);
    // Windows can retain an executable section object briefly after its
    // process has exited. Never assume the first DeleteFile succeeds.
    let mut removed=false;
    for _ in 0..100 {
        match fs::remove_file(&backup) {
            Ok(())=>{removed=true;break;},
            Err(error) if error.kind()==std::io::ErrorKind::NotFound=>{
                removed=true;break;
            },
            Err(_)=>std::thread::sleep(Duration::from_millis(200))
        }
    }
    if !removed {
        // Keep a working updated EXE running; a locked old backup is a
        // cleanup problem, not a reason to roll back a verified update.
        // Move it out of the user's executable folder if Windows permits it.
        let archive=std::env::temp_dir()
            .join(format!("Minternet-old-version-{old_pid}.exe"));
        if !archive.exists() && fs::rename(&backup,&archive).is_ok(){
            let _=fs::remove_file(&archive);
        }
    }
    Ok(())
}
// A native window existing is NOT evidence that the newly installed frontend
// loaded. Only acknowledge a portable replacement after the trusted chrome DOM
// and its command bridge actually execute inside WebView2. Otherwise the helper
// retains the previous binary for automatic rollback on startup failure.
pub fn confirm_startup_when_ready(app:&AppHandle){
    if !std::env::args_os().any(|arg|
        arg==std::ffi::OsStr::new("--minternet-update-confirm")){return;}
    let app=app.clone();
    let acknowledged=Arc::new(AtomicBool::new(false));
    std::thread::spawn(move||{
        for _ in 0..45 {
            if acknowledged.load(Ordering::Acquire){break;}
            std::thread::sleep(Duration::from_millis(700));
            let handle=app.clone();
            let done=acknowledged.clone();
            if app.run_on_main_thread(move||{
                if super::session_is_secondary(&handle)||!super::session_restore_ready(){return;}
                let Some(chrome)=handle.get_webview("chrome") else{return};
                let _=chrome.eval_with_callback(
                    "Boolean(document.readyState==='complete' && document.getElementById('addressForm') && document.getElementById('address') && typeof window.minternet?.command==='function')",
                    move |value|{
                        if value.trim()=="true" && !done.swap(true,Ordering::AcqRel){
                            confirm_startup();
                        }
                    });
            }).is_err(){break;}
        }
    });
}

/// New main process acknowledges startup only after the trusted UI is ready.
pub fn confirm_startup(){
    let mut args=std::env::args_os();
    while let Some(arg)=args.next(){
        if arg==std::ffi::OsStr::new("--minternet-update-confirm"){
            if let Some(marker)=args.next(){
                let path=PathBuf::from(marker);
                if path.parent().is_some_and(|parent|parent.starts_with(std::env::temp_dir())
                    && path.file_name().is_some_and(|s|s=="startup-confirmed")){
                    let _=fs::write(path,b"started");
                }
            }
            break;
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn version_comparison(){
        assert!(version_key("v0.3.0-build.21-g12345678")>version_key("0.3.0-build.20-gabcdef12"));
        assert!(version_key("v0.4.0")>version_key("0.3.0-build.999"));
        assert!(version_key("bad").is_none());
    }
    #[test] fn drafts_are_not_counted_as_installable_windows_releases(){
        let draft=json!({"tag_name":"minternet-build-123",
            "draft":true,"prerelease":true,
            "assets":[{"name":"SHA256SUMS.txt"}]});
        assert!(!installable(&draft));
        assert!(newest_installable(&[draft]).is_none());
    }
    #[test] fn selects_highest_stable_windows_build_not_last_published(){
        let make=|n:u32|json!({
            "tag_name":format!("v0.3.0-build.{n}-g12345678"),
            "assets":[
              {"name":format!("Minternet-Windows-Portable-v0.3.0-build.{n}-g12345678.exe"),
               "browser_download_url":format!(
                "https://github.com/marcusdhaynes/Minternet/releases/download/v0.3.0-build.{n}-g12345678/Minternet-Windows-Portable-v0.3.0-build.{n}-g12345678.exe")},
              {"name":"SHA256SUMS.txt",
               "browser_download_url":format!("https://github.com/marcusdhaynes/Minternet/releases/download/v0.3.0-build.{n}-g12345678/SHA256SUMS.txt")}
            ]
        });
        let mut invalid=make(999);
        invalid["assets"][1]["browser_download_url"]=json!("https://github.com/marcusdhaynes/Minternet/releases/download/wrong-tag/SHA256SUMS.txt");
        assert!(!installable(&invalid));
        let candidates=vec![make(101),make(104),make(102),invalid];
        let highest=newest_installable(&candidates).unwrap();
        assert_eq!(highest["tag_name"],"v0.3.0-build.104-g12345678");
    }
    #[test] fn checksum_exact_match(){
        assert_eq!(expected_hash(&format!("{}  Minternet.exe", "a".repeat(64)),"Minternet.exe").unwrap(),"a".repeat(64));
        assert!(expected_hash(&format!("{}  other.exe","b".repeat(64)),"Minternet.exe").is_err());
    }
    #[test] fn refuse_release_without_signed_off_assets(){
        let fake=json!({"tag_name":"v9.0.0","assets":[]});
        assert!(latest_asset(&fake).is_err());
    }
}
