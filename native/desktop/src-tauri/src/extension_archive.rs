//! Recursively import WebExtensions from a user-selected ZIP, XPI, MEXT or CRX3.
//! Runs only in the trusted native extension dialog, never in website JavaScript.
//! A universal bundle may contain folders, nested archives and several browser
//! builds. Select the best compatible variant of each extension for WebView2.
//! No extension is installed until the complete archive passes safety checks.
use std::{
    collections::{BTreeMap,HashSet},
    fs, io::{Read,Cursor}, path::{Path,PathBuf,Component},
};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use tauri::AppHandle;
use zip::ZipArchive;

const MAX_INPUT:u64=64*1024*1024;
const MAX_ENTRY:u64=32*1024*1024;
const MAX_EXPANDED:u64=160*1024*1024;
const MAX_ENTRIES:usize=6000;
const MAX_ARCHIVES:usize=128;
const MAX_DEPTH:usize=8;
const MAX_MANIFEST:usize=1024*1024;
const MAX_CANDIDATES:usize=128;

struct Candidate {
    name:String,
    version:String,
    priority:u8,
    path:String,
    files:BTreeMap<String,Vec<u8>>,
    verified_chromium_id:Option<String>,
}
#[derive(Default)]
struct Scan {
    expanded:u64,
    entries:usize,
    archives:usize,
    found:usize,
    candidates:Vec<Candidate>,
    skipped:Vec<String>,
}
fn safe_relative(path:&str)->Result<(),String>{
    if path.is_empty()||path.len()>2048||path.contains(':')||
       path.contains('\\')||path.starts_with('/')||path.contains('\0') {
        return Err("Archive contains an unsafe path".into());
    }
    if path.split('/').any(|part|part.is_empty()||part=="."||part==".."){
        return Err("Archive contains an ambiguous or traversal path".into());
    }
    let p=Path::new(path);
    let mut count=0usize;
    for part in p.components(){
        if !matches!(part,Component::Normal(_)){return Err("Archive contains a traversal path".into());}
        count+=1;
        if count>32{return Err("Archive path is too deep".into());}
    }
    if count==0{return Err("Archive has an empty entry path".into());}
    Ok(())
}
fn zip_bytes(bytes:&[u8])->Result<&[u8],String>{
    if bytes.starts_with(b"Cr24"){
        if bytes.len()<12{return Err("Incomplete CRX header".into());}
        let version=u32::from_le_bytes(bytes[4..8].try_into().map_err(|_|"Invalid CRX header")?);
        if version!=3{return Err("Only CRX3 is supported".into());}
        let len=u32::from_le_bytes(bytes[8..12].try_into().map_err(|_|"Invalid CRX header")?) as usize;
        let start=12usize.checked_add(len).ok_or("Invalid CRX header size")?;
        if start>=bytes.len(){return Err("Invalid CRX payload".into());}
        return Ok(&bytes[start..]);
    }
    if bytes.starts_with(b"PK\x03\x04")||bytes.starts_with(b"PK\x05\x06")||
       bytes.starts_with(b"PK\x07\x08") {return Ok(bytes);}
    Err("Selected package is not a ZIP, XPI, MEXT or CRX3 archive".into())
}
fn archive_file(name:&str)->bool{
    let n=name.to_ascii_lowercase();
    [".zip",".xpi",".mext",".crx"].iter().any(|x|n.ends_with(x))
}
fn token_path(name:&str,part:&str)->bool{
    name.split(|c:char|!c.is_ascii_alphanumeric())
        .any(|piece|piece==part)
}
fn rank(source:&str,where_found:&str,manifest:&Value)->Option<u8>{
    // The closest labelled folder/inner archive wins. An OUTER ZIP called
    // "Minternet-bundle.zip" must not cause its Firefox child to be treated
    // as a Minternet extension.
    let lower=where_found.to_ascii_lowercase();
    let variant=lower.split(|c:char|c=='/'||c=='!').collect::<Vec<_>>().into_iter().rev().find_map(|part|{
        if token_path(part,"firefox"){Some("firefox")}
        else if token_path(part,"safari"){Some("safari")}
        else if token_path(part,"minternet"){Some("minternet")}
        else if token_path(part,"chrome")||token_path(part,"chromium"){Some("chrome")}
        else if ["brave","edge","opera","vivaldi"].iter()
            .any(|name|token_path(part,name)){Some("chromium")}
        else{None}
    }).unwrap_or("generic");
    let mv=manifest.get("manifest_version").and_then(Value::as_u64)?;
    if !matches!(mv,2|3){return None;}
    let background=manifest.get("background");
    let gecko_only=manifest.pointer("/browser_specific_settings/gecko").is_some()
        ||manifest.pointer("/applications/gecko").is_some();
    let firefox_background=mv==3 && background
        .and_then(|b|b.get("scripts")).is_some() &&
        background.and_then(|b|b.get("service_worker")).is_none();
    match source {
        "minternet"|"chrome" => {
            if matches!(variant,"firefox"|"safari")||gecko_only||firefox_background{return None;}
            // Minternet currently loads through Windows WebView2 (Chromium).
            Some(match variant {"minternet"=>100,"chrome"=>90,"chromium"=>80,_=>65})
        }
        "firefox" => {
            if matches!(variant,"safari"|"minternet"|"chrome"|"chromium"){return None;}
            Some(if variant=="firefox" {100} else {65})
        }
        _ => None,
    }
}
fn fingerprint(files:&BTreeMap<String,Vec<u8>>)->String{
    let mut hasher=Sha256::new();
    for (name,bytes) in files {
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    format!("{:x}",hasher.finalize())[..24].to_owned()
}
fn consider(scan:&mut Scan,source:&str,where_found:String,
            files:BTreeMap<String,Vec<u8>>,manifest:&Value,verified_chromium_id:Option<String>) {
    scan.found+=1;
    let Some(name)=manifest.get("name").and_then(Value::as_str)
        .map(str::trim).filter(|x|!x.is_empty()&&x.len()<=240)
        else {scan.skipped.push(format!("{where_found}: missing extension name"));return;};
    let Some(version)=manifest.get("version").and_then(Value::as_str)
        .map(str::trim).filter(|x|!x.is_empty()&&x.len()<=60)
        else {scan.skipped.push(format!("{where_found}: missing extension version"));return;};
    let Some(priority)=rank(source,&where_found,manifest) else {
        scan.skipped.push(format!("{where_found}: incompatible browser variant"));
        return;
    };
    let key=name.to_lowercase();
    let candidate=Candidate{name:name.into(),version:version.into(),
        priority,path:where_found,files,verified_chromium_id};
    if let Some(pos)=scan.candidates.iter().position(|c|c.name.to_lowercase()==key){
        let old=&scan.candidates[pos];
        // Favor a Minternet-specific package over generic Chromium; use
        // a deterministic path tie-break for repeatable results.
        if priority>old.priority ||
           (priority==old.priority && candidate.path<old.path){
            scan.candidates[pos]=candidate;
        }
    }else if scan.candidates.len()<MAX_CANDIDATES{
        scan.candidates.push(candidate);
    }else{
        scan.skipped.push("Archive has too many extension manifests".into());
    }
}
fn discover(bytes:&[u8],location:&str,depth:usize,source:&str,
            scan:&mut Scan)->Result<(),String>{
    if depth>MAX_DEPTH{return Err("Too many nested ZIP levels (maximum 8)".into());}
    scan.archives+=1;
    if scan.archives>MAX_ARCHIVES{return Err("Too many nested archives".into());}
    // A CRX archive is not just a ZIP. Verify developer proof before
    // deriving any Chromium identity from it. No native grants follow.
    let verified=if bytes.starts_with(b"Cr24"){
        Some(super::crx_identity::verify(bytes)?)
    }else{None};
    let body=match &verified{Some(crx)=>crx.archive,None=>zip_bytes(bytes)?};
    let mut archive=ZipArchive::new(Cursor::new(body))
        .map_err(|_|format!("Invalid extension archive at {location}"))?;
    scan.entries=scan.entries.checked_add(archive.len()).ok_or("Archive entry count overflow")?;
    if scan.entries>MAX_ENTRIES{return Err("Archive has too many entries".into());}
    let mut files=BTreeMap::<String,Vec<u8>>::new();
    for index in 0..archive.len(){
        let mut entry=archive.by_index(index).map_err(|e|e.to_string())?;
        // ZIP 8 returns a fallible Cow; own the path before mutably reading entry.
        let raw_name=entry.name().map_err(|e|e.to_string())?.trim_end_matches('/').to_owned();
        safe_relative(&raw_name)?;
        if let Some(mode)=entry.unix_mode(){
            if mode&0o170000==0o120000{return Err("Archive symlinks are forbidden".into());}
        }
        if entry.is_dir(){continue;}
        if entry.size()>MAX_ENTRY{return Err("Archive contains an oversized file".into());}
        // Count uncompressed bytes across *all* nested archives, not only a
        // single ZIP. A size forged in the ZIP header cannot evade the read cap.
        scan.expanded=scan.expanded.checked_add(entry.size())
            .ok_or("Archive size overflow")?;
        if scan.expanded>MAX_EXPANDED{return Err("Nested archive expansion exceeds 160 MB".into());}
        let mut payload=Vec::new();
        entry.by_ref().take(MAX_ENTRY+1).read_to_end(&mut payload)
            .map_err(|e|e.to_string())?;
        if payload.len() as u64>MAX_ENTRY{return Err("Archive file exceeds 32 MB".into());}
        if files.insert(raw_name,payload).is_some(){
            return Err("Duplicate path within extension archive".into());
        }
    }
    // Nested archives can live anywhere. Keep their original bytes in case
    // they are resources of a root extension; recurse only on archive names.
    for (name,data) in &files{
        if !archive_file(name){continue;}
        if zip_bytes(data).is_err(){
            scan.skipped.push(format!("{location}/{name}: invalid nested archive"));
            continue;
        }
        discover(data,&format!("{location}/{name}!"),depth+1,source,scan)?;
    }
    let manifests=files.keys().filter(|p|p.as_str()=="manifest.json"||p.ends_with("/manifest.json"))
        .cloned().collect::<Vec<_>>();
    for path in manifests{
        let Some(data)=files.get(&path) else{continue;};
        if data.len()>MAX_MANIFEST{
            scan.skipped.push(format!("{location}/{path}: oversized manifest"));continue;
        }
        let Ok(mut manifest)=serde_json::from_slice::<Value>(data) else{
            scan.skipped.push(format!("{location}/{path}: invalid manifest JSON"));continue;
        };
        let root=path.strip_suffix("manifest.json").unwrap_or("");
        let mut resources=BTreeMap::new();
        for (name,bytes) in &files {
            if let Some(relative)=name.strip_prefix(root){
                if !relative.is_empty(){resources.insert(relative.to_owned(),bytes.clone());}
            }
        }
        if let Some(crx)=&verified{
            // The developer proof binds the CRX's root extension only.
            // Do not lend that identity to embedded manifests or resources.
            if !root.is_empty(){continue;}
            if let Some(key)=manifest.get("key"){
                if key.as_str()!=Some(crx.manifest_key.as_str()){
                    return Err("CRX manifest key differs from verified developer key".into());
                }
            }else{
                let Some(object)=manifest.as_object_mut() else{return Err("Invalid CRX manifest".into());};
                object.insert("key".into(),Value::String(crx.manifest_key.clone()));
                resources.insert("manifest.json".into(),serde_json::to_vec(&manifest)
                    .map_err(|_|"Cannot encode verified CRX manifest")?);
            }
        }
        consider(scan,source,format!("{location}/{path}"),resources,&manifest,
            verified.as_ref().map(|crx|crx.chromium_id.clone()));
    }
    Ok(())
}
fn installed_names(active:&Path)->HashSet<String>{
    let mut names=HashSet::new();
    let Some(parent)=active.parent() else{return names;};
    for folder in ["installed","disabled","workspace-installed","workspace-disabled"]{
        let Ok(entries)=fs::read_dir(parent.join(folder)) else{continue;};
        for entry in entries.flatten(){
            if !entry.file_type().map(|t|t.is_dir()&&!t.is_symlink()).unwrap_or(false){continue;}
            if let Ok(bytes)=fs::read(entry.path().join("manifest.json")){
                if let Ok(manifest)=serde_json::from_slice::<Value>(&bytes){
                    if let Some(name)=manifest.get("name").and_then(Value::as_str){
                        names.insert(name.to_lowercase());
                    }
                }
            }
        }
    }
    names
}
fn install(active:&Path,source:&str,candidate:&Candidate,workspace:bool)->Result<Value,String>{
    let id=fingerprint(&candidate.files);
    let folder=format!("{source}-{id}");
    let destination=active.join(&folder);
    let disabled=active.parent().ok_or("Invalid extensions directory")?.join(if workspace{"workspace-disabled"}else{"disabled"});
    if destination.exists()||disabled.join(&folder).exists(){
        return Err("Already imported".into());
    }
    let staging_root=active.parent().ok_or("Invalid extensions directory")?.join("staging");
    fs::create_dir_all(&staging_root).map_err(|e|e.to_string())?;
    let staging=staging_root.join(format!(".import-{folder}"));
    fs::create_dir(&staging).map_err(|e|format!("Cannot stage extension: {e}"))?;
    let result=(||->Result<Value,String>{
        for (name,bytes) in &candidate.files{
            safe_relative(name)?;
            let target=staging.join(name);
            if let Some(parent)=target.parent(){fs::create_dir_all(parent).map_err(|e|e.to_string())?;}
            fs::write(target,bytes).map_err(|e|e.to_string())?;
        }
        if !staging.join("manifest.json").is_file(){
            return Err("Extension manifest was not extracted".into());
        }
        fs::rename(&staging,&destination).map_err(|e|e.to_string())?;
        Ok(json!({"id":id,"source":source,"name":candidate.name,
            "version":candidate.version,"enabled":true,"restartRequired":!workspace,
            "nativeWorkspace":workspace,"nativeMediaServer":false,"packagePath":candidate.path,
            "verifiedChromiumId":candidate.verified_chromium_id}))
    })();
    if result.is_err(){let _=fs::remove_dir_all(&staging);}
    result
}

fn workspace_marker(candidate:&Candidate)->bool{
    candidate.files.get("manifest.json").and_then(|b|serde_json::from_slice::<Value>(b).ok())
        .and_then(|m|m.pointer("/minternet/nativeCompanion/workspace").and_then(Value::as_bool))==Some(true)
}
// Workspace-only packages are intentionally not WebExtensions. The exact
// format is a single .mext ZIP containing no scripts/renderer permissions and
// one SHA-256 bound native executable. Native consent and hash checks still
// happen in the existing companion broker, never because of this marker.
fn verify_workspace_shape(candidate:&Candidate,source:&str,filename:&str,scan:&Scan)->Result<(),String>{
    if source!="minternet"||!filename.ends_with(".mext")||candidate.path!=format!("{filename}/manifest.json")
        ||scan.archives!=1||scan.candidates.len()!=1||candidate.verified_chromium_id.is_some(){
        return Err("Workspace-only launcher must be one direct Minternet .mext archive".into());
    }
    let m:Value=serde_json::from_slice(candidate.files.get("manifest.json").ok_or("Missing workspace manifest")?)
        .map_err(|_|"Invalid workspace manifest")?;
    let manifest=m.as_object().ok_or("Invalid workspace manifest")?;
    if manifest.keys().any(|k|!matches!(k.as_str(),"manifest_version"|"name"|"version"|"description"|"permissions"|"minternet"))
        ||m.get("manifest_version").and_then(Value::as_u64)!=Some(3)
        ||!m.get("permissions").and_then(Value::as_array).is_some_and(Vec::is_empty){
        return Err("Workspace-only launcher cannot contain browser permissions or scripts".into());
    }
    let min=m.get("minternet").and_then(Value::as_object).ok_or("Missing workspace configuration")?;
    if min.len()!=1{return Err("Unexpected workspace configuration".into());}
    let spec=m.pointer("/minternet/nativeCompanion").and_then(Value::as_object).ok_or("Missing native workspace descriptor")?;
    if spec.len()!=6||spec.keys().any(|k|!matches!(k.as_str(),"file"|"sha256"|"workspace"|"webScope"|"presenceEvent"|"linkEvent")){
        return Err("Invalid native workspace descriptor".into());
    }
    let file=spec.get("file").and_then(Value::as_str).ok_or("Missing workspace launcher")?;
    safe_relative(file)?;
    if !file.starts_with("native/")||!file.ends_with(".exe")||file.split('/').count()!=2||candidate.files.len()!=2{
        return Err("Workspace-only package requires exactly one native EXE and manifest".into());
    }
    let exe=candidate.files.get(file).ok_or("Missing native workspace executable")?;
    let digest=format!("{:x}",Sha256::digest(exe));
    if !exe.starts_with(b"MZ")||exe.len()<100_000||exe.len()>32*1024*1024
        ||spec.get("sha256").and_then(Value::as_str)!=Some(digest.as_str()){
        return Err("Native workspace executable checksum mismatch".into());
    }
    // Retain existing descriptor rules, despite workspace hosts never
    // dispatching web/presence events.
    let scope=tauri::Url::parse(spec.get("webScope").and_then(Value::as_str).ok_or("Missing scope")?).map_err(|_|"Invalid scope")?;
    if scope.scheme()!="https"||scope.host_str().is_none()||!scope.username().is_empty()||scope.password().is_some()||scope.query().is_some()||scope.fragment().is_some()||!scope.path().ends_with('/'){
        return Err("Invalid secure workspace descriptor scope".into());
    }
    for key in ["presenceEvent","linkEvent"]{
        let value=spec.get(key).and_then(Value::as_str).ok_or("Missing workspace event")?;
        if value.is_empty()||value.len()>80||!value.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b':'){
            return Err("Invalid workspace descriptor event".into());
        }
    }
    Ok(())
}

pub fn import(app:&AppHandle,source:&str,path:&Path)->Result<Value,String>{
    if !matches!(source,"minternet"|"firefox"|"chrome"){
        return Err("Unknown extension source".into());
    }
    let size=fs::metadata(path).map_err(|e|e.to_string())?.len();
    if size==0||size>MAX_INPUT{return Err("Extension archive must be under 64 MB".into());}
    let file=path.file_name().and_then(|n|n.to_str()).unwrap_or("").to_lowercase();
    if !archive_file(&file){return Err("Select a ZIP, MEXT, XPI or CRX file".into());}
    let bytes=fs::read(path).map_err(|e|e.to_string())?;
    let mut scan=Scan::default();
    // Validate and discover every nested archive before touching installed files.
    discover(&bytes,&file,0,source,&mut scan)?;
    if scan.candidates.is_empty(){
        return Err(format!("No compatible WebExtension found in this archive ({} manifests checked)",scan.found));
    }
    let active=super::extensions::active_dir(app)?;
    for candidate in &scan.candidates{if workspace_marker(candidate){verify_workspace_shape(candidate,source,&file,&scan)?;}}
    let workspace_active=super::extensions::workspace_active_dir(app)?;
    let mut known=installed_names(&active);
    scan.candidates.sort_by(|a,b|a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let mut imported=Vec::new();
    for candidate in &scan.candidates{
        if known.contains(&candidate.name.to_lowercase()){
            scan.skipped.push(format!("{}: already installed; existing extension preserved",candidate.name));
            continue;
        }
        let workspace=workspace_marker(candidate);
        let destination=if workspace{&workspace_active}else{&active};
        fs::create_dir_all(destination).map_err(|e|e.to_string())?;
        match install(destination,source,candidate,workspace){
            Ok(info)=>{known.insert(candidate.name.to_lowercase());imported.push(info);}
            Err(error)=>scan.skipped.push(format!("{}: {error}",candidate.name)),
        }
    }
    Ok(json!({"extensions":imported,"skipped":scan.skipped,
        "manifestsFound":scan.found,"archivesScanned":scan.archives,
        "restartRequired":imported.iter().any(|entry|entry.get("nativeWorkspace").and_then(Value::as_bool)!=Some(true))}))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn validates_portable_paths(){
        assert!(safe_relative("sub/manifest.json").is_ok());
        assert!(safe_relative("../escape.js").is_err());
        assert!(safe_relative("C:/evil.js").is_err());
        assert!(safe_relative("x\\evil.js").is_err());
        assert!(safe_relative("/etc/passwd").is_err());
    }
    fn make_zip(entries:Vec<(&str,Vec<u8>)>)->Vec<u8>{
        use std::io::Write;
        let mut zip=zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name,contents) in entries{
            zip.start_file(name,zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&contents).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn workspace_fixture(extra: Option<(&str,Vec<u8>)>,permission:bool,wrong_hash:bool)->Vec<u8>{
        let mut exe=vec![0u8;100_002];exe[..2].copy_from_slice(b"MZ");
        let hash=if wrong_hash{"0".repeat(64)}else{format!("{:x}",Sha256::digest(&exe))};
        let m=json!({"manifest_version":3,"name":"Optional workspace","version":"1.0",
            "description":"Separate workspace","permissions":if permission{json!(["tabs"])}else{json!([])},
            "minternet":{"nativeCompanion":{"file":"native/launcher.exe","sha256":hash,"workspace":true,
                "webScope":"https://example.test/workspace/","presenceEvent":"workspace-presence","linkEvent":"workspace-link"}}});
        let mut entries=vec![("manifest.json",serde_json::to_vec(&m).unwrap()),("native/launcher.exe",exe)];
        if let Some(extra)=extra{entries.push(extra);}
        make_zip(entries)
    }
    #[test]
    fn verified_workspace_package_is_direct_inert_and_hash_bound(){
        let valid=workspace_fixture(None,false,false);
        let mut scan=Scan::default();discover(&valid,"fixture.mext",0,"minternet",&mut scan).unwrap();
        assert_eq!(scan.candidates.len(),1);assert!(workspace_marker(&scan.candidates[0]));
        assert!(verify_workspace_shape(&scan.candidates[0],"minternet","fixture.mext",&scan).is_ok());
        assert!(verify_workspace_shape(&scan.candidates[0],"chrome","fixture.mext",&scan).is_err());
        assert!(verify_workspace_shape(&scan.candidates[0],"minternet","fixture.zip",&scan).is_err());
        for invalid in [workspace_fixture(Some(("script.js",b"bad".to_vec())),false,false),workspace_fixture(None,true,false),workspace_fixture(None,false,true)]{
            let mut s=Scan::default();discover(&invalid,"fixture.mext",0,"minternet",&mut s).unwrap();
            assert!(verify_workspace_shape(&s.candidates[0],"minternet","fixture.mext",&s).is_err());
        }
        let mut nested=Scan::default();let wrapped=make_zip(vec![("inner.mext",valid)]);
        discover(&wrapped,"fixture.mext",0,"minternet",&mut nested).unwrap();
        assert!(verify_workspace_shape(&nested.candidates[0],"minternet","fixture.mext",&nested).is_err());
    }

    #[test]
    fn recursively_finds_best_variant_and_other_extensions(){
        let first=br#"{"name":"Marmalade Library","version":"0.3","manifest_version":3}"#.to_vec();
        let second=br#"{"name":"Other Tool","version":"1","manifest_version":3}"#.to_vec();
        let inner_minternet=make_zip(vec![
            ("nested/source/manifest.json",first.clone()),
            ("nested/source/content.js",b"self.ready=true;".to_vec())
        ]);
        let inner_chrome=make_zip(vec![("manifest.json",first.clone())]);
        let inner_firefox=make_zip(vec![("manifest.json",first)]);
        let extra=make_zip(vec![("manifest.json",second)]);
        let middle=make_zip(vec![
            ("archives/marmalade-library-minternet.zip",inner_minternet),
            ("archives/marmalade-library-chrome.zip",inner_chrome),
            ("archives/marmalade-library-firefox.zip",inner_firefox),
            ("archives/second-extension.zip",extra)
        ]);
        let outer=make_zip(vec![("deeply/bundled.zip",middle)]);
        let mut scan=Scan::default();
        discover(&outer,"universal.zip",0,"minternet",&mut scan).unwrap();
        assert_eq!(scan.candidates.len(),2);
        let chosen=scan.candidates.iter()
            .find(|candidate|candidate.name=="Marmalade Library").unwrap();
        assert!(chosen.path.contains("minternet.zip"));
        assert!(chosen.files.contains_key("content.js"));
        assert!(chosen.files.contains_key("manifest.json"));
        assert!(!chosen.files.contains_key("nested/source/manifest.json"));
        assert!(scan.found>=4);
    }
    #[test]
    fn signed_identity_survives_nested_crx_import_and_rejects_altered_packages(){
        let manifest=br#"{"name":"Synthetic panel","version":"1","manifest_version":3,"side_panel":{"default_path":"panel.html"}}"#.to_vec();
        let nested=br#"{"name":"Unrelated inside CRX","version":"1","manifest_version":3}"#.to_vec();
        let zip=make_zip(vec![("manifest.json",manifest),("panel.html",b"<!doctype html>".to_vec()),
            ("resources/manifest.json",nested)]);
        let (mut crx,key)=super::super::crx_identity::signed_test_crx(&zip,false,true);
        let outer=make_zip(vec![("vendor-extension.crx",crx.clone())]);
        let mut scan=Scan::default();
        discover(&outer,"download.zip",0,"minternet",&mut scan).unwrap();
        assert_eq!(scan.candidates.len(),1);
        let installed:Value=serde_json::from_slice(&scan.candidates[0].files["manifest.json"]).unwrap();
        assert_eq!(installed["key"],key);
        assert_eq!(scan.candidates[0].verified_chromium_id.as_deref(),
            Some(super::super::crx_identity::verify(&crx).unwrap().chromium_id.as_str()));
        assert_eq!(installed["side_panel"]["default_path"],"panel.html");
        assert!(installed.get("permissions").is_none());
        *crx.last_mut().unwrap()^=1;
        let outer=make_zip(vec![("vendor-extension.crx",crx)]);
        assert!(discover(&outer,"download.zip",0,"minternet",&mut Scan::default()).is_err());
    }
    #[test]
    fn signed_payload_cannot_claim_a_different_manifest_key(){
        let manifest=br#"{"name":"Synthetic panel","version":"1","manifest_version":3,"key":"another-key"}"#.to_vec();
        let zip=make_zip(vec![("manifest.json",manifest)]);
        let (crx,_)=super::super::crx_identity::signed_test_crx(&zip,false,true);
        assert!(discover(&crx,"vendor.crx",0,"chrome",&mut Scan::default()).is_err());
    }
    #[test]
    fn export_verified_identity_fixture_for_disposable_windows_ci(){
        let Some(root)=std::env::var_os("MINTERNET_CRX_IDENTITY_FIXTURE_DIR") else{return;};
        assert_eq!(std::env::var("RUNNER_ENVIRONMENT").as_deref(),Ok("github-hosted"));
        let root=PathBuf::from(root);
        let runner=PathBuf::from(std::env::var_os("RUNNER_TEMP").unwrap()).canonicalize().unwrap();
        assert!(root.is_absolute()&&!root.exists());
        assert_eq!(root.parent().unwrap().canonicalize().unwrap(),runner);
        fs::create_dir(&root).unwrap();
        let active=root.join("installed");fs::create_dir(&active).unwrap();
        let manifest=br#"{"name":"Synthetic signed identity proof","version":"1.0","manifest_version":3,"side_panel":{"default_path":"panel.html"},"permissions":["sidePanel","storage","tabs"]}"#.to_vec();
        let panel=br#"<!doctype html><title>Identity proof</title><button id="open" style="width:220px;height:65px;margin:16px">Open synthetic panel</button><script src="probe.js"></script>"#;
        let probe=br#"
(async () => {
const report = {ready: false};
window.probeReport = report;
async function attempt(fn) {
  try { return {ok: true, value: await Promise.race([Promise.resolve(fn()), new Promise((_,reject) => setTimeout(() => reject(new Error("API timed out")), 1800))])}; }
  catch(e) { return {ok: false, error: String(e?.message ?? e)}; }
}
report.tabs = await attempt(async () => (await chrome.tabs.query({})).map(t => ({id:t.id, windowId:t.windowId})));
report.windows = await attempt(async () => (await chrome.windows.getAll()).map(w => ({id:w.id})));
report.contextsBefore = await attempt(async () => (await chrome.runtime.getContexts({})).map(c => ({type:c.contextType, tabId:c.tabId, windowId:c.windowId})));
report.options = await attempt(() => chrome.sidePanel.getOptions({}));
document.getElementById('open').addEventListener('click', async event => {
  report.realClick = event.isTrusted && navigator.userActivation.isActive;
  if (!report.realClick) return;
  const windowId = report.windows.ok && report.windows.value.length ? report.windows.value[0].id : -2;
  report.open = await attempt(() => chrome.sidePanel.open({windowId}));
  await new Promise(resolve => setTimeout(resolve, 500));
  report.contextsAfter = await attempt(async () => (await chrome.runtime.getContexts({contextTypes:['SIDE_PANEL']})).map(c => ({type:c.contextType, tabId:c.tabId, windowId:c.windowId})));
  report.finished = true;
});
report.ready = true;
})();
"#;
        let zip=make_zip(vec![("manifest.json",manifest),("panel.html",panel.to_vec()),("probe.js",probe.to_vec())]);
        let (crx,_)=super::super::crx_identity::signed_test_crx(&zip,false,true);
        let mut scan=Scan::default();
        discover(&crx,"identity-fixture.crx",0,"chrome",&mut scan).unwrap();
        assert_eq!(scan.candidates.len(),1);
        let result=install(&active,"chrome",&scan.candidates[0],false).unwrap();
        let path=active.join(format!("chrome-{}",result["id"].as_str().unwrap()));
        fs::write(root.join("fixture.json"),serde_json::to_vec(&json!({
            "directory":path,"id":result["verifiedChromiumId"]
        })).unwrap()).unwrap();
    }
    #[test]
    fn detects_unsafe_nested_archives_before_installing(){
        let inner=make_zip(vec![("../unsafe/manifest.json",b"{}".to_vec())]);
        let outer=make_zip(vec![("child.zip",inner)]);
        let mut scan=Scan::default();
        assert!(discover(&outer,"bundle.zip",0,"minternet",&mut scan).is_err());
    }
    #[test]
    fn prefers_minternet_over_other_browser_variants(){
        let manifest=json!({"name":"Example","version":"1","manifest_version":3});
        assert!(rank("minternet","bundle/firefox/example.zip",&manifest).is_none());
        assert!(rank("minternet","bundle/safari/example.zip",&manifest).is_none());
        assert!(rank("minternet","bundle/minternet/example.zip",&manifest)>
                rank("minternet","bundle/chrome/example.zip",&manifest));
        assert!(rank("minternet","Minternet-bundle.zip/chrome/example.zip",&manifest)<
                rank("minternet","Minternet-bundle.zip/minternet/example.zip",&manifest));
        assert!(rank("minternet","Minternet-bundle.zip/firefox/example.zip",&manifest).is_none());
    }
}
