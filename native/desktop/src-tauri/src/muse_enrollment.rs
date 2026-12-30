//! Opt-in native Muse setup qualification. Only trusted chrome invokes these
//! actions. The device code and pairing keys stay native, and a separate
//! verified owner web flow authorizes enrollment. No service is enabled in
//! ordinary builds. This module never reads arbitrary browser data.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD,Engine};
use rand::{rngs::OsRng,RngCore};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{io::Read,time::{Duration,Instant}};
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;
use zeroize::Zeroizing;
const ORIGIN:&str="https://minternet-relay.somniel.com";
const MUSE:&str="https://muse.ai/";
pub fn available()->bool{
    option_env!("MINTERNET_MUSE_ENROLLMENT_ORIGIN")==Some(ORIGIN)&&
    option_env!("MINTERNET_AGENT_RELAY_ORIGIN")==Some(ORIGIN)
}
fn key()->Zeroizing<String>{let mut b=[0u8;32];OsRng.fill_bytes(&mut b);let k=URL_SAFE_NO_PAD.encode(b);use zeroize::Zeroize;b.zeroize();Zeroizing::new(k)}
fn digest(k:&str)->String{Sha256::digest(k.as_bytes()).iter().map(|b|format!("{b:02x}")).collect()}
fn valid(k:&str)->bool{k.len()==43&&k.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_')}
fn user_code(k:&str)->bool{k.len()==8&&k.bytes().all(|b|b.is_ascii_uppercase()||b.is_ascii_digit())}
fn post(path:&str,bearer:Option<&str>,body:Value)->Result<Value,String>{
    if !available()||!matches!(path,"/v1/enrollment/start"|"/v1/enrollment/device-pair"|"/v1/enrollment/poll"|"/v1/enrollment/device-status"|"/v1/enrollment/device-disconnect"){return Err("Muse setup unavailable".into());}
    let client=ureq::AgentBuilder::new().redirects(0).timeout_connect(Duration::from_secs(3)).timeout_read(Duration::from_secs(4)).timeout_write(Duration::from_secs(3)).build();
    let mut req=client.post(&format!("{ORIGIN}{path}")).set("Content-Type","application/json");
    let auth=bearer.map(|k|Zeroizing::new(format!("Bearer {k}")));
    if let Some(ref a)=auth{req=req.set("Authorization",a.as_str());}
    let res=req.send_json(body).map_err(|_|"Connection unavailable; try again")?;
    let mut response=Vec::new();res.into_reader().take(8193).read_to_end(&mut response).map_err(|_|"Invalid connection response")?;
    if response.len()>8192{return Err("Connection response too large".into());}
    serde_json::from_slice(&response).map_err(|_|"Invalid connection response".into())
}
struct Pending{
    device_code:Zeroizing<String>,device_key:Zeroizing<String>,connector_key:Zeroizing<String>,
    deadline:Instant,next_poll:Instant,
}
#[derive(Default)]
pub struct Enrollment{pending:Option<Pending>,connector:Option<Zeroizing<String>>}
impl Enrollment{
    pub fn begin(&mut self)->Result<Value,String>{
        if !available(){return Err("Muse setup unavailable".into());}
        if self.pending.is_some()||super::saved_key(ORIGIN)?.is_some(){return Err("Finish or disconnect existing Muse setup".into());}
        let device_key=key();let connector_key=key();
        // Optional isolated qualification mode: prove local device possession
        // directly, then require the separate official Muse connector proof.
        // No extra Somniel account or separate website sign-in.
        if option_env!("MINTERNET_MUSE_SETUP_MODE")==Some("device-first"){
            let r=post("/v1/enrollment/device-pair",Some(&device_key),json!({"connectorDigest":digest(&connector_key)}))?;
            if r["paired"].as_bool()!=Some(true){return Err("Device pairing not confirmed".into());}
            if let Err(e)=super::remember_key(ORIGIN,&device_key){
                let _=post("/v1/enrollment/device-disconnect",Some(&device_key),json!({}));return Err(e);
            }
            self.connector=Some(connector_key);
            return Ok(json!({"providerUrl":MUSE}));
        }
        let response=post("/v1/enrollment/start",None,json!({"deviceDigest":digest(&device_key),"connectorDigest":digest(&connector_key)}))?;
        let code=response["deviceCode"].as_str().filter(|k|valid(k)).ok_or("Invalid connection code")?;
        let displayed=response["userCode"].as_str().filter(|k|user_code(k)).ok_or("Invalid approval code")?;
        // Never navigate to a server-provided URL; construct only the pinned
        // verification URL with a strictly validated inert short code.
        let seconds=response["expiresInSeconds"].as_u64().filter(|n|*n<=300&&*n>=60).ok_or("Invalid approval duration")?;
        let now=Instant::now();
        self.pending=Some(Pending{device_code:Zeroizing::new(code.to_owned()),device_key,connector_key,deadline:now+Duration::from_secs(seconds),next_poll:now+Duration::from_secs(3)});
        Ok(json!({"verificationUrl":format!("{ORIGIN}/connect?code={displayed}")}))
    }
    pub fn status(&mut self)->Result<Value,String>{
        if !available(){return Ok(json!({"available":false}));}
        if let Some(p)=&mut self.pending{
            let now=Instant::now();
            if now>=p.deadline{self.pending=None;return Ok(json!({"available":true,"state":"unpaired","notice":"Connection approval expired"}));}
            if now<p.next_poll{return Ok(json!({"available":true,"state":"approving"}));}
            p.next_poll=now+Duration::from_secs(3);
            let r=post("/v1/enrollment/poll",None,json!({"deviceCode":p.device_code.as_str()}))?;
            if r["approved"].as_bool()!=Some(true){return Ok(json!({"available":true,"state":"approving"}));}
            let p=self.pending.take().ok_or("Connection unavailable")?;
            // Do not expose either secret to page JavaScript. Store only the
            // device role in Windows Credential Manager; the connector role
            // remains memory-only until the user chooses Copy.
            if let Err(e)=super::remember_key(ORIGIN,&p.device_key){
                let _=post("/v1/enrollment/device-disconnect",Some(&p.device_key),json!({}));return Err(e);
            }
            self.connector=Some(p.connector_key);
        }
        if self.connector.is_some(){return Ok(json!({"available":true,"state":"linking","copyAvailable":true}));}
        if let Some(device)=super::saved_key(ORIGIN)?{
            let r=post("/v1/enrollment/device-status",Some(&device),json!({}))?;
            return Ok(json!({"available":true,"state":if r["connectorConfirmed"].as_bool()==Some(true){"paired"}else{"linking"},"copyAvailable":false}));
        }
        Ok(json!({"available":true,"state":"unpaired"}))
    }
    pub fn copy(&mut self,app:&AppHandle)->Result<Value,String>{
        let k=self.connector.as_ref().ok_or("Connection key is no longer available")?;
        app.clipboard().write_text(k.as_str()).map_err(|_|"Could not copy connection key")?;
        self.connector=None;
        Ok(json!({"ok":true,"providerUrl":MUSE}))
    }
    pub fn disconnect(&mut self)->Result<Value,String>{
        self.pending=None;self.connector=None;
        if let Some(device)=super::saved_key(ORIGIN)?{
            let r=post("/v1/enrollment/device-disconnect",Some(&device),json!({}));
            // On network failure retain the device credential so revocation
            // can be retried, but action caller already ended local sharing.
            let r=r?;if r["disconnected"].as_bool()!=Some(true){return Err("Relay did not confirm disconnection".into());}
            crate::device_secrets::remove("agent-relay")?;
        }
        Ok(json!({"ok":true}))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn role_key_digests_and_approval_code(){let a=key();let b=key();assert!(valid(&a));assert_ne!(*a,*b);assert_eq!(digest(&a).len(),64);assert!(user_code("A1B2C3D4"));assert!(!user_code("A1&2C3D4"));assert!(!user_code("a1b2c3d4"));}
}
