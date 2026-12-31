//! Session metadata shared by primary and recovered secondary windows.
//! Stable synthetic IDs only; never accept URLs or protected-tab IDs from UI.
use serde_json::{json,Value};
use std::collections::{HashMap,HashSet};
fn valid_sync(s:&str)->bool{s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())}
fn valid_group(s:&str)->bool{!s.is_empty()&&s.len()<=90&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')}
fn safe_color(s:&str)->bool{
    matches!(s,"red"|"orange"|"yellow"|"green"|"blue"|"purple"|"pink"|"white"|"black"|"violet"|"teal"|"amber"|"slate")||
        (s.len()==7&&s.starts_with('#')&&s[1..].bytes().all(|b|b.is_ascii_hexdigit()))
}
pub(super) fn sanitize_groups(raw:&Value,eligible:&HashMap<String,bool>)->Value{
    if raw["version"].as_u64()!=Some(3){return Value::Null;}
    let mut groups=Vec::new();let mut allowed=HashSet::new();
    if let Some(input)=raw["groups"].as_array(){
        for g in input.iter().take(40){
            let Some(id)=g["id"].as_str().filter(|s|valid_group(s)) else{continue};
            if !allowed.insert(id.to_owned()){continue;}
            let name=g["name"].as_str().unwrap_or("").trim().chars().take(42).collect::<String>();
            let color=g["color"].as_str().filter(|s|safe_color(s)).unwrap_or("violet");
            groups.push(json!({"id":id,"name":name,"color":color,"visible":g["visible"].as_bool().unwrap_or(true),"collapsed":g["collapsed"].as_bool().unwrap_or(false)}));
        }
    }
    let mut tab_state=Vec::new();let mut seen=HashSet::new();
    if let Some(input)=raw["tabState"].as_array(){
        for t in input.iter().take(10000){
            let Some(id)=t["syncId"].as_str().filter(|s|valid_sync(s)) else{continue};
            let id=id.to_ascii_lowercase();
            let Some(pinned)=eligible.get(&id) else{continue};
            if !seen.insert(id.clone()){continue;}
            let group=if *pinned{None}else{t["groupId"].as_str().filter(|g|allowed.contains(*g))};
            tab_state.push(json!({"syncId":id,"groupId":group}));
        }
    }
    json!({"version":3,"groups":groups,"tabState":tab_state})
}
fn sync_of(t:&Value)->Option<String>{t["syncId"].as_str().filter(|s|valid_sync(s)).map(str::to_ascii_lowercase)}
fn remap_layout(layout:&Value,indices:&HashMap<usize,usize>)->Option<Value>{
    let mut out=layout.clone();let mut slots=Vec::new();
    for index in layout["slots"].as_array()?.iter().take(4) {
        let index=index.as_u64().and_then(|n|usize::try_from(n).ok())?;
        if let Some(next)=indices.get(&index){if !slots.contains(next){slots.push(*next);}}
    }
    if slots.len()<2{return None;}
    out["slots"]=json!(slots);
    if slots.len()!=3 {out["left"]=json!(false);}
    Some(out)
}
pub(super) fn merge(primary:Value,shards:Vec<Value>)->Value{
    let mut output=primary;
    let mut tabs=output["tabs"].as_array().cloned().unwrap_or_default();
    let mut ids=HashMap::new();
    for (i,t) in tabs.iter().enumerate(){if let Some(id)=sync_of(t){ids.entry(id).or_insert(i);}}
    let mut layouts=output["archivedSplits"].as_array().cloned().unwrap_or_default();
    let mut raw_groups=Vec::new();let mut raw_tab_state=Vec::new();
    if output["groupSession"]["version"].as_u64()==Some(3){
        raw_groups.extend(output["groupSession"]["groups"].as_array().cloned().unwrap_or_default());
        raw_tab_state.extend(output["groupSession"]["tabState"].as_array().cloned().unwrap_or_default());
    }
    let mut had_groups=output["groupSession"]["version"].as_u64()==Some(3);
    for shard in shards{
        let mut indices=HashMap::new();
        for (i,t) in shard["tabs"].as_array().into_iter().flatten().enumerate(){
            if let Some(existing)=sync_of(t).and_then(|id|ids.get(&id).copied()){
                // A transfer may leave both checkpoints after an interruption.
                // Keep the primary copy rather than duplicate a browser tab.
                // Do not remap duplicate copies into another split layout.
                let _=existing;continue;
            }
            let idx=tabs.len();if let Some(id)=sync_of(t){ids.insert(id,idx);}
            // Native runtime IDs are local to each originating process.
            // Recovered shard tabs get fresh IDs above the primary undo
            // high-water mark, so they cannot alias a closed primary tab.
            let mut recovered=t.clone();
            if let Some(obj)=recovered.as_object_mut(){obj.remove("runtimeId");}
            tabs.push(recovered);indices.insert(i,idx);
        }
        if output["active"].is_null(){
            if let Some(active)=shard["active"].as_u64().and_then(|n|usize::try_from(n).ok()).and_then(|n|indices.get(&n)){
                output["active"]=json!(*active);
            }
        }
        if let Some(layout)=remap_layout(&shard["split"],&indices){layouts.push(layout);}
        for layout in shard["archivedSplits"].as_array().into_iter().flatten(){
            if let Some(saved)=remap_layout(layout,&indices){layouts.push(saved);}
        }
        if shard["groupSession"]["version"].as_u64()==Some(3){
            had_groups=true;raw_groups.extend(shard["groupSession"]["groups"].as_array().cloned().unwrap_or_default());
            raw_tab_state.extend(shard["groupSession"]["tabState"].as_array().cloned().unwrap_or_default());
        }
    }
    let eligible=tabs.iter().filter_map(|t|sync_of(t).map(|id|(id,t["pinned"].as_bool().unwrap_or(false)))).collect::<HashMap<_,_>>();
    output["tabs"]=json!(tabs);output["archivedSplits"]=json!(layouts);
    if had_groups{output["groupSession"]=sanitize_groups(&json!({"version":3,"groups":raw_groups,"tabState":raw_tab_state}),&eligible);}
    output
}
#[cfg(test)] mod tests {
    use super::*;
    #[test]fn recovered_secondary_tabs_are_deduplicated_and_split_indices_remapped(){
        let a="00000000000000000000000000000001";let b="00000000000000000000000000000002";let c="00000000000000000000000000000003";
        let primary=json!({"version":1,"active":0,"tabs":[{"syncId":a,"url":"https://example.invalid/primary"}]});
        let shard=json!({"version":1,"active":2,"tabs":[{"syncId":a,"url":"https://example.invalid/duplicate"},{"syncId":b,"url":"https://example.invalid/b"},{"syncId":c,"url":"https://example.invalid/c","pinned":true}],"split":{"slots":[1,2],"left":false},"groupSession":{"version":3,"groups":[{"id":"g","name":"Hidden","collapsed":true}],"tabState":[{"syncId":b,"groupId":"g"},{"syncId":c,"groupId":"g"},{"syncId":"ffffffffffffffffffffffffffffffff","groupId":"g"}]}});
        let merged=merge(primary,vec![shard]);assert_eq!(merged["tabs"].as_array().unwrap().len(),3);
        assert_eq!(merged["archivedSplits"][0]["slots"],json!([1,2]));
        assert_eq!(merged["groupSession"]["tabState"],json!([{"syncId":b,"groupId":"g"},{"syncId":c,"groupId":null}]));
        assert_eq!(merged["groupSession"]["groups"][0]["collapsed"],true);
    }
    #[test]fn no_eligible_ids_or_urls_leak_from_untrusted_metadata(){
        let raw=json!({"version":3,"groups":[{"id":"g","name":"Group","color":"url(https://example.invalid)","url":"https://secret.invalid"}],"tabState":[{"syncId":"11111111111111111111111111111111","groupId":"g","url":"https://secret.invalid"}]});
        let restricted=sanitize_groups(&raw,&HashMap::new());assert_eq!(restricted["tabState"],json!([]));assert_eq!(restricted["groups"][0]["color"],"violet");assert!(restricted["groups"][0].get("url").is_none());
    }
}
