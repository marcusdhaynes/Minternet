//! Isolated Windows owner-pinned companion process protocol. No Tauri command,
//! WebView injection, network listener, registry registration or browser grants.
//! Only tests can construct OwnerPin and LocalApproval until a trusted release
//! pin, secure process/handle launch and real browser-local UI are implemented.
//! The fixture waits on inherited stdin until Job Object assignment succeeds.
#![allow(dead_code)]
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{
    fs::{File,OpenOptions},io::{self,BufRead,BufReader,Read,Write},
    os::windows::{fs::OpenOptionsExt,io::AsRawHandle,process::CommandExt},
    path::{Path,PathBuf},process::{Child,ChildStdin,Command,Stdio},
    sync::mpsc,time::{Duration,Instant}
};
use windows::{core::PCWSTR,Win32::{Foundation::{CloseHandle,HANDLE},System::JobObjects::{
    AssignProcessToJobObject,CreateJobObjectW,SetInformationJobObject,
    JobObjectExtendedLimitInformation,JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
}}};
const DENIED:&str="Owner companion denied";
const MAX_FILE:u64=32*1024*1024;
const MAX_FRAME:usize=1024;
const MAX_GRANT:Duration=Duration::from_secs(600);
const CALL_TIMEOUT:Duration=Duration::from_secs(2);
const FILE_SHARE_READ:u32=1;
const CREATE_NO_WINDOW:u32=0x08000000;

/// Immutable independently trusted owner release pin; not read from the
/// companion's manifest or messages. No production constructor.
#[derive(Clone,PartialEq,Eq)]
pub(super) struct OwnerPin{
    release:String,sha256:String,path:PathBuf,
}
/// Local trusted-browser approval bound to exact independent pin. Not a
/// serde request/extension argument; no production constructor.
#[derive(Clone)]
pub(super) struct LocalApproval{
    pin:OwnerPin,expires:Instant,generation:String,
}
fn approval_valid(pin:&OwnerPin,approval:&LocalApproval,now:Instant)->bool{
    &approval.pin==pin&&approval.expires>now&&approval.expires.duration_since(now)<=MAX_GRANT&&
        approval.generation.len()==32&&approval.generation.bytes().all(|b|b.is_ascii_hexdigit())
}
fn verify_locked_file(pin:&OwnerPin)->Result<(PathBuf,File),String>{
    if pin.release.is_empty() || pin.release.len()>100 ||
        pin.sha256.len()!=64 || !pin.sha256.bytes().all(|b|b.is_ascii_hexdigit()) ||
        !pin.path.is_absolute() || !pin.path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("exe")){
        return Err(DENIED.into())
    }
    // Deny writable/delete sharing while hashing and throughout child life.
    // Production still requires ACL/reparse-point ancestor validation and
    // launched image verification under a suspended/atomic-job launch.
    let path=pin.path.canonicalize().map_err(|_|DENIED)?;
    let mut file=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&path).map_err(|_|DENIED)?;
    let meta=file.metadata().map_err(|_|DENIED)?;
    if !meta.is_file()||meta.len()==0||meta.len()>MAX_FILE{return Err(DENIED.into())}
    let mut first=[0u8;2];file.read_exact(&mut first).map_err(|_|DENIED)?;
    if &first!=b"MZ"{return Err(DENIED.into())}
    let mut hash=Sha256::new();hash.update(first);
    let mut block=[0u8;65536];let mut total=2u64;
    loop{
        let n=file.read(&mut block).map_err(|_|DENIED)?;if n==0{break}
        total=total.checked_add(n as u64).ok_or(DENIED)?;if total>MAX_FILE{return Err(DENIED.into())}
        hash.update(&block[..n]);
    }
    if total!=meta.len()||format!("{:x}",hash.finalize())!=pin.sha256.to_ascii_lowercase(){return Err(DENIED.into())}
    Ok((path,file))
}
#[derive(Clone,Copy)]
enum Op{Hello,Version,#[cfg(any(test,feature="owner-companion-ui-fixture"))] Read,#[cfg(any(test,feature="owner-companion-ui-fixture"))] OfferTab}
impl Op{fn name(self)->&'static str{match self{Self::Hello=>"hello",Self::Version=>"version",#[cfg(any(test,feature="owner-companion-ui-fixture"))] Self::Read=>"read",#[cfg(any(test,feature="owner-companion-ui-fixture"))] Self::OfferTab=>"offer-tab"}}}
#[derive(Serialize)]
struct Request<'a>{seq:u64,generation:&'a str,op:&'a str,#[serde(skip_serializing_if="Option::is_none")] tab:Option<&'a str>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply{seq:u64,generation:String,op:String,ok:bool,version:Option<String>,#[cfg(any(test,feature="owner-companion-ui-fixture"))] action:Option<FixtureAction>}
#[cfg(any(test,feature="owner-companion-ui-fixture"))]
#[derive(Debug,Deserialize,PartialEq,Eq)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub(super) enum FixtureAction{List,Activate{tab:String}}
enum Outcome{Hello,Version(String),#[cfg(any(test,feature="owner-companion-ui-fixture"))] Action(FixtureAction)}
fn read_frame<R:BufRead>(reader:&mut R)->Result<Option<Reply>,String>{
    let mut line=Vec::new();
    let n=reader.take((MAX_FRAME+1) as u64).read_until(b'\n',&mut line).map_err(|_|DENIED)?;
    if n==0{return Ok(None)}
    if n>MAX_FRAME||line.last()!=Some(&b'\n'){return Err(DENIED.into())}
    let reply=serde_json::from_slice::<Reply>(&line).map_err(|_|DENIED)?;
    Ok(Some(reply))
}
fn public_version(s:&str)->bool{
    !s.is_empty()&&s.len()<=32&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_'))
}
struct Job(isize);
impl Job{
    fn new()->Result<Self,String>{
        let job=unsafe{CreateJobObjectW(None,PCWSTR::null())}.map_err(|_|DENIED)?;
        let wrapped=Self(job.0 as isize);
        let mut info=JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe{SetInformationJobObject(job,JobObjectExtendedLimitInformation,&info as *const _ as _,std::mem::size_of_val(&info) as u32)}.map_err(|_|DENIED)?;
        Ok(wrapped)
    }
}
impl Drop for Job{fn drop(&mut self){let _=unsafe{CloseHandle(HANDLE(self.0 as _))};}}
/// Identified, process-bound transport. Its only protocol action beyond
/// handshake is a typed version request; never a command/URL/shell/path payload.
pub(super) struct Transport{
    pin:OwnerPin,approval:LocalApproval,job:Option<Job>,child:Child,input:Option<ChildStdin>,
    output:mpsc::Receiver<Result<Reply,String>>,seq:u64,revoked:bool,_locked_file:File,
}
impl Transport{
    /// Fixture launch only. Production requires independently verified owner
    /// manifest, native consent, atomic job/suspended restricted launch,
    /// handle inheritance allowlist and process-image identity proof.
    #[cfg(any(test,feature="owner-companion-ui-fixture"))]
    pub(super) fn spawn_fixture(pin:OwnerPin,approval:LocalApproval,mode:FixtureMode)->Result<Self,String>{
        if !approval_valid(&pin,&approval,Instant::now()){return Err(DENIED.into())}
        let (path,locked_file)=verify_locked_file(&pin)?;
        let job=Job::new()?;
        let mut cmd=Command::new(&path);
        cmd.arg("--owner-companion-fixture-v1").arg(mode.name())
            .current_dir(path.parent().ok_or(DENIED)?)
            .env_clear().creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Keep only OS runtime environment if required; never the user's app,
        // terminal environment, tokens, settings or vendor account variables.
        if let Some(root)=std::env::var_os("SystemRoot"){cmd.env("SystemRoot",root);}
        let mut child=cmd.spawn().map_err(|_|DENIED)?;
        // Fixture's first operation is a blocking stdin read. Host sends no
        // hello until supervised. This is not safe proof for arbitrary child.
        if unsafe{AssignProcessToJobObject(HANDLE(job.0 as _),HANDLE(child.as_raw_handle() as _))}.is_err(){
            let _=child.kill();let _=child.wait();return Err(DENIED.into())
        }
        let Some(input)=child.stdin.take()else{let _=child.kill();let _=child.wait();return Err(DENIED.into())};
        let Some(stdout)=child.stdout.take()else{let _=child.kill();let _=child.wait();return Err(DENIED.into())};
        let (tx,output)=mpsc::sync_channel(1);
        std::thread::spawn(move||{
            let mut reader=BufReader::new(stdout);
            loop{
                match read_frame(&mut reader){
                    Ok(Some(reply))=>{if tx.send(Ok(reply)).is_err(){break}}
                    Ok(None)=>break,
                    Err(_)=>{let _=tx.send(Err(DENIED.into()));break}
                }
            }
        });
        let mut session=Self{pin:pin.clone(),approval:approval.clone(),job:Some(job),child,input:Some(input),output,seq:0,revoked:false,_locked_file:locked_file};
        session.exchange(&pin,&approval,Op::Hello,None,Instant::now())?;
        Ok(session)
    }
    fn exchange(&mut self,pin:&OwnerPin,approval:&LocalApproval,op:Op,tab:Option<&str>,now:Instant)->Result<Outcome,String>{
        let result=(||{
            if self.revoked||self.pin!=*pin||self.approval.generation!=approval.generation||
                self.approval.expires!=approval.expires||!approval_valid(pin,approval,now)||
                self.child.try_wait().map_err(|_|DENIED)?.is_some(){return Err(DENIED.into())}
            self.seq=self.seq.checked_add(1).ok_or(DENIED)?;
            let seq=self.seq;
            let request=Request{seq,generation:&self.approval.generation,op:op.name(),tab};
            let mut bytes=serde_json::to_vec(&request).map_err(|_|DENIED)?;
            bytes.push(b'\n');if bytes.len()>MAX_FRAME{return Err(DENIED.into())}
            let input=self.input.as_mut().ok_or(DENIED)?;
            input.write_all(&bytes).and_then(|_|input.flush()).map_err(|_|DENIED)?;
            let reply=self.output.recv_timeout(CALL_TIMEOUT).map_err(|_|DENIED)??;
            if reply.seq!=seq||reply.generation!=self.approval.generation||reply.op!=op.name()||!reply.ok{return Err(DENIED.into())}
            #[cfg(any(test,feature="owner-companion-ui-fixture"))]
            let outcome=match(op,reply.version,reply.action){
                (Op::Hello,None,None)=>Ok(Outcome::Hello),
                (Op::Version,Some(v),None)if public_version(&v)=>Ok(Outcome::Version(v)),
                (Op::Read,None,Some(FixtureAction::List))=>Ok(Outcome::Action(FixtureAction::List)),
                (Op::OfferTab,None,Some(FixtureAction::Activate{tab}))if tab.len()==32&&tab.bytes().all(|b|b.is_ascii_hexdigit())=>Ok(Outcome::Action(FixtureAction::Activate{tab})),
                _=>Err(DENIED.into())
            };
            #[cfg(not(any(test,feature="owner-companion-ui-fixture")))]
            let outcome=match(op,reply.version){
                (Op::Hello,None)=>Ok(Outcome::Hello),
                (Op::Version,Some(v))if public_version(&v)=>Ok(Outcome::Version(v)),
                _=>Err(DENIED.into())
            };
            outcome
        })();
        if result.is_err(){self.revoke()}
        result
    }
    pub(super) fn version(&mut self,pin:&OwnerPin,approval:&LocalApproval,now:Instant)->Result<String,String>{
        match self.exchange(pin,approval,Op::Version,None,now)?{Outcome::Version(v)=>Ok(v),_=>{self.revoke();Err(DENIED.into())}}
    }
    /// Synthetic protocol extensions: fixed read request and one opaque tab
    /// offered by browser-owned model. No page content, paths, URL or commands.
    #[cfg(any(test,feature="owner-companion-ui-fixture"))]
    pub(super) fn request_read(&mut self,pin:&OwnerPin,approval:&LocalApproval)->Result<FixtureAction,String>{
        match self.exchange(pin,approval,Op::Read,None,Instant::now())?{Outcome::Action(a)=>Ok(a),_=>{self.revoke();Err(DENIED.into())}}
    }
    #[cfg(any(test,feature="owner-companion-ui-fixture"))]
    pub(super) fn offer_tab(&mut self,pin:&OwnerPin,approval:&LocalApproval,tab:&str)->Result<FixtureAction,String>{
        if tab.len()!=32||!tab.bytes().all(|b|b.is_ascii_hexdigit()){self.revoke();return Err(DENIED.into())}
        match self.exchange(pin,approval,Op::OfferTab,Some(tab),Instant::now())?{Outcome::Action(a)=>Ok(a),_=>{self.revoke();Err(DENIED.into())}}
    }
    pub(super) fn revoke(&mut self){
        if self.revoked{return}
        self.revoked=true;
        self.input.take();
        self.job.take(); // close -> kill supervised process tree
        let _=self.child.kill();
        let _=self.child.wait();
    }
}
impl Drop for Transport{fn drop(&mut self){self.revoke()}}
#[cfg(any(test,feature="owner-companion-ui-fixture"))]
#[derive(Clone,Copy)]
pub(super) enum FixtureMode{Normal,WrongSeq,Oversize,Timeout,Crash,UnexpectedField,Integrated,BogusTarget}
#[cfg(any(test,feature="owner-companion-ui-fixture"))]
impl FixtureMode{fn name(self)->&'static str{match self{Self::Normal=>"normal",Self::WrongSeq=>"wrong-seq",Self::Oversize=>"oversize",Self::Timeout=>"timeout",Self::Crash=>"crash",Self::UnexpectedField=>"unexpected-field",Self::Integrated=>"integrated",Self::BogusTarget=>"bogus-target"}}}
#[cfg(any(test,feature="owner-companion-ui-fixture"))]
pub(super) fn integrated_fixture_approval()->(OwnerPin,LocalApproval,String,String){
    let path=PathBuf::from(std::env::var_os("MINTERNET_OWNER_FIXTURE").expect("Reviewed fixture binary required"));
    let sha256=std::env::var("MINTERNET_OWNER_FIXTURE_SHA256").expect("Independent workflow pin required");
    let pin=OwnerPin{release:"fixture-v1".into(),sha256:sha256.clone(),path};
    let generation=super::new_sync_id();
    let approval=LocalApproval{pin:pin.clone(),expires:Instant::now()+MAX_GRANT,generation:generation.clone()};
    (pin,approval,sha256,generation)
}
#[cfg(test)]
mod tests{
    use super::*;
    fn fixture()->(OwnerPin,LocalApproval){
        let path=PathBuf::from(std::env::var_os("MINTERNET_OWNER_FIXTURE").expect("Reviewed fixture binary required"));
        let sha256=std::env::var("MINTERNET_OWNER_FIXTURE_SHA256").expect("Independent workflow pin required");
        let pin=OwnerPin{release:"fixture-v1".into(),sha256,path};
        let approval=LocalApproval{pin:pin.clone(),expires:Instant::now()+MAX_GRANT,generation:super::super::new_sync_id()};
        (pin,approval)
    }
    #[test]fn approved_exact_pin_and_private_protocol_revoke_kills_child(){
        let(pin,approval)=fixture();
        let mut t=Transport::spawn_fixture(pin.clone(),approval.clone(),FixtureMode::Normal).unwrap();
        assert_eq!(t.version(&pin,&approval,Instant::now()).unwrap(),"fixture-1.0");
        assert_eq!(t.version(&pin,&approval,Instant::now()).unwrap(),"fixture-1.0");
        t.revoke();
        assert!(t.child.try_wait().unwrap().is_some());
        assert!(t.version(&pin,&approval,Instant::now()).is_err());
    }
    #[test]fn tampered_pin_or_expired_approval_never_launches(){
        let(pin,mut approval)=fixture();let mut bad=pin.clone();bad.sha256="0".repeat(64);
        assert!(Transport::spawn_fixture(bad.clone(),approval.clone(),FixtureMode::Normal).is_err());
        approval.pin=bad.clone();assert!(Transport::spawn_fixture(bad,approval.clone(),FixtureMode::Normal).is_err());
        approval.pin=pin.clone();approval.expires=Instant::now();
        assert!(Transport::spawn_fixture(pin,approval,FixtureMode::Normal).is_err());
    }
    #[test]fn wrong_sequence_oversize_unknown_fields_fail_closed(){
        for mode in [FixtureMode::WrongSeq,FixtureMode::Oversize,FixtureMode::UnexpectedField]{
            let(pin,approval)=fixture();
            let mut t=Transport::spawn_fixture(pin.clone(),approval.clone(),mode).unwrap();
            assert!(t.version(&pin,&approval,Instant::now()).is_err());assert!(t.revoked);assert!(t.child.try_wait().unwrap().is_some());
        }
    }
    #[test]fn child_timeout_and_crash_revoke(){
        for mode in [FixtureMode::Timeout,FixtureMode::Crash]{
            let(pin,approval)=fixture();
            let mut t=Transport::spawn_fixture(pin.clone(),approval.clone(),mode).unwrap();
            assert!(t.version(&pin,&approval,Instant::now()).is_err());assert!(t.revoked);assert!(t.child.try_wait().unwrap().is_some());
        }
    }
    #[test]fn owner_generation_change_and_expiry_revoke(){
        let(pin,approval)=fixture();let mut t=Transport::spawn_fixture(pin.clone(),approval.clone(),FixtureMode::Normal).unwrap();
        let mut changed=approval.clone();changed.generation=super::super::new_sync_id();
        assert!(t.version(&pin,&changed,Instant::now()).is_err());assert!(t.revoked);
        let mut t=Transport::spawn_fixture(pin.clone(),approval.clone(),FixtureMode::Normal).unwrap();
        assert!(t.version(&pin,&approval,approval.expires).is_err());assert!(t.revoked);
    }
}
