//! Bounded local, ordinary-session recovery choices. These are never used
//! automatically as live tabs. Only an explicit trusted-chrome recovery
//! command can merge a historical snapshot into the current browser.
use super::*;
use sha2::{Digest,Sha256};
use std::{fs,io::{Read,Write},path::{Path,PathBuf},time::{SystemTime,UNIX_EPOCH}};

const MAX_SESSIONS:usize=10;
const MAX_BYTES:usize=8_000_000;
const MAX_INPUT:usize=16_000_000;
const MAX_TABS:usize=10_000;
const MAX_GROUPS:usize=40;
const ARCHIVE_NAME:&str="browser-session.recovery.v1.json";
static ARCHIVE_LOCK:Mutex<()>=Mutex::new(());

#[derive(Clone,Serialize,Deserialize)]
struct Entry {
    id:String,
    at:u64,
    reason:String,
    session:Value,
}
#[derive(Serialize,Deserialize)]
struct Archive {
    version:u32,
    generation:u64,
    migrated:bool,
    entries:Vec<Entry>,
}
impl Default for Archive{
    fn default()->Self{Self{version:1,generation:0,migrated:false,entries:Vec::new()}}
}
pub(super) fn now_ms()->u64{
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().min(u64::MAX as u128) as u64
}
fn modified_ms(path:&Path)->u64{
    fs::symlink_metadata(path).ok().and_then(|m|m.modified().ok()).and_then(|t|t.duration_since(UNIX_EPOCH).ok())
        .map(|v|v.as_millis().min(u64::MAX as u128) as u64).unwrap_or(0)
}
fn valid_id(s:&str)->bool{s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())}
fn hash(value:&[u8])->String{format!("{:x}",Sha256::digest(value))}
fn short_id(value:&str)->String{hash(value.as_bytes())[..32].to_owned()}
fn allowed_reason(s:&str)->&'static str{
    match s{
        "closed"=>"closed","backup"=>"backup","update"=>"update",
        "recovered-window"=>"recovered-window","before-restore"=>"before-restore",
        _=>"previous",
    }
}
fn safe_read(path:&Path,max:usize)->Option<Vec<u8>>{
    // Do not follow symbolic links, directory junctions presented as links,
    // arbitrary user paths, or read an unbounded file into memory.
    let meta=fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file()||meta.len()>max as u64{return None;}
    let mut bytes=Vec::with_capacity(meta.len() as usize);
    fs::File::open(path).ok()?.take((max+1) as u64).read_to_end(&mut bytes).ok()?;
    if bytes.len()>max{return None;}
    Some(bytes)
}
fn load_session(path:&Path)->Option<Value>{
    let data:Value=serde_json::from_slice(&safe_read(path,MAX_INPUT)?).ok()?;
    if data["version"].as_u64()!=Some(1)||!data["tabs"].is_array(){return None;}
    Some(data)
}
// No history stack, raw auth/cookie state, renderer ID, title, secret group,
// private/Tor tab or credential-bearing URL enters this archive. Legacy
// records without a stable ID receive a deterministic, local surrogate.
fn sanitize(raw:&Value)->Option<Value>{
    if raw["version"].as_u64()!=Some(1){return None;}
    let input=raw["tabs"].as_array()?;
    let mut tabs=Vec::new();let mut seen=HashSet::new();let mut active=None;
    for (index,t) in input.iter().take(MAX_TABS).enumerate(){
        if ["private","tor","secretTab","secretPending","secret"]
            .iter().any(|k|t[*k].as_bool()==Some(true))||t["secretId"].as_str().is_some(){continue;}
        let Some(url)=t["url"].as_str().filter(|u|session_undo::safe_url(u))else{continue};
        let sync=t["syncId"].as_str().filter(|s|valid_id(s)).map(str::to_ascii_lowercase)
            .unwrap_or_else(||short_id(&format!("minternet-legacy-recovery-v1:{index}:{url}")));
        if !seen.insert(sync.clone()){continue;}
        if raw["active"].as_u64()==Some(index as u64){active=Some(tabs.len());}
        tabs.push(json!({"syncId":sync,"url":url,"pinned":t["pinned"].as_bool()==Some(true)}));
    }
    // Empty sessions do not crowd out ten useful historical choices.
    if tabs.is_empty(){return None;}
    let active=active.or_else(||tabs.iter().rposition(|t|t["url"]!=HOME)).or_else(||tabs.len().checked_sub(1));
    let eligible=tabs.iter().filter_map(|t|Some((t["syncId"].as_str()?.to_owned(),t["pinned"].as_bool().unwrap_or(false)))).collect();
    let raw_groups=session_persistence::sanitize_groups(&raw["groupSession"],&eligible);
    let tab_state=raw_groups["tabState"].as_array().cloned().unwrap_or_default();
    let used=tab_state.iter().filter_map(|t|t["groupId"].as_str()).collect::<HashSet<_>>();
    // Exclude labels from groups with no accepted ordinary tabs.
    let groups=raw_groups["groups"].as_array().into_iter().flatten()
        .filter(|g|g["id"].as_str().is_some_and(|id|used.contains(id))).cloned().collect::<Vec<_>>();
    // An empty default landing tab is not a historical browsing session.
    // Multiple, pinned, or deliberately grouped blank tabs are meaningful.
    if tabs.len()==1&&tabs[0]["url"]==HOME&&tabs[0]["pinned"]==false&&groups.is_empty(){return None;}
    Some(json!({"version":1,"active":active,"tabs":tabs,"groupSession":{"version":3,"groups":groups,"tabState":tab_state}}))
}
fn identity(session:&Value)->String{
    // Merely selecting a different tab doesn't consume another of ten
    // recovery choices. Keep the newest active tab for identical layouts.
    let canonical=json!({"tabs":session["tabs"],"groups":session["groupSession"]});
    hash(&serde_json::to_vec(&canonical).unwrap_or_default())
}
fn archived_entry(raw:&Value,at:u64,reason:&str)->Option<Entry>{
    let session=sanitize(raw)?;
    let id=identity(&session);
    let entry=Entry{id,at,reason:allowed_reason(reason).into(),session};
    if serde_json::to_vec(&entry).ok()?.len()>MAX_BYTES/2{return None;}
    Some(entry)
}
fn validate_archive(path:&Path)->Option<Archive>{
    let mut arc:Archive=serde_json::from_slice(&safe_read(path,MAX_BYTES)?).ok()?;
    if arc.version!=1||arc.entries.len()>MAX_SESSIONS{return None;}
    let mut ids=HashSet::new();
    for entry in &mut arc.entries{
        let safe=archived_entry(&entry.session,entry.at,&entry.reason)?;
        if safe.id!=entry.id||!ids.insert(entry.id.clone()){return None;}
        *entry=safe;
    }
    arc.entries.sort_by(|a,b|b.at.cmp(&a.at));
    Some(arc)
}
fn load_archive(dir:&Path)->Result<Archive,String>{
    let file=dir.join(ARCHIVE_NAME);let backup=file.with_extension("bak");
    match (validate_archive(&file),validate_archive(&backup)){
        (Some(a),Some(b))=>Ok(if a.generation>=b.generation{a}else{b}),
        (Some(a),None)|(None,Some(a))=>Ok(a),
        (None,None) if !file.exists()&&!backup.exists()=>Ok(Archive::default()),
        _=>Err("Previous session recovery archive is unreadable; existing files retained".into()),
    }
}
fn atomic_write(path:&Path,bytes:&[u8])->Result<(),String>{
    let dir=path.parent().ok_or("Recovery directory unavailable")?;
    fs::create_dir_all(dir).map_err(|e|e.to_string())?;
    if let Ok(meta)=fs::symlink_metadata(path){if !meta.file_type().is_file(){return Err("Recovery path is not an ordinary app file".into());}}
    let staging=dir.join(format!("browser-session.recovery.{}.writing",new_sync_id()));
    let result=(||{
        let mut file=fs::OpenOptions::new().write(true).create_new(true).open(&staging).map_err(|e|e.to_string())?;
        file.write_all(bytes).and_then(|_|file.sync_all()).map_err(|e|e.to_string())?;
        drop(file);
        fs::rename(&staging,path).map_err(|e|e.to_string())?;
        #[cfg(unix)]
        if let Ok(parent)=fs::File::open(dir){let _=parent.sync_all();}
        Ok(())
    })();
    if result.is_err(){let _=fs::remove_file(staging);}
    result
}
fn insert(archive:&mut Archive,entry:Entry)->bool{
    if let Some(index)=archive.entries.iter().position(|r|r.id==entry.id){
        if archive.entries[index].at>entry.at{return false;}
        if archive.entries[index].at==entry.at&&archive.entries[index].session==entry.session{return false;}
        archive.entries.remove(index);
    }
    archive.entries.insert(0,entry);
    // Stable sorting retains the insertion order when events share a
    // millisecond. Date ordering keeps an imported older backup older.
    archive.entries.sort_by(|a,b|b.at.cmp(&a.at));
    archive.entries.truncate(MAX_SESSIONS);
    while serde_json::to_vec(archive).map(|v|v.len()>MAX_BYTES).unwrap_or(true)&&archive.entries.len()>1{
        archive.entries.pop();
    }
    true
}
fn save_archive(dir:&Path,mut archive:Archive)->Result<(),String>{
    let file=dir.join(ARCHIVE_NAME);
    {
        let old=load_archive(dir)?;
        if old.generation>0{
            let bytes=serde_json::to_vec(&old).map_err(|e|e.to_string())?;
            atomic_write(&file.with_extension("bak"),&bytes)?;
        }
        archive.generation=old.generation.saturating_add(1);
    }
    let bytes=serde_json::to_vec(&archive).map_err(|e|e.to_string())?;
    if bytes.len()>MAX_BYTES{return Err("Recovery archive size limit reached".into());}
    atomic_write(&file,&bytes)
}
pub(super) fn record(dir:&Path,raw:&Value,reason:&str,at:u64)->Result<(),String>{
    let Some(session)=sanitize(raw)else{return Ok(())};
    let entry=archived_entry(&session,at,reason).ok_or("Session is too large for a recovery snapshot")?;
    let _guard=ARCHIVE_LOCK.lock().map_err(|_|"Recovery archive busy".to_string())?;
    let mut archive=load_archive(dir)?;
    if insert(&mut archive,entry){save_archive(dir,archive)?;}
    Ok(())
}
fn valid_update_backup(name:&str)->bool{
    name.strip_prefix("browser-session.update-generation-")
        .and_then(|s|s.strip_suffix(".json"))
        .is_some_and(|s|!s.is_empty()&&s.len()<=20&&s.bytes().all(|b|b.is_ascii_digit()))
}
pub(super) fn import_boundaries(primary_path:&Path,primary:Option<&Value>,recovered:&[(PathBuf,Value)])->Result<(),String>{
    let dir=primary_path.parent().ok_or("Recovery profile directory unavailable")?;
    let _guard=ARCHIVE_LOCK.lock().map_err(|_|"Recovery archive busy".to_string())?;
    let mut archive=load_archive(dir)?;let mut changed=false;
    if !archive.migrated{
        // Only exact app-owned backup paths, and exact generation-clock
        // names; no arbitrary external path, symlink, or web content.
        let mut paths=session_candidate_paths(primary_path);
        if let Ok(files)=fs::read_dir(dir){
            let mut candidates=files.flatten().filter_map(|f|{
                let n=f.file_name();let n=n.to_str()?;
                if valid_update_backup(n){Some((modified_ms(&f.path()),f.path()))}else{None}
            }).collect::<Vec<_>>();
            candidates.sort_by(|a,b|b.0.cmp(&a.0));
            paths.extend(candidates.into_iter().take(MAX_SESSIONS).map(|(_,p)|p));
        }
        // The native recovery routine already verified these are closed or
        // dead app-owned sidecars. Offer historical variants explicitly;
        // never turn them into additional current tabs in this module.
        for (path,_) in recovered{paths.extend(session_candidate_paths(path));}
        let mut paths=paths.into_iter().map(|p|(modified_ms(&p),p)).filter(|(at,_)|*at>0).collect::<Vec<_>>();
        paths.sort_by(|a,b|b.0.cmp(&a.0));
        for (at,path) in paths.into_iter().take(24){
            if let Some(raw)=load_session(&path){
                if let Some(entry)=archived_entry(&raw,at,"backup"){insert(&mut archive,entry);}
            }
        }
        archive.migrated=true;changed=true;
    }
    if let Some(raw)=primary{
        // The existing native restore routine may have accepted a legacy
        // candidate; independently require a matching regular app-owned
        // file before copying it into the new archive.
        if let Some(local)=session_candidate_paths(primary_path).into_iter().find(|p|load_session(p).as_ref()==Some(raw)){
            if let Some(entry)=archived_entry(raw,modified_ms(&local).max(1),"previous"){changed|=insert(&mut archive,entry);}
        }
    }
    for (path,raw) in recovered{
        if let Some(local)=session_candidate_paths(path).into_iter().find(|p|load_session(p).as_ref()==Some(raw)){
            if let Some(entry)=archived_entry(raw,modified_ms(&local).max(1),"recovered-window"){changed|=insert(&mut archive,entry);}
        }
    }
    if changed{save_archive(dir,archive)?;}
    Ok(())
}
pub(super) fn list(dir:&Path)->Result<Value,String>{
    let _guard=ARCHIVE_LOCK.lock().map_err(|_|"Recovery archive busy".to_string())?;
    let archive=load_archive(dir)?;
    // Deliberately return only dates/counts/opaque IDs, never raw tabs or
    // website titles from past sessions.
    Ok(json!(archive.entries.into_iter().map(|r|json!({"id":r.id,"at":r.at,
        "reason":r.reason,"tabs":r.session["tabs"].as_array().map(Vec::len).unwrap_or(0),
        "groups":r.session["groupSession"]["groups"].as_array().map(Vec::len).unwrap_or(0)
    })).collect::<Vec<_>>()))
}
// An explicitly selected recovery may proceed when the current native
// checkpoint is unreadable, but never delete/truncate the original files.
// Rename only the fixed, app-owned candidate paths into immutable siblings;
// if any rename fails, restore every already-moved candidate.
pub(super) fn preserve_unreadable(path:&Path)->Result<(),String>{
    let parent=path.parent().ok_or("Recovery profile directory unavailable")?;
    let nonce=new_sync_id();let mut moved:Vec<(PathBuf,PathBuf)>=Vec::new();
    for (index,old) in session_candidate_paths(path).into_iter().enumerate(){
        match fs::symlink_metadata(&old){
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>continue,
            Ok(meta) if meta.file_type().is_file()=>{},
            _=>{
                for (prior,saved) in moved.iter().rev(){let _=fs::rename(saved,prior);}
                return Err("Unreadable checkpoint is not an ordinary app file; originals retained".into());
            }
        }
        let saved=parent.join(format!("browser-session.unreadable-{nonce}-{index}.preserved"));
        if saved.exists()||fs::rename(&old,&saved).is_err(){
            for (prior,backup) in moved.iter().rev(){let _=fs::rename(backup,prior);}
            return Err("Could not preserve unreadable checkpoint; recovery not started".into());
        }
        moved.push((old,saved));
    }
    Ok(())
}
pub(super) fn lookup(dir:&Path,id:&str)->Result<Value,String>{
    if id.len()!=64||!id.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Invalid recovery choice".into());}
    let _guard=ARCHIVE_LOCK.lock().map_err(|_|"Recovery archive busy".to_string())?;
    load_archive(dir)?.entries.into_iter().find(|e|e.id==id).map(|e|e.session)
        .ok_or("That previous session is no longer in the ten saved choices".into())
}
pub(super) struct MergePlan {
    pub tabs:Vec<Value>,
    pub groups:Value,
    pub active:Option<String>,
}
pub(super) fn plan_merge(current:&Value,snapshot:&Value,all_ids:&HashSet<String>)->Result<MergePlan,String>{
    let saved=sanitize(snapshot).ok_or("Recovery snapshot has no eligible ordinary tabs")?;
    let sid=identity(&saved);
    let mut used=all_ids.clone();
    let current_tabs=current["tabs"].as_array().cloned().unwrap_or_default();
    let existing=current_tabs.iter().filter_map(|t|Some((t["syncId"].as_str()?.to_ascii_lowercase(),t["url"].as_str()?.to_owned()))).collect::<HashMap<_,_>>();
    let mut additions=Vec::new();let mut recovered=HashMap::<String,String>::new();let mut selected=None;
    for (index,t) in saved["tabs"].as_array().into_iter().flatten().enumerate(){
        let source=t["syncId"].as_str().ok_or("Recovery tab identity missing")?;
        let url=t["url"].as_str().ok_or("Recovery tab URL missing")?;
        if existing.get(source).is_some_and(|u|u==url){continue;}
        let mut next=source.to_owned();
        if used.contains(&next){
            // Same tab has a newer live address: add the historical page as
            // a separate stable copy. Re-selecting this snapshot doesn't
            // duplicate the same already recovered page.
            let mut i=0u32;
            loop{
                next=short_id(&format!("minternet-recovered-copy-v1:{sid}:{source}:{url}:{i}"));
                if existing.get(&next).is_some_and(|u|u==url){break;}
                if !used.contains(&next){break;}
                i=i.saturating_add(1);
                if i>100{return Err("Recovery identity collision".into());}
            }
            if existing.get(&next).is_some_and(|u|u==url){continue;}
        }
        used.insert(next.clone());recovered.insert(source.to_owned(),next.clone());
        if saved["active"].as_u64()==Some(index as u64){selected=Some(next.clone());}
        additions.push(json!({"syncId":next,"url":url,"pinned":t["pinned"].as_bool()==Some(true)}));
    }
    if current_tabs.len()+additions.len()>MAX_TABS{return Err("Recovery would exceed the ordinary tab capacity".into());}
    let mut groups=current["groupSession"]["groups"].as_array().cloned().unwrap_or_default();
    let mut tab_state=current["groupSession"]["tabState"].as_array().cloned().unwrap_or_default();
    let mut remap=HashMap::new();
    let needed=saved["groupSession"]["tabState"].as_array().into_iter().flatten()
        .filter(|r|r["syncId"].as_str().is_some_and(|id|recovered.contains_key(id)))
        .filter_map(|r|r["groupId"].as_str()).collect::<HashSet<_>>();
    for group in saved["groupSession"]["groups"].as_array().into_iter().flatten(){
        let Some(id)=group["id"].as_str().filter(|id|needed.contains(*id))else{continue};
        let mut group=group.clone();let mut next=id.to_owned();
        if let Some(current_group)=groups.iter().find(|g|g["id"]==id){
            if current_group==&group{
                remap.insert(id.to_owned(),next);continue;
            }
            // Current group's name/color/collapse status is not changed.
            // Preserve the archived conflicting variant as its own group.
            next=format!("recovered-{}",short_id(&format!("{sid}:{id}")));
            group["id"]=json!(next);
        }
        if let Some(already)=groups.iter().find(|g|g["id"].as_str()==Some(next.as_str())){
            if already!=&group{return Err("Recovered group identity collision".into());}
        }else{
            if groups.len()>=MAX_GROUPS{return Err("Recovery needs more group slots; existing tabs and groups unchanged".into());}
            groups.push(group);
        }
        remap.insert(id.to_owned(),next);
    }
    let mut assigned=HashSet::new();
    for r in saved["groupSession"]["tabState"].as_array().into_iter().flatten(){
        if let Some(id)=r["syncId"].as_str().and_then(|s|recovered.get(s)){
            assigned.insert(id.clone());
            tab_state.push(json!({"syncId":id,"groupId":r["groupId"].as_str().and_then(|g|remap.get(g))}));
        }
    }
    for t in &additions{
        if let Some(id)=t["syncId"].as_str().filter(|id|!assigned.contains(*id)){tab_state.push(json!({"syncId":id,"groupId":null}));}
    }
    let eligible=current_tabs.iter().chain(additions.iter()).filter_map(|t|Some((t["syncId"].as_str()?.to_ascii_lowercase(),t["pinned"].as_bool().unwrap_or(false)))).collect();
    let groups=session_persistence::sanitize_groups(&json!({"version":3,"groups":groups,"tabState":tab_state}),&eligible);
    Ok(MergePlan{tabs:additions,groups,active:selected})
}
#[cfg(test)]
mod tests{
 use super::*;
 fn tab(id:u32,url:&str,pinned:bool)->Value{json!({"syncId":format!("{id:032x}"),"url":url,"pinned":pinned})}
 fn session(tabs:Vec<Value>,group:Value)->Value{json!({"version":1,"tabs":tabs,"active":0,"groupSession":group})}
 fn group(id:&str,name:&str,ids:&[u32])->Value{json!({"version":3,"groups":[{"id":id,"name":name,"color":"blue","collapsed":true}],"tabState":ids.iter().map(|n|json!({"syncId":format!("{n:032x}"),"groupId":id})).collect::<Vec<_>>()})}
 #[test]fn archive_dedupes_meaningful_layout_and_keeps_ten(){
  let mut arc=Archive::default();
  for n in 1..=12{let s=session(vec![tab(n,&format!("https://example.invalid/{n}"),false)],json!(null));assert!(insert(&mut arc,archived_entry(&s,n as u64,"closed").unwrap()));}
  assert_eq!(arc.entries.len(),10);assert_eq!(arc.entries[0].at,12);assert_eq!(arc.entries[9].at,3);
  let same=arc.entries[0].session.clone();assert!(insert(&mut arc,archived_entry(&same,13,"update").unwrap()));assert_eq!(arc.entries.len(),10);
  assert_eq!(arc.entries[0].at,13);
 }
 #[test]fn archive_filters_protected_tabs_and_credentials_without_raw_history(){
  let mut protected=tab(2,"https://example.invalid/protected",false);protected["private"]=json!(true);
  let mut tor=tab(3,"https://example.invalid/tor",false);tor["tor"]=json!(true);
  let mut secret=tab(4,"https://example.invalid/secret",false);secret["secretTab"]=json!(true);
  let raw=session(vec![tab(1,"https://example.invalid/ordinary",true),protected,tor,secret,tab(5,"https://example.invalid/auth?token=synthetic-only",false)],group("a","protected-label",&[2,3,4,5]));
  let safe=sanitize(&raw).unwrap();assert_eq!(safe["tabs"].as_array().unwrap().len(),1);assert!(safe["groupSession"]["groups"].as_array().unwrap().is_empty());
  assert!(!safe.to_string().contains("synthetic-only"));assert!(!safe.to_string().contains("protected-label"));
 }
 #[test]fn actual_archive_file_generation_migrates_only_named_backups_and_bounds_ten(){
  let dir=std::env::temp_dir().join(format!("minternet-recovery-test-{}",new_sync_id()));
  fs::create_dir(&dir).unwrap();
  let primary=dir.join("browser-session.v1.json");
  let legacy=session(vec![tab(100,"https://example.invalid/legacy",false)],group("older","Legacy",&[100]));
  let ordinary=session(vec![tab(101,"https://example.invalid/current",false)],json!(null));
  fs::write(&primary,serde_json::to_vec(&ordinary).unwrap()).unwrap();
  fs::write(dir.join("browser-session.update-generation-0.json"),serde_json::to_vec(&legacy).unwrap()).unwrap();
  fs::write(dir.join("unrelated.json"),serde_json::to_vec(&session(vec![tab(102,"https://example.invalid/unrelated",false)],json!(null))).unwrap()).unwrap();
  import_boundaries(&primary,Some(&ordinary),&[]).unwrap();
  let first=list(&dir).unwrap();assert_eq!(first.as_array().unwrap().len(),2);assert!(first.as_array().unwrap().iter().any(|r|r["groups"]==1));
  assert!(!first.to_string().contains("example.invalid"));
  let old=first.as_array().unwrap().iter().find(|r|r["groups"]==1).unwrap();
  assert_eq!(lookup(&dir,old["id"].as_str().unwrap()).unwrap()["tabs"][0]["url"],"https://example.invalid/legacy");
  for n in 1..=12 {record(&dir,&session(vec![tab(n,&format!("https://example.invalid/{n}"),false)],json!(null)),"closed",now_ms()+n as u64).unwrap();}
  let latest=list(&dir).unwrap();assert_eq!(latest.as_array().unwrap().len(),10);
  fs::write(dir.join(ARCHIVE_NAME),b"torn synthetic archive").unwrap();
  assert_eq!(list(&dir).unwrap().as_array().unwrap().len(),10);
  fs::remove_dir_all(&dir).unwrap();
 }
 #[test]fn preserve_unreadable_keeps_exact_original_bytes(){
  let dir=std::env::temp_dir().join(format!("minternet-recovery-test-{}",new_sync_id()));
  fs::create_dir(&dir).unwrap();
  let primary=dir.join("browser-session.v1.json");let bak=primary.with_extension("bak");
  fs::write(&primary,b"torn primary").unwrap();fs::write(&bak,b"torn backup").unwrap();
  preserve_unreadable(&primary).unwrap();assert!(!primary.exists());assert!(!bak.exists());
  let mut saved=fs::read_dir(&dir).unwrap().map(|e|fs::read(e.unwrap().path()).unwrap()).collect::<Vec<_>>();
  saved.sort();assert_eq!(saved,vec![b"torn backup".to_vec(),b"torn primary".to_vec()]);
  fs::remove_dir_all(&dir).unwrap();
 }
 #[test]fn merge_preserves_live_variants_and_separate_group_conflicts(){
  let current=session(vec![tab(1,"https://example.invalid/current",false)],group("same","Current group",&[1]));
  let saved=session(vec![tab(1,"https://example.invalid/older",false),tab(2,"https://example.invalid/other",false)],group("same","Older group",&[1,2]));
  let used=HashSet::from([format!("{:032x}",1)]);
  let plan=plan_merge(&current,&saved,&used).unwrap();assert_eq!(plan.tabs.len(),2);
  assert_ne!(plan.tabs[0]["syncId"],current["tabs"][0]["syncId"]);assert_eq!(plan.groups["groups"].as_array().unwrap().len(),2);
  assert!(plan.groups["groups"].as_array().unwrap().iter().any(|g|g["name"]=="Current group"));
  let old_group=plan.groups["groups"].as_array().unwrap().iter().find(|g|g["name"]=="Older group").unwrap()["id"].clone();
  assert_ne!(old_group,"same");assert!(plan.groups["tabState"].as_array().unwrap().iter().any(|r|r["syncId"]==plan.tabs[0]["syncId"]&&r["groupId"]==old_group));
  let mut merged=current.clone();merged["tabs"].as_array_mut().unwrap().extend(plan.tabs.clone());merged["groupSession"]=plan.groups;
  let all=merged["tabs"].as_array().unwrap().iter().map(|t|t["syncId"].as_str().unwrap().to_owned()).collect();
  assert!(plan_merge(&merged,&saved,&all).unwrap().tabs.is_empty());
 }
}
