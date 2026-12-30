//! Local, memory-only grant model. No transport, credentials or browser code
//! execution. The browser must repeat target validation at native dispatch.
use std::collections::HashMap;
use std::time::{Duration,Instant};
use rand::{rngs::OsRng,RngCore};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Target {
    pub tab:u32,
    pub controller:String,
    pub url:String,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode { Read, Interact }
#[derive(Clone,Debug,Deserialize,Serialize,PartialEq,Eq)]
#[serde(tag="op",rename_all="lowercase",deny_unknown_fields)]
pub enum Operation {
    Inspect {},
    Click { element:i64 },
    Type { element:i64,text:String },
    Scroll { #[serde(rename="deltaY")] delta_y:i32 },
}
impl Operation {
    pub fn valid(&self)->bool {
        match self {
            Self::Inspect{..}=>true,
            Self::Click{element}=>*element>0,
            Self::Type{element,text}=>*element>0&&!text.is_empty()&&text.len()<=2048&&!text.chars().any(char::is_control),
            Self::Scroll{delta_y}=>(*delta_y!=0)&&(-1200..=1200).contains(delta_y),
        }
    }
    fn element(&self)->Option<i64>{
        match self {Self::Click{element}|Self::Type{element,..}=>Some(*element),_=>None}
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct ElementDescriptor {pub role:String,pub name:String}

pub fn eligible_https(scheme:&str,host:&str,credentials:bool)->bool{
    scheme=="https"&&!credentials&&!host.is_empty()&&host!="localhost"&&
        !host.ends_with(".localhost")&&!host.ends_with(".onion")&&!host.ends_with(".local")&&
        host.trim_matches(['[',']']).parse::<std::net::IpAddr>().is_err()
}
pub fn sensitive(value:&str)->bool{
    let s=value.to_ascii_lowercase();
    ["password","passcode","passphrase","pass phrase","one-time","one time","otp","verification code",
     "credit card","card number","cvv","cvc","security code","social security","secret","token",
     "pin code","cc-","private key","recovery phrase","mnemonic","auth code"]
     .iter().any(|word|s.contains(word))
}
pub fn project_accessibility(reply:&Value)->(Value,HashMap<i64,ElementDescriptor>){
    let mut elements=Vec::new();let mut nodes=HashMap::new();
    for n in reply.get("nodes").and_then(Value::as_array).into_iter().flatten(){
        if n.get("ignored").and_then(Value::as_bool)==Some(true)||elements.len()>=200{continue;}
        let Some(id)=n.get("backendDOMNodeId").and_then(Value::as_i64).filter(|i|*i>0)else{continue};
        let role=n.pointer("/role/value").and_then(Value::as_str).unwrap_or("");
        if !matches!(role,"button"|"link"|"textbox"|"searchbox"|"checkbox"|"radio"|"combobox"|"slider"|"switch"|"tab"|"menuitem"|"option"){continue;}
        let label=n.pointer("/name/value").and_then(Value::as_str).unwrap_or("").trim();
        // Do not truncate a label used in approval: two apparently identical
        // truncated labels could authorize a different control.
        if label.is_empty()||label.chars().count()>160||label.chars().any(char::is_control)||sensitive(label){continue;}
        let denied=n.get("properties").and_then(Value::as_array).into_iter().flatten().any(|p|
            matches!(p.get("name").and_then(Value::as_str),Some("disabled"|"hidden"|"protected"))&&p.pointer("/value/value").and_then(Value::as_bool)==Some(true));
        if denied||nodes.contains_key(&id){continue;}
        let name=label.to_owned();
        nodes.insert(id,ElementDescriptor{role:role.into(),name:name.clone()});
        elements.push(json!({"id":id,"role":role,"name":name}));
    }
    (json!({"elements":elements}),nodes)
}
pub fn validate_node(reply:&Value,id:i64,typing:bool)->Result<(),String>{
    let n=reply.get("node").ok_or("Element disappeared")?;
    if n.get("backendNodeId").and_then(Value::as_i64)!=Some(id){return Err("Element changed".into());}
    let attrs=n.get("attributes").and_then(Value::as_array).ok_or("Element lacks attributes")?;
    if attrs.len()%2!=0{return Err("Invalid element attributes".into());}
    let mut field_type="text";
    for pair in attrs.chunks_exact(2){
        let name=pair[0].as_str().ok_or("Invalid element attributes")?;
        let value=pair[1].as_str().ok_or("Invalid element attributes")?;
        if matches!(name,"disabled"|"hidden"|"inert")||
            (matches!(name,"aria-hidden"|"aria-disabled")&&value=="true")||
            (name=="readonly"&&typing)||
            (matches!(name,"type"|"autocomplete"|"name"|"id"|"aria-label"|"placeholder")&&sensitive(value)){
            return Err("Element not eligible".into());
        }
        if name=="type"{field_type=value;}
    }
    if typing&&(!matches!(n.get("nodeName").and_then(Value::as_str),Some("INPUT"|"TEXTAREA"))||
        !matches!(field_type,"text"|"search")){
        return Err("Only ordinary text and search fields are eligible".into());
    }
    Ok(())
}

struct Approval { key:String, operation:Operation,expires:Instant }
struct Session {
    key:String,
    target:Target,
    mode:Mode,
    expires:Instant,
    elements:HashMap<i64,ElementDescriptor>,
    approval:Option<Approval>,
}
#[derive(Default)]
pub struct Gate { session:Option<Session>, busy:bool }
fn token()->String {
    let mut b=[0u8;32];
    OsRng.fill_bytes(&mut b);
    b.iter().map(|x|format!("{x:02x}")).collect::<Vec<_>>().join("")
}
fn key_eq(a:&str,b:&str)->bool{
    if a.len()!=64||b.len()!=64{return false;}
    a.bytes().zip(b.bytes()).fold(0u8,|acc,(x,y)|acc|(x^y))==0
}
impl Gate {
    pub fn revoke(&mut self){ self.session=None; }
    pub fn revoke_tab(&mut self,id:u32){
        if self.session.as_ref().is_some_and(|s|s.target.tab==id){self.revoke();}
    }
    pub fn revoke_unless(&mut self,target:Option<&Target>){
        if self.session.as_ref().is_some_and(|s|Some(&s.target)!=target){self.revoke();}
    }
    pub fn grant(&mut self,target:Target,mode:Mode,now:Instant)->Result<String,String>{
        if self.busy{return Err("Another agent operation is finishing".into());}
        let key=token();
        self.session=Some(Session{key:key.clone(),target,mode,
            expires:now+Duration::from_secs(300),elements:HashMap::new(),approval:None});
        Ok(key)
    }
    fn check(&mut self,key:&str,target:&Target,now:Instant)->Result<&mut Session,String>{
        let Some(s)=self.session.as_ref() else{return Err("No active permission".into());};
        if !key_eq(key,&s.key){return Err("No active permission".into());}
        if &s.target!=target||now>=s.expires{
            self.revoke();
            return Err("Tab or document changed; sharing ended".into());
        }
        self.session.as_mut().ok_or("No active permission".into())
    }
    // Local device worker can check its existing grant without reading page
    // contents or minting approval. No remote tool exposes this method.
    pub fn validate_session(&mut self,key:&str,target:&Target,now:Instant)->Result<(),String>{
        self.check(key,target,now).map(|_|())
    }
    pub fn preview_approval(&mut self,key:&str,target:&Target,op:&Operation,now:Instant)->Result<ElementDescriptor,String>{
        if self.busy{return Err("Another agent operation is finishing".into());}
        let s=self.check(key,target,now)?;
        if !op.valid()||s.mode!=Mode::Interact{return Err("Action not eligible for approval".into());}
        op.element().and_then(|id|s.elements.get(&id).cloned()).ok_or("Inspect the current control before requesting approval".into())
    }
    pub fn approve(&mut self,key:&str,target:&Target,op:Operation,now:Instant)->Result<String,String>{
        if self.busy{return Err("Another agent operation is finishing".into());}
        let s=self.check(key,target,now)?;
        if !op.valid()||s.mode!=Mode::Interact||!op.element().is_some_and(|id|s.elements.contains_key(&id)){
            return Err("Action not eligible for approval".into());
        }
        let nonce=token();
        s.approval=Some(Approval{key:nonce.clone(),operation:op,expires:now+Duration::from_secs(15)});
        Ok(nonce)
    }
    pub fn begin(&mut self,key:&str,target:&Target,op:&Operation,approval:Option<&str>,now:Instant)->Result<Option<ElementDescriptor>,String>{
        if self.busy{return Err("Another agent operation is finishing".into());}
        if !op.valid(){return Err("Invalid agent operation".into());}
        let s=self.check(key,target,now)?;
        if matches!(op,Operation::Scroll{..})&&s.mode!=Mode::Interact{return Err("Interaction not granted".into());}
        if let Some(id)=op.element(){
            let approved=s.approval.take().is_some_and(|a|
                approval.is_some_and(|k|key_eq(k,&a.key))&&now<a.expires&&a.operation==*op);
            if s.mode!=Mode::Interact||!s.elements.contains_key(&id)||!approved{return Err("Exact local approval required".into());}
        }
        // Pin the exact visible label and role presented during approval.
        let descriptor=op.element().and_then(|id|s.elements.get(&id).cloned());
        s.elements.clear();s.approval=None;
        self.busy=true;
        Ok(descriptor)
    }
    pub fn validate_dispatch(&mut self,key:&str,current:&Target,now:Instant)->Result<(),String>{
        if !self.busy{return Err("No operation in flight".into());}
        self.check(key,current,now).map(|_|())
    }
    pub fn finish(&mut self,key:&str,target:&Target,now:Instant,nodes:Option<HashMap<i64,ElementDescriptor>>)->Result<(),String>{
        let result=self.validate_dispatch(key,target,now);
        if result.is_ok(){
            if let Some(s)=self.session.as_mut(){s.elements=nodes.unwrap_or_default();}
        }
        self.busy=false;
        result
    }
    pub fn fail(&mut self){self.busy=false;self.revoke();}
}
#[cfg(test)]
mod tests{
 use super::*;
 fn descriptors()->HashMap<i64,ElementDescriptor>{[(1,ElementDescriptor{role:"button".into(),name:"Apply".into()})].into_iter().collect()}
 fn target()->Target{Target{tab:1,controller:"tab-1".into(),url:"https://example.com/".into()}}
 #[test]fn read_and_mutation(){
  let n=Instant::now();let mut g=Gate::default();let t=target();let k=g.grant(t.clone(),Mode::Read,n).unwrap();
  assert!(g.begin(&k,&t,&Operation::Scroll{delta_y:100},None,n).is_err());
  g.begin(&k,&t,&Operation::Inspect{},None,n).unwrap();g.finish(&k,&t,n,Some(descriptors())).unwrap();
  assert!(g.approve(&k,&t,Operation::Click{element:1},n).is_err());
 }
 #[test]fn only_exact_one_time_approval(){
  let n=Instant::now();let mut g=Gate::default();let t=target();let k=g.grant(t.clone(),Mode::Interact,n).unwrap();
  g.begin(&k,&t,&Operation::Inspect{},None,n).unwrap();g.finish(&k,&t,n,Some(descriptors())).unwrap();
  let op=Operation::Click{element:1};let a=g.approve(&k,&t,op.clone(),n).unwrap();
  assert!(g.begin(&k,&t,&Operation::Click{element:2},Some(&a),n).is_err());
  assert!(g.begin(&k,&t,&op,Some(&a),n).is_err());
  let a=g.approve(&k,&t,op.clone(),n).unwrap();
  assert_eq!(g.begin(&k,&t,&op,Some(&a),n).unwrap().unwrap().name,"Apply");g.finish(&k,&t,n,None).unwrap();
  assert!(g.begin(&k,&t,&op,Some(&a),n).is_err());
 }
 #[test]fn no_cross_document_or_inflight_regrant(){
  let n=Instant::now();let mut g=Gate::default();let t=target();let k=g.grant(t.clone(),Mode::Read,n).unwrap();
  g.begin(&k,&t,&Operation::Inspect{},None,n).unwrap();
  let mut other=t.clone();other.url.push_str("changed");
  assert!(g.validate_dispatch(&k,&other,n).is_err());
  assert!(g.grant(t.clone(),Mode::Read,n).is_err());
  assert!(g.finish(&k,&t,n,None).is_err());
  let fresh=g.grant(t.clone(),Mode::Read,n).unwrap();assert_ne!(k,fresh);
  g.revoke_tab(1);assert!(g.begin(&fresh,&t,&Operation::Inspect{},None,n).is_err());
 }
 #[test]fn timeout_and_navigation_barrier(){
  let n=Instant::now();let mut g=Gate::default();let t=target();let k=g.grant(t.clone(),Mode::Interact,n).unwrap();
  g.begin(&k,&t,&Operation::Inspect{},None,n).unwrap();g.revoke_unless(None);
  assert!(g.finish(&k,&t,n,None).is_err());
  let k=g.grant(t.clone(),Mode::Read,n).unwrap();assert!(g.begin(&k,&t,&Operation::Inspect{},None,n+Duration::from_secs(300)).is_err());
 }
 #[test]fn strict_schema(){
  for invalid in [
   r#"{"op":"inspect","tabId":1}"#,r#"{"op":"Runtime.evaluate"}"#,
   r#"{"op":"click","element":1,"script":"alert(1)"}"#]{
   assert!(serde_json::from_str::<Operation>(invalid).is_err());
  }
  assert!(!Operation::Scroll{delta_y:1201}.valid());
  assert!(!Operation::Type{element:1,text:"a\u{0}b".into()}.valid());
 }
 #[test]fn only_ordinary_https_sites(){
  assert!(eligible_https("https","example.com",false));
  for host in ["localhost","tauri.localhost","test.onion","192.168.1.10","[::1]","foo.local",""]{
   assert!(!eligible_https("https",host,false),"{host}");
  }
  assert!(!eligible_https("http","example.com",false));assert!(!eligible_https("https","example.com",true));
 }
 #[test]fn projection_drops_values_sensitive_and_ambiguous_labels(){
  let long="x".repeat(161);
  let r=json!({"nodes":[
   {"backendDOMNodeId":1,"role":{"value":"button"},"name":{"value":"Apply"},"value":{"value":"private-data"}},
   {"backendDOMNodeId":2,"role":{"value":"textbox"},"name":{"value":"Password"},"value":{"value":"secret-value"}},
   {"backendDOMNodeId":3,"role":{"value":"button"},"name":{"value":long}},
   {"backendDOMNodeId":4,"role":{"value":"button"},"name":{"value":"Hidden"},"properties":[{"name":"hidden","value":{"value":true}}]},
   {"backendDOMNodeId":5,"role":{"value":"textbox"},"name":{"value":"Recovery phrase"}}]});
  let (value,nodes)=project_accessibility(&r);
  assert_eq!(nodes.len(),1);assert_eq!(nodes.get(&1).unwrap().name,"Apply");
  let text=value.to_string();assert!(!text.contains("private-data")&&!text.contains("secret-value"));
 }
 #[test]fn type_requires_actual_nonsensitive_editable_control(){
  let field=|a:Value|json!({"node":{"backendNodeId":1,"nodeName":"INPUT","attributes":a}});
  assert!(validate_node(&field(json!(["type","text"])),1,true).is_ok());
  for a in [json!(["type","password"]),json!(["type","text","autocomplete","one-time-code"]),
   json!(["type","text","id","private key"]),json!(["type","text","readonly",""]),json!(["type"])]{
   assert!(validate_node(&field(a),1,true).is_err());
  }
  assert!(validate_node(&field(json!(["type","text"])),2,true).is_err());
 }

 #[test]fn preview_is_not_an_approval(){
  let n=Instant::now();let mut g=Gate::default();let t=target();let k=g.grant(t.clone(),Mode::Interact,n).unwrap();
  g.begin(&k,&t,&Operation::Inspect{},None,n).unwrap();g.finish(&k,&t,n,Some(descriptors())).unwrap();
  let op=Operation::Click{element:1};
  assert_eq!(g.preview_approval(&k,&t,&op,n).unwrap().name,"Apply");
  assert!(g.begin(&k,&t,&op,None,n).is_err());
  assert!(g.validate_session(&k,&t,n).is_ok());
  g.revoke();assert!(g.validate_session(&k,&t,n).is_err());
 }

}
