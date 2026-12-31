//! Durable ordinary-tab undo; no private, Tor, Secret Tab or pending prompt
//! data enters a reversible disk snapshot. Embedded in the same atomic
//! session checkpoint as the tabs it describes.
use super::*;
const MAX_UNDO_BYTES:usize=4_000_000;
const MAX_RECORDS:usize=100;

pub(super) fn now()->u64{
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}
pub(super) fn safe_id(raw:&Value)->Option<u32>{
    raw.as_u64().filter(|n|*n>0&&*n<1_000_000_000).map(|n|n as u32)
}
fn valid_sync(s:&str)->bool{s.len()==32&&s.bytes().all(|c|c.is_ascii_hexdigit())}
fn ordinary(t:&Tab)->bool{!t.private&&!t.tor&&t.secret_id.is_none()}
fn credential_key(k:&str)->bool{
    let key=k.to_ascii_lowercase().replace('-',"_");
    matches!(key.as_str(),"password"|"passwd"|"pwd"|"token"|"access_token"|"refresh_token"|"id_token"|"api_key"|"apikey"|
        "credential"|"credentials"|"client_secret"|"authorization"|"auth"|"session"|"session_id"|"sessionid"|"code"|"otp"|"secret")
        ||key.ends_with("_token")||key.ends_with("_secret")
}
fn credential_url(address:&str)->bool{
    tauri::Url::parse(address).ok().is_some_and(|u|
        !u.username().is_empty()||u.password().is_some()||
        u.query_pairs().any(|(k,_)|credential_key(&k))||
        u.fragment().is_some_and(|f|f.split('&').any(|v|
            v.split_once('=').is_some_and(|(k,_)|credential_key(k)))))
}
pub(super) fn sensitive_tab(t:&Tab)->bool{ordinary(t)&&credential_url(&t.url)}
// Private, Tor and Secret Tab actions do not enter even the durable metadata
// log. URL credentials remain session-only for ordinary eligible history.
pub(super) fn action_scope(app:&tauri::AppHandle,action:&str,value:&Value)->Option<bool>{
    if matches!(action,"new-private"|"new-private-url"|"new-private-background-url"){return None;}
    let state=app.state::<Mutex<Browser>>();
    let b=state.lock().ok()?;
    if action=="new" {return Some(true);}
    if action=="new-url"{return Some(!value.as_str().or_else(||value["url"].as_str()).is_some_and(credential_url));}
    if action=="new-background-url"{
        let opener=value["openerTabId"].as_u64().and_then(|id|b.tabs.iter().find(|t|t.id as u64==id)).or_else(||b.active());
        if opener.is_some_and(|t|!ordinary(t)){return None;}
        return Some(!value.as_str().or_else(||value["url"].as_str()).is_some_and(credential_url));
    }
    if action=="close-many"{
        let members=value.as_array()?.iter().filter_map(Value::as_u64).filter_map(|id|b.tabs.iter().find(|t|t.id as u64==id)).filter(|t|ordinary(t)).collect::<Vec<_>>();
        return if members.is_empty(){None}else{Some(members.iter().any(|t|!sensitive_tab(t)))};
    }
    let explicit=if matches!(action,"pin"|"unpin"|"toggle-pin"|"duplicate"|"close"|"split-add"|"split-remove"){
        value.as_u64().or_else(||value["id"].as_u64()).and_then(|id|b.tabs.iter().find(|t|t.id as u64==id))
    }else{None};
    let target=explicit.or_else(||b.active());
    if let Some(t)=target{
        if !ordinary(t){return None;}
        if sensitive_tab(t){return Some(false);}
        if action=="back"&&t.at>0&&t.history.get(t.at-1).is_some_and(|u|credential_url(u)){return Some(false);}
        if action=="forward"&&t.history.get(t.at+1).is_some_and(|u|credential_url(u)){return Some(false);}
    }
    if action=="navigate"&&value.as_str().or_else(||value["address"].as_str()).is_some_and(credential_url){return Some(false);}
    Some(true)
}
pub(super) fn safe_url(url:&str)->bool{
    if url==HOME{return true;}
    if url.len()>16384||credential_url(url){return false;}
    tauri::Url::parse(url).ok().is_some_and(|u|
        matches!(u.scheme(),"http"|"https")&&u.host_str().is_some()&&
        !u.host_str().is_some_and(|h|h.to_ascii_lowercase().ends_with(".onion"))&&
        u.username().is_empty()&&u.password().is_none())
}
pub(super) fn label(action:&str)->&'static str{
    match action{
        "new"|"new-url"|"new-background-url"=>"Open tab",
        "close"|"close-many"=>"Close tab(s)",
        "pin"|"toggle-pin"|"unpin"=>"Pin/unpin tab",
        "duplicate"=>"Duplicate tab",
        "navigate"|"home"|"back"|"forward"=>"Navigate tab",
        "split-add"|"split-remove"|"split-clear"|"split-drag"=>"Change split view",
        "groups"=>"Change tab group",
        "recover-session"=>"Recover previous session",
        "bookmarks"=>"Change bookmark",
        _=>"Change tabs",
    }
}
fn clean_label(s:&str)->String{
    for known in ["Open tab","Close tab(s)","Pin/unpin tab","Duplicate tab","Navigate tab","Change split view","Change tab group","Change bookmark","Recover previous session","Change tabs"]{
        if s==known{return known.to_owned();}
    }
    "Change tabs".into()
}
// Translate a UI group undo checkpoint into stable, ordinary tab IDs before
// persisting it; never save a group used only by a protected tab.
pub(super) fn capture_groups(browser:&Browser,ui:Option<&Value>)->Value{
    let eligible=eligible_group_tabs(browser);
    if let Some(before)=ui.filter(|v|v["kind"]=="groups").and_then(|v|v["before"].as_str()).and_then(|v|serde_json::from_str::<Value>(v).ok()){
        let assignments=before["assignments"].as_object();
        let assigned=|t:&Tab|assignments.and_then(|m|m.get(&t.id.to_string())).and_then(Value::as_str);
        let protected=browser.tabs.iter().filter(|t|!ordinary(t)).filter_map(assigned).collect::<HashSet<_>>();
        let normal=browser.tabs.iter().filter(|t|ordinary(t)).filter_map(assigned).collect::<HashSet<_>>();
        let groups=before["groups"].as_array().into_iter().flatten()
            .filter(|g|g["id"].as_str().is_some_and(|id|!protected.contains(id)||normal.contains(id))).cloned().collect::<Vec<_>>();
        let mut seen=HashSet::new();
        let ordered=before["order"].as_array().into_iter().flatten().filter_map(safe_id)
            .chain(browser.tabs.iter().map(|t|t.id));
        let records=ordered.filter(|id|seen.insert(*id)).filter_map(|id|browser.tabs.iter().find(|t|t.id==id&&ordinary(t)))
            .map(|t|json!({"syncId":t.sync_id,"groupId":assigned(t)})).collect::<Vec<_>>();
        return session_persistence::sanitize_groups(&json!({"version":3,"groups":groups,"tabState":records}),&eligible);
    }
    let existing=session_persistence::sanitize_groups(&browser.group_session,&eligible);
    if existing.is_null(){
        // Even the initial blank ordinary state is a usable undo checkpoint.
        json!({"version":3,"groups":[],"tabState":browser.tabs.iter().filter(|t|ordinary(t)).map(|t|json!({"syncId":t.sync_id,"groupId":null})).collect::<Vec<_>>()})
    }else{existing}
}
fn encode_tab(tab:&Tab)->Option<Value>{
    if !ordinary(tab)||!valid_sync(&tab.sync_id)||!safe_url(&tab.url){return None;}
    // Retain bounded ordinary per-tab history, not native controllers,
    // unrevealed data, pending prompts, secrets, or other renderer state.
    let start=tab.at.saturating_sub(24);
    let end=tab.history.len().min(tab.at.saturating_add(25));
    let mut history=Vec::new();let mut at=0;
    if start<=end{
        for (i,url) in tab.history[start..end].iter().enumerate(){
            if safe_url(url){
                if i+start<=tab.at{at=history.len();}
                history.push(url.clone());
            }
        }
    }
    if history.get(at)!=Some(&tab.url){history=vec![tab.url.clone()];at=0;}
    Some(json!({"runtimeId":tab.id,"syncId":tab.sync_id,"url":tab.url,"title":tab.title.chars().take(200).collect::<String>(),"pinned":tab.pinned,"history":history,"at":at}))
}
fn decode_tab(raw:&Value)->Option<Tab>{
    let id=safe_id(&raw["runtimeId"])?;
    let sync_id=raw["syncId"].as_str().filter(|s|valid_sync(s))?.to_owned();
    let url=raw["url"].as_str().filter(|s|safe_url(s))?.to_owned();
    let mut history=raw["history"].as_array().into_iter().flatten().take(50)
        .filter_map(|v|v.as_str().filter(|s|safe_url(s)).map(str::to_owned)).collect::<Vec<_>>();
    let mut at=raw["at"].as_u64().and_then(|n|usize::try_from(n).ok()).unwrap_or(0);
    if history.get(at)!=Some(&url){history=vec![url.clone()];at=0;}
    let title=raw["title"].as_str().map(|s|s.chars().take(200).collect()).unwrap_or_else(||title_for(&url));
    Some(Tab{id,title,url,private:false,tor:false,pinned:raw["pinned"].as_bool()==Some(true),
        audio_playing:false,audio_muted:false,view:None,history,at,inactive_since:None,loading:false,checking_unload:false,
        pending_previous_url:None,opener_id:None,pending_chatgpt:None,sync_id,secret_id:None,secret_revealed:false})
}
fn bookmark_patch(ui:Option<&Value>)->Option<Value>{
    let v=ui.filter(|v|v["kind"]=="bookmarks"&&v["durableSafe"].as_bool()==Some(true))?;
    let p=&v["patch"];
    let start=p["start"].as_u64().filter(|n|*n<10_000_000)?;
    let remove=p["remove"].as_u64().filter(|n|*n<10_000_000)?;
    let insert=p["insert"].as_str().filter(|s|s.len()<=240_000)?;
    let fingerprint=p["afterFingerprint"].as_str().filter(|s|s.len()<=64&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b':'))?;
    Some(json!({"kind":"bookmarks","durableSafe":true,"patch":{"start":start,"remove":remove,"insert":insert,"afterFingerprint":fingerprint}}))
}
fn encode_record(entry:&UndoState)->Value{
    let tabs=entry.tabs.iter().filter_map(encode_tab).collect::<Vec<_>>();
    if tabs.len()!=entry.tabs.iter().filter(|t|ordinary(t)&&!sensitive_tab(t)).count(){return Value::Null;}
    let allowed=tabs.iter().filter_map(|t|safe_id(&t["runtimeId"])).collect::<HashSet<_>>();
    let eligible=tabs.iter().filter_map(|t|t["syncId"].as_str().map(|s|(s.to_ascii_lowercase(),t["pinned"].as_bool()==Some(true)))).collect::<HashMap<_,_>>();
    let mut split=entry.split_ids.iter().filter(|id|allowed.contains(id)).copied().collect::<Vec<_>>();
    if split.len()<2{split.clear();}
    let archived=entry.archived.iter().map(|s|SavedSplit{ids:s.ids.iter().filter(|id|allowed.contains(id)).copied().collect(),split_left:s.split_left,ratios:s.ratios})
        .filter(|s|s.ids.len()>1).collect::<Vec<_>>();
    json!({"tabs":tabs,"activeId":if allowed.contains(&entry.active_id){entry.active_id}else{0},
        "splitIds":split,"splitLeft":entry.split_left,"ratios":entry.ratios,"archived":archived,
        "groupSession":session_persistence::sanitize_groups(&entry.group_session,&eligible),
        "ui":bookmark_patch(entry.ui.as_ref()),"action":clean_label(&entry.action),"created":entry.created})
}
fn decode_record(raw:&Value)->Option<UndoState>{
    let input=raw["tabs"].as_array()?;
    let mut ids=HashSet::new();let mut stable=HashSet::new();
    let tabs=input.iter().take(10000).filter_map(decode_tab)
        .filter(|t|ids.insert(t.id)&&stable.insert(t.sync_id.to_ascii_lowercase())).collect::<Vec<_>>();
    // Reject partial snapshots rather than closing the omitted ordinary tabs.
    if tabs.len()!=input.len(){return None;}
    let eligible=tabs.iter().map(|t|(t.sync_id.to_ascii_lowercase(),t.pinned)).collect::<HashMap<_,_>>();
    let mut split_ids=raw["splitIds"].as_array().into_iter().flatten().take(4).filter_map(safe_id).filter(|id|ids.contains(id)).collect::<Vec<_>>();
    split_ids.dedup();if split_ids.len()<2{split_ids.clear();}
    let ratios=|v:&Value|{let n=|i:usize|v[i].as_f64().filter(|x|x.is_finite()).unwrap_or(0.5).clamp(0.2,0.8);(n(0),n(1))};
    let archived=raw["archived"].as_array().into_iter().flatten().take(100).filter_map(|v|{
        let mut members=v["ids"].as_array()?.iter().take(4).filter_map(safe_id).filter(|id|ids.contains(id)).collect::<Vec<_>>();
        members.dedup();if members.len()<2{return None;}
        Some(SavedSplit{split_left:members.len()==3&&v["splitLeft"].as_bool()==Some(true),ids:members,ratios:ratios(&v["ratios"])})
    }).collect::<Vec<_>>();
    Some(UndoState{tabs,active_id:safe_id(&raw["activeId"]).filter(|n|ids.contains(n)).unwrap_or(0),
        split_left:split_ids.len()==3&&raw["splitLeft"].as_bool()==Some(true),split_ids,ratios:ratios(&raw["ratios"]),archived,
        ui:bookmark_patch(Some(&raw["ui"])),group_session:session_persistence::sanitize_groups(&raw["groupSession"],&eligible),
        action:clean_label(raw["action"].as_str().unwrap_or("")),created:raw["created"].as_u64().unwrap_or(0),disk_loaded:true,persistable:true})
}
// Recovered secondary tabs were not part of earlier primary actions; keep
// them in all primary undo snapshots so an undo cannot close another window's
// recovered tabs or remove their group assignment by accident.
pub(super) fn preserve_recovered_tabs(history:&mut VecDeque<UndoState>,browser:&Browser,primary:&HashSet<String>){
    let extras=browser.tabs.iter().filter(|t|ordinary(t)&&!primary.contains(&t.sync_id.to_ascii_lowercase())).collect::<Vec<_>>();
    if extras.is_empty(){return;}
    let extra_ids=extras.iter().map(|t|t.sync_id.to_ascii_lowercase()).collect::<HashSet<_>>();
    for entry in history{
        let extra_records=browser.group_session["tabState"].as_array().into_iter().flatten()
            .filter(|r|r["syncId"].as_str().is_some_and(|id|extra_ids.contains(&id.to_ascii_lowercase()))).cloned().collect::<Vec<_>>();
        let needed=extra_records.iter().filter_map(|r|r["groupId"].as_str()).collect::<HashSet<_>>();
        let mut groups=entry.group_session["groups"].as_array().cloned().unwrap_or_default();
        let mut records=entry.group_session["tabState"].as_array().cloned().unwrap_or_default();
        for group in browser.group_session["groups"].as_array().into_iter().flatten(){
            if group["id"].as_str().is_some_and(|id|needed.contains(id))&&!groups.iter().any(|g|g["id"]==group["id"]){groups.push(group.clone());}
        }
        records.extend(extra_records);
        for tab in &extras{
            if !entry.tabs.iter().any(|t|t.sync_id.eq_ignore_ascii_case(&tab.sync_id)){entry.tabs.push((*tab).clone());}
        }
        let eligible=entry.tabs.iter().filter(|t|ordinary(t)).map(|t|(t.sync_id.to_ascii_lowercase(),t.pinned)).collect();
        entry.group_session=session_persistence::sanitize_groups(&json!({"version":3,"groups":groups,"tabState":records}),&eligible);
    }
}
pub(super) fn encode_history(app:&tauri::AppHandle)->Value{
    let state=app.state::<UndoHistory>();
    let Ok(history)=state.0.lock()else{return json!([])};
    let mut bytes=2usize;let mut records=VecDeque::new();
    for entry in history.iter().rev().take(MAX_RECORDS){
        if !entry.persistable{continue;}
        let record=encode_record(entry);
        if record.is_null(){break;}
        let Ok(size)=serde_json::to_vec(&record).map(|v|v.len()+1)else{break};
        if bytes.saturating_add(size)>MAX_UNDO_BYTES{break;}
        bytes+=size;records.push_front(record);
    }
    json!(records)
}
pub(super) fn encode_audit(app:&tauri::AppHandle)->Value{
    let state=app.state::<UndoAudit>();
    let encoded=state.0.lock().map(|l|json!(*l)).unwrap_or(json!([]));
    encoded
}
pub(super) fn decode(data:&Value)->(VecDeque<UndoState>,VecDeque<Value>){
    let mut entries=VecDeque::new();let mut bytes=2usize;
    for raw in data["undoHistory"].as_array().into_iter().flatten().rev().take(MAX_RECORDS){
        let Ok(size)=serde_json::to_vec(raw).map(|v|v.len()+1)else{break};
        if bytes.saturating_add(size)>MAX_UNDO_BYTES{break;}
        let Some(entry)=decode_record(raw)else{break};
        bytes+=size;entries.push_front(entry);
    }
    let mut audit=VecDeque::new();
    for raw in data["undoAudit"].as_array().into_iter().flatten().rev().take(MAX_RECORDS){
        if let Some(at)=raw["undoneAt"].as_u64(){
            audit.push_front(json!({"action":clean_label(raw["action"].as_str().unwrap_or("")),"undoneAt":at}));
        }
    }
    (entries,audit)
}
// Preserve independent-window histories for explicit recovery/inspection,
// without storing raw current-tab URLs or making an unsafe mixed undo stack.
pub(super) fn archive_payload(data:&Value)->Option<Value>{
    let (history,audit)=decode(data);
    if history.is_empty()&&audit.is_empty(){return None;}
    Some(json!({"version":1,"undoHistory":history.iter().map(encode_record).filter(|v|!v.is_null()).collect::<Vec<_>>(),"undoAudit":audit}))
}
pub(super) fn archive_summaries(app:&tauri::AppHandle)->Value{
    let Ok(dir)=app.path().app_data_dir() else{return json!([])};
    let Ok(entries)=std::fs::read_dir(dir)else{return json!([])};
    let mut paths=entries.flatten().filter_map(|entry|{
        let name=entry.file_name();let name=name.to_str()?;
        let suffix=name.strip_prefix("browser-session.recovered-window.")?.strip_suffix(".undo.json")?;
        let (pid,nonce)=suffix.split_once('.')?;
        if pid.parse::<u32>().is_err()||nonce.len()!=32||!nonce.bytes().all(|b|b.is_ascii_hexdigit()){return None;}
        Some((entry.metadata().and_then(|m|m.modified()).ok(),entry.path()))
    }).collect::<Vec<_>>();
    paths.sort_by(|a,b|b.0.cmp(&a.0));
    let summaries=paths.into_iter().take(10).filter_map(|(_,path)|{
        let bytes=std::fs::read(path).ok()?;
        if bytes.len()>MAX_UNDO_BYTES+50000{return None;}
        let data=serde_json::from_slice::<Value>(&bytes).ok()?;
        let (history,audit)=decode(&data);
        Some(json!({"pending":history.len(),"completed":audit.len(),"actions":history.iter().rev().take(8)
            .map(|e|json!({"action":e.action,"created":e.created})).collect::<Vec<_>>() }))
    }).collect::<Vec<_>>();
    json!(summaries)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn durable_undo_excludes_private_tor_secret_and_prompt_data(){
        let mut b=Browser::new();
        let normal=b.add(false).unwrap();let private=b.add(true).unwrap();let tor=b.add(true).unwrap();
        let secret=b.add(true).unwrap();
        for t in &mut b.tabs{
            t.url=format!("https://example.invalid/{}",t.id);
            t.history=vec![t.url.clone()];
            if t.id==tor{t.tor=true;}if t.id==secret{t.secret_id=Some("secret-opaque".into());}
            t.pending_chatgpt=Some(PendingChatPrompt{text:"never-persist-prompt".into(),temporary:false});
        }
        let entry=UndoState{tabs:b.tabs.clone(),active_id:private,split_ids:vec![normal,private],split_left:false,ratios:(0.5,0.5),archived:vec![],
            ui:Some(json!({"kind":"groups","before":"protected-group-name"})),group_session:Value::Null,action:"Close tab(s)".into(),created:1,disk_loaded:false,persistable:true};
        let raw=encode_record(&entry);let text=raw.to_string();
        assert!(!text.contains("never-persist-prompt")&&!text.contains("secret-opaque")&&!text.contains("protected-group-name"));
        assert_eq!(raw["tabs"].as_array().unwrap().len(),1);assert_eq!(raw["activeId"],0);assert_eq!(raw["splitIds"],json!([]));
        let recovered=decode_record(&raw).unwrap();assert!(recovered.disk_loaded);assert_eq!(recovered.tabs[0].id,normal);
    }
    #[test]fn credentials_never_enter_undo_snapshot_or_unsafe_bookmark_patch(){
        assert!(credential_url("https://example.invalid/?access_token=private"));
        assert!(credential_url("https://example.invalid/#id_token=private"));
        assert!(!safe_url("https://example.invalid/?client_secret=private"));
        let bad=json!({"kind":"bookmarks","durableSafe":false,"patch":{"start":0,"remove":0,"insert":"secret","afterFingerprint":"0:0"}});
        assert!(bookmark_patch(Some(&bad)).is_none());
        assert!(!credential_url("https://example.invalid/?ordinary=example"));
    }
    #[test]fn durable_state_rejects_partial_invalid_records_and_keeps_exact_id(){
        let raw=json!({"tabs":[{"runtimeId":77,"syncId":"00000000000000000000000000000077","url":"https://example.invalid/test","history":["https://example.invalid/test"],"at":0}],"activeId":77,"action":"Close tab(s)"});
        let r=decode_record(&raw).unwrap();assert_eq!((r.tabs[0].id,r.active_id),(77,77));
        let mut bad=raw;bad["tabs"][0]["url"]=json!("http://bad.onion");assert!(decode_record(&bad).is_none());
    }
}
