//! Strict outbound relay message schema. The remote service can request only
//! reads/scrolling and local owner approval, never mint its own approval.
use crate::agent_gate::{Operation,ElementDescriptor};
use serde::Deserialize;
use rand::{rngs::OsRng,RngCore};
use std::time::{Duration,Instant};

pub fn valid_token(token:&str)->bool{
    token.len()==43&&token.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_')
}
#[derive(Debug,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Poll {pub request:Option<Job>}
#[derive(Debug,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Job {
    pub id:String,
    pub kind:Kind,
    pub operation:Operation,
    pub request_id:Option<String>,
    #[serde(rename="ownerTTL")]
    pub owner_ttl:Option<u64>,
    pub ttl_ms:u64,
}
#[derive(Clone,Copy,Debug,Deserialize,PartialEq,Eq)]
#[serde(rename_all="camelCase")]
pub enum Kind {Execute,OwnerApproval}
impl Job {
 pub fn valid(&self)->bool{
  if !valid_token(&self.id)||self.ttl_ms==0||self.ttl_ms>8000||!self.operation.valid(){return false;}
  match self.kind{
   Kind::Execute=>self.request_id.is_none()&&self.owner_ttl.is_none()&&matches!(self.operation,Operation::Inspect{}|Operation::Scroll{..}),
   Kind::OwnerApproval=>self.request_id.as_deref().is_some_and(valid_token)&&self.owner_ttl.is_some_and(|v|v>0&&v<=60000)&&matches!(self.operation,Operation::Click{..}|Operation::Type{..}),
  }
 }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Decision {Approve,Deny}
pub struct Pending {
 pub local_nonce:String,
 pub request_id:String,
 pub descriptor:ElementDescriptor,
 pub operation:Operation,
 pub expires:Instant,
 decision:Option<Decision>,
}
impl Pending{
 pub fn from_job(job:Job,descriptor:ElementDescriptor,now:Instant)->Result<Self,String>{
  if !job.valid()||job.kind!=Kind::OwnerApproval{return Err("Invalid approval request".into());}
  let mut b=[0u8;24];OsRng.fill_bytes(&mut b);
  let local_nonce=b.iter().map(|x|format!("{x:02x}")).collect::<Vec<_>>().join("");
  Ok(Self{local_nonce,request_id:job.request_id.unwrap(),descriptor,operation:job.operation,
    expires:now+Duration::from_millis(job.owner_ttl.unwrap().saturating_sub(1500)),decision:None})
 }
 pub fn decide(&mut self,nonce:&str,decision:Decision,now:Instant)->Result<(),String>{
  if nonce!=self.local_nonce||now>=self.expires||self.decision.is_some(){return Err("Approval request is no longer active".into());}
  self.decision=Some(decision);Ok(())
 }
 pub fn outcome(&self,now:Instant)->Option<Decision>{
  if now>=self.expires{Some(Decision::Deny)}else{self.decision}
 }
}
#[cfg(test)]
mod tests{
 use super::*;
 use serde_json::json;
 fn job(kind:&str,op:serde_json::Value)->serde_json::Value{
  let mut j=json!({"id":"a".repeat(43),"kind":kind,"operation":op,"ttlMs":8000});
  if kind=="ownerApproval"{j["requestId"]=json!("b".repeat(43));j["ownerTTL"]=json!(60000);}
  j
 }
 #[test]fn remote_cannot_execute_mutation(){
  for op in [json!({"op":"click","element":1}),json!({"op":"type","element":1,"text":"hello"})]{
   assert!(!serde_json::from_value::<Job>(job("execute",op)).unwrap().valid());
  }
  assert!(serde_json::from_value::<Job>(job("execute",json!({"op":"inspect"}))).unwrap().valid());
  assert!(serde_json::from_value::<Job>(job("ownerApproval",json!({"op":"click","element":1}))).unwrap().valid());
 }
 #[test]fn strict_remote_schema(){
  let mut j=job("execute",json!({"op":"inspect"}));j["url"]=json!("https://evil.example");
  assert!(serde_json::from_value::<Job>(j).is_err());
  let mut j=job("execute",json!({"op":"inspect"}));j["ttlMs"]=json!(9000);
  assert!(!serde_json::from_value::<Job>(j).unwrap().valid());
  assert!(serde_json::from_value::<Job>(job("execute",json!({"op":"Runtime.evaluate"}))).is_err());
  let mut j=job("ownerApproval",json!({"op":"click","element":1}));
  j.as_object_mut().unwrap().remove("ownerTTL");j["ownerTtl"]=json!(60000);
  assert!(serde_json::from_value::<Job>(j).is_err());
 }
 #[test]fn decision_is_locally_minted_exact_and_one_time(){
  let n=Instant::now();let j=serde_json::from_value::<Job>(job("ownerApproval",json!({"op":"click","element":1}))).unwrap();
  let mut p=Pending::from_job(j,ElementDescriptor{role:"button".into(),name:"Apply".into()},n).unwrap();
  assert!(p.decide(&"b".repeat(43),Decision::Approve,n).is_err());
  let nonce=p.local_nonce.clone();p.decide(&nonce,Decision::Approve,n).unwrap();
  assert!(p.decide(&nonce,Decision::Approve,n).is_err());assert_eq!(p.outcome(n),Some(Decision::Approve));
  assert_eq!(p.outcome(n+Duration::from_secs(60)),Some(Decision::Deny));
 }
}
