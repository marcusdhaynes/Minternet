//! Native extension bridge policy + actual Browser model adapter.
//! Intentionally not registered as Tauri IPC, WebView JS, or a network host.
//! There is no production constructor for publisher proof/operator consent until
//! verified native publisher and out-of-band approval transport are wired.
#![allow(dead_code)]
use super::{Browser,Tab,new_sync_id};
use serde_json::{json,Value};
use std::{collections::{HashMap,HashSet},time::{Duration,Instant},sync::Mutex};
use tauri::{AppHandle,Manager,Url};

const DENIED:&str="Bridge request denied";
const MAX_GRANT:Duration=Duration::from_secs(600);
const MAX_PREVIEW:Duration=Duration::from_secs(60);

/// Sealed native publisher verification result. Existing companion manifest
/// digests alone are NOT publisher verification. No public constructor.
#[derive(Clone,PartialEq,Eq)]
pub(super) struct VerifiedPublisher {
    publisher:String, package_sha:String, extension_id:String, process_generation:String,
}
/// Native operator UI only. No JSON deserialization / page-controlled bool.
pub(super) struct OperatorConsent {
    binding:VerifiedPublisher, origins:HashSet<String>, allow_activate:bool, expires:Instant,
}
/// Browser-owned document observer. Generation changes on every navigation,
/// reload, committed document and controller replacement. No page-supplied IDs.
#[derive(Default)]
pub(super) struct DocumentEpochs {
    epochs:HashMap<u32,(String,String)>, // native tab id -> (view label, random generation)
}
impl DocumentEpochs {
    pub(super) fn invalidate(&mut self,id:u32){self.epochs.remove(&id);}
    /// Native lifecycle hook after actual committed document only.
    /// Not currently wired: no native bridge can create live proofs by default.
    pub(super) fn committed(&mut self,id:u32,label:&str){
        self.epochs.insert(id,(label.to_owned(),new_sync_id()));
    }
}
#[derive(Clone)]
struct Live {
    id:u32, label:String, epoch:String, url:String
}
#[derive(Clone,PartialEq,Eq)]
struct Target {
    id:u32, sync:String, label:String, epoch:String, url:String, origin:String,
}
fn origin(raw:&str)->Option<String>{
    let u=Url::parse(raw).ok()?;
    if u.scheme()!="https" || !u.username().is_empty() || u.password().is_some(){return None}
    let host=u.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if !host.contains('.') || host.ends_with(".local") || host.ends_with(".localhost") ||
        host.ends_with(".onion") || host.parse::<std::net::IpAddr>().is_ok() || host.contains(':'){return None}
    Some(u.origin().ascii_serialization())
}
fn allowed(tab:&Tab,live:&Live,origins:&HashSet<String>)->Option<Target>{
    if tab.private || tab.tor || tab.secret_id.is_some() || tab.loading ||
       tab.checking_unload || tab.pending_previous_url.is_some() ||
       tab.id!=live.id || tab.view.as_deref()!=Some(live.label.as_str()) || tab.url!=live.url {return None}
    let o=origin(&live.url)?;
    if !origins.contains(&o){return None}
    Some(Target{id:tab.id,sync:tab.sync_id.clone(),label:live.label.clone(),epoch:live.epoch.clone(),url:live.url.clone(),origin:o})
}
/// Actual native view URL plus lifecycle epoch. A stale browser model or a
/// controller without a committed generation cannot be listed or activated.
/// Caller holds native Browser and epoch state; call on UI thread only.
fn capture_live(app:&AppHandle,tab:&Tab,epochs:&DocumentEpochs)->Option<Live>{
    if tab.private||tab.tor||tab.secret_id.is_some(){return None}
    let label=tab.view.as_ref()?;
    let (committed_label,epoch)=epochs.epochs.get(&tab.id)?;
    if label!=committed_label{return None}
    let view=app.get_webview(label)?;
    Some(Live{id:tab.id,label:label.clone(),epoch:epoch.clone(),url:view.url().ok()?.to_string()})
}
#[derive(Clone)]
struct Proposal {
    target:Target, expires:Instant, approved:bool,
}
pub(super) struct Bridge {
    binding:VerifiedPublisher, origins:HashSet<String>, allow_activate:bool,
    expires:Instant, revoked:bool, window_id:String,
    opaque_tabs:HashMap<String,String>, // native sync id -> per-grant opaque id
    opaque_groups:HashMap<String,String>,
    proposals:HashMap<String,Proposal>,
}
impl Bridge {
    /// No live production invocation yet; native verifier must independently
    /// verify publisher/signature+digest, native consent binds same identity.
    pub(super) fn new(proof:VerifiedPublisher,consent:OperatorConsent,now:Instant)->Result<Self,String>{
        if proof!=consent.binding || proof.publisher.is_empty() || proof.extension_id.is_empty() ||
            proof.process_generation.is_empty() || proof.package_sha.len()!=64 ||
            !proof.package_sha.bytes().all(|b|b.is_ascii_hexdigit()) ||
            consent.origins.is_empty() || consent.origins.len()>20 ||
            consent.origins.iter().any(|o|origin(o).as_ref()!=Some(o)) ||
            consent.expires<=now || consent.expires.duration_since(now)>MAX_GRANT{return Err(DENIED.into())}
        Ok(Self{binding:proof,origins:consent.origins,allow_activate:consent.allow_activate,expires:consent.expires,
            revoked:false,window_id:new_sync_id(),opaque_tabs:HashMap::new(),opaque_groups:HashMap::new(),proposals:HashMap::new()})
    }
    pub(super) fn revoke(&mut self){self.revoked=true;self.opaque_tabs.clear();self.opaque_groups.clear();self.proposals.clear();}
    fn valid(&self,proof:&VerifiedPublisher,now:Instant)->Result<(),String>{
        if self.revoked || now>=self.expires || &self.binding!=proof{Err(DENIED.into())}else{Ok(())}
    }
    fn targets(&self,b:&Browser,lives:&[Live])->Vec<Target>{
        b.tabs.iter().filter_map(|t|lives.iter().find(|l|l.id==t.id).and_then(|l|allowed(t,l,&self.origins))).take(500).collect()
    }
    /// Read actual current-process Browser and sanitized group membership.
    /// Do not return group names/other members, URLs, page content, persistent
    /// ids, private-window counts, titles, or native WebView identifiers.
    fn list_model(&mut self,proof:&VerifiedPublisher,b:&Browser,lives:&[Live],now:Instant)->Result<Value,String>{
        self.valid(proof,now)?;
        let targets=self.targets(b,lives);
        let live_sync:HashSet<_>=targets.iter().map(|t|t.sync.clone()).collect();
        self.opaque_tabs.retain(|sync,_|live_sync.contains(sync));
        let mut tabs=Vec::new();let mut groups=HashSet::new();
        for t in targets {
            let tab_id=self.opaque_tabs.entry(t.sync.clone()).or_insert_with(new_sync_id).clone();
            let group_native=b.group_session["tabState"].as_array().into_iter().flatten()
                .find(|m|m["syncId"].as_str()==Some(t.sync.as_str()))
                .and_then(|m|m["groupId"].as_str())
                .filter(|gid|b.group_session["groups"].as_array().into_iter().flatten().any(|g|g["id"].as_str()==Some(*gid)));
            let group_id=group_native.map(|gid|{
                groups.insert(gid.to_owned());
                self.opaque_groups.entry(gid.to_owned()).or_insert_with(new_sync_id).clone()
            });
            tabs.push(json!({"id":tab_id,"origin":t.origin,"active":b.active_id==t.id,"windowId":self.window_id,"groupId":group_id}));
        }
        self.opaque_groups.retain(|g,_|groups.contains(g));
        let mut group_ids=self.opaque_groups.values().cloned().collect::<Vec<_>>();group_ids.sort();
        Ok(json!({"tabs":tabs,"windows":if tabs.is_empty(){vec![]}else{vec![self.window_id.clone()]},"groups":group_ids}))
    }
    /// Native app adapter: no caller-provided URL/epoch or browser model data.
    /// Run on host UI thread; no untrusted entry point is registered.
    pub(super) fn list_native(&mut self,proof:&VerifiedPublisher,app:&AppHandle,epochs:&DocumentEpochs)->Result<Value,String>{
        let state=app.state::<Mutex<Browser>>();let b=state.lock().map_err(|_|DENIED)?;
        let lives=b.tabs.iter().filter_map(|t|capture_live(app,t,epochs)).collect::<Vec<_>>();
        self.list_model(proof,&b,&lives,Instant::now())
    }
    fn preview_model(&mut self,proof:&VerifiedPublisher,b:&Browser,lives:&[Live],opaque:&str,now:Instant)->Result<String,String>{
        self.valid(proof,now)?;
        if !self.allow_activate{return Err(DENIED.into())}
        self.proposals.retain(|_,p|p.expires>now);
        if self.proposals.len()>=16{return Err(DENIED.into())}
        let target=self.targets(b,lives).into_iter().find(|t|self.opaque_tabs.get(&t.sync).is_some_and(|id|id==opaque)).ok_or(DENIED)?;
        let proposal=new_sync_id();
        self.proposals.insert(proposal.clone(),Proposal{target,expires:now+MAX_PREVIEW,approved:false});
        Ok(proposal)
    }
    pub(super) fn preview_activate_native(&mut self,proof:&VerifiedPublisher,app:&AppHandle,epochs:&DocumentEpochs,opaque:&str)->Result<String,String>{
        let state=app.state::<Mutex<Browser>>();let b=state.lock().map_err(|_|DENIED)?;
        let lives=b.tabs.iter().filter_map(|t|capture_live(app,t,epochs)).collect::<Vec<_>>();
        self.preview_model(proof,&b,&lives,opaque,Instant::now())
    }
    /// Out-of-band local chrome approval. A dedicated trusted operator flow
    /// must show exact proposal, origin and action before invoking. This method
    /// is private and never deserialized from extension or page request.
    fn approve_local(&mut self,proof:&VerifiedPublisher,proposal:&str,now:Instant)->Result<(),String>{
        self.valid(proof,now)?;
        let p=self.proposals.get_mut(proposal).ok_or(DENIED)?;
        if p.expires<=now||p.approved{return Err(DENIED.into())}
        p.approved=true;Ok(())
    }
    fn commit_model(&mut self,proof:&VerifiedPublisher,b:&mut Browser,lives:&[Live],proposal:&str,now:Instant)->Result<(),String>{
        self.valid(proof,now)?;
        let p=self.proposals.get(proposal).ok_or(DENIED)?;
        if !p.approved||p.expires<=now{return Err(DENIED.into())}
        let target=self.targets(b,lives).into_iter().find(|t|t==&p.target).ok_or(DENIED)?;
        // One native reducer transaction; exact snapshot + generation.
        self.proposals.remove(proposal);
        b.active_id=target.id;
        Ok(())
    }
    /// Activation only. Native UI thread must invoke and not reenter event
    /// loop between proof capture and state commit. No navigation, generic
    /// command dispatch, credential fill, cross-window transfer or DOM access.
    pub(super) fn commit_activate_native(&mut self,proof:&VerifiedPublisher,app:&AppHandle,epochs:&DocumentEpochs,proposal:&str)->Result<(),String>{
        // Restoring a saved split can load other panes, so activation of
        // any split-associated tab is excluded from this first bridge lane.
        self.valid(proof,Instant::now())?;
        let proposed=self.proposals.get(proposal).ok_or(DENIED)?.target.id;
        if super::all_split_layouts(app).iter().any(|layout|layout.ids.contains(&proposed)) ||
            super::visible_split(app).len()>1{return Err(DENIED.into())}
        {
            let state=app.state::<Mutex<Browser>>();let mut b=state.lock().map_err(|_|DENIED)?;
            let lives=b.tabs.iter().filter_map(|t|capture_live(app,t,epochs)).collect::<Vec<_>>();
            self.commit_model(proof,&mut b,&lives,proposal,Instant::now())?;
        }
        super::activated(app)
    }
}
#[cfg(test)]
mod tests {
 use super::*;
 fn proof()->VerifiedPublisher{VerifiedPublisher{publisher:"fixture".into(),package_sha:"a".repeat(64),extension_id:"fixture".into(),process_generation:"one".into()}}
 fn grant(p:&VerifiedPublisher,now:Instant)->Bridge{Bridge::new(p.clone(),OperatorConsent{binding:p.clone(),origins:HashSet::from(["https://example.test".into()]),allow_activate:true,expires:now+MAX_GRANT},now).unwrap()}
 fn make(b:&mut Browser,url:&str,private:bool)->Live{
    let id=b.add(private).unwrap();
    let t=b.tabs.iter_mut().find(|t|t.id==id).unwrap();
    t.url=url.into();let label=format!("tab-{id}");t.view=Some(label.clone());
    Live{id,label,epoch:new_sync_id(),url:url.into()}
 }
 #[test] fn real_browser_model_scope_and_redaction(){
    let p=proof();let now=Instant::now();let mut bridge=grant(&p,now);let mut b=Browser::new();
    let good=make(&mut b,"https://example.test/hidden?token=fixture",false);
    let private=make(&mut b,"https://example.test/private",true);
    let tor=make(&mut b,"https://example.test/tor",false);b.tabs.last_mut().unwrap().tor=true;
    let secret=make(&mut b,"https://example.test/secret",false);b.tabs.last_mut().unwrap().secret_id=Some("hidden".into());
    let other=make(&mut b,"https://sub.example.test/",false);
    let sync=b.tabs[0].sync_id.clone();b.group_session=json!({"version":3,"groups":[{"id":"g","name":"sensitive"}],"tabState":[{"syncId":sync,"groupId":"g"}]});
    let out=bridge.list_model(&p,&b,&[good.clone(),private,tor,secret,other],now).unwrap();
    assert_eq!(out["tabs"].as_array().unwrap().len(),1);assert_eq!(out["groups"].as_array().unwrap().len(),1);
    let bytes=out.to_string();for hidden in ["fixture","token","hidden","sensitive","private","secret","sub.example",sync.as_str(),good.label.as_str()]{assert!(!bytes.contains(hidden))}
 }
 #[test] fn exact_proposal_local_approval_generation_binding_and_revoke(){
   let p=proof();let now=Instant::now();let mut g=grant(&p,now);let mut b=Browser::new();
   let good=make(&mut b,"https://example.test/",false);
   let other=make(&mut b,"https://different.test/",false);
   let list=g.list_model(&p,&b,&[good.clone(),other.clone()],now).unwrap();
   let opaque=list["tabs"][0]["id"].as_str().unwrap();
   let proposal=g.preview_model(&p,&b,&[good.clone()],opaque,now).unwrap();
   assert!(g.commit_model(&p,&mut b,&[good.clone()],&proposal,now).is_err());assert_eq!(b.active_id,other.id);
   g.approve_local(&p,&proposal,now).unwrap();
   let mut stale=good.clone();stale.epoch=new_sync_id();
   assert!(g.commit_model(&p,&mut b,&[stale],&proposal,now).is_err());
   assert_eq!(b.active_id,other.id);
   g.commit_model(&p,&mut b,&[good.clone()],&proposal,now).unwrap();assert_eq!(b.active_id,good.id);
   assert!(g.commit_model(&p,&mut b,&[good.clone()],&proposal,now).is_err());
   let mut updated=p.clone();updated.process_generation="two".into();
   assert!(g.list_model(&updated,&b,&[good.clone()],now).is_err());
   assert!(g.list_model(&p,&b,&[good.clone()],now+MAX_GRANT).is_err());
   g.revoke();assert!(g.list_model(&p,&b,&[good],now).is_err());
 }
 #[test] fn deny_model_live_mismatch_missing_document_and_wildcard(){
   let p=proof();let now=Instant::now();let mut g=grant(&p,now);let mut b=Browser::new();
   let good=make(&mut b,"https://example.test/",false);
   let mut wrong=good.clone();wrong.url="https://other.test/".into();
   assert!(g.list_model(&p,&b,&[wrong],now).unwrap()["tabs"].as_array().unwrap().is_empty());
   assert!(g.list_model(&p,&b,&[],now).unwrap()["tabs"].as_array().unwrap().is_empty());
   assert!(Bridge::new(p.clone(),OperatorConsent{binding:p.clone(),origins:HashSet::from(["*".into()]),allow_activate:true,expires:now+MAX_GRANT},now).is_err());
 }
}
