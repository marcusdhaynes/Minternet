//! Windows hosted test-only atomic owner-pinned launch qualification.
//! No production constructor, Tauri registration, arbitrary command, profile,
//! shell, external service or executable supplied by a web page.
#![cfg(all(test,windows))]
use sha2::{Digest,Sha256};
use std::{ffi::{OsString,c_void},fs::{File,OpenOptions},io::{BufRead,BufReader,Read,Write},
    mem::{size_of,zeroed},os::windows::{ffi::{OsStrExt,OsStringExt},fs::OpenOptionsExt,io::{AsRawHandle,FromRawHandle}},
    path::{Path,PathBuf},ptr::{null,null_mut},sync::mpsc,time::{Duration,Instant}};
use windows_sys::Win32::{
    Foundation::{CloseHandle,GetLastError,HANDLE,INVALID_HANDLE_VALUE,SetHandleInformation,HANDLE_FLAG_INHERIT,WAIT_OBJECT_0,WAIT_TIMEOUT},
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{GetFileInformationByHandle,BY_HANDLE_FILE_INFORMATION},
    System::{Pipes::{CreatePipe,PeekNamedPipe},JobObjects::{
        CreateJobObjectW,SetInformationJobObject,IsProcessInJob,JobObjectExtendedLimitInformation,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION,JOB_OBJECT_LIMIT_ACTIVE_PROCESS,JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE},
        Threading::{CreateProcessW,CreateEventW,DeleteProcThreadAttributeList,InitializeProcThreadAttributeList,
            UpdateProcThreadAttribute,QueryFullProcessImageNameW,ResumeThread,TerminateProcess,WaitForSingleObject,
            STARTUPINFOEXW,STARTF_USESTDHANDLES,PROCESS_INFORMATION,LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,PROC_THREAD_ATTRIBUTE_JOB_LIST,
            CREATE_SUSPENDED,CREATE_NO_WINDOW,CREATE_UNICODE_ENVIRONMENT,EXTENDED_STARTUPINFO_PRESENT}}
};
const TIMEOUT:u32=5000;
const FILE_SHARE_READ:u32=1;
const MAX_SIZE:u64=32*1024*1024;
fn err(stage:&str)->String{format!("{stage}: Win32 {}",unsafe{GetLastError()})}
fn check(ok:i32,stage:&str)->Result<(),String>{if ok!=0{Ok(())}else{Err(err(stage))}}
struct Handle(HANDLE);
impl Handle{
    fn new(h:HANDLE,stage:&str)->Result<Self,String>{if h.is_null()||h==INVALID_HANDLE_VALUE{Err(err(stage))}else{Ok(Self(h))}}
    fn file(mut self)->File{let raw=self.0;self.0=null_mut();unsafe{File::from_raw_handle(raw)}}
}
impl Drop for Handle{fn drop(&mut self){if !self.0.is_null()&&self.0!=INVALID_HANDLE_VALUE{unsafe{CloseHandle(self.0);}}}}
fn attrs()->SECURITY_ATTRIBUTES{SECURITY_ATTRIBUTES{nLength:size_of::<SECURITY_ATTRIBUTES>() as u32,lpSecurityDescriptor:null_mut(),bInheritHandle:1}}
fn pipe(child_reads:bool)->Result<(Handle,Handle),String>{
    let(mut read,mut write)=(null_mut(),null_mut());
    check(unsafe{CreatePipe(&mut read,&mut write,&attrs(),4096)},"create-pipe")?;
    let r=Handle::new(read,"pipe-read")?;let w=Handle::new(write,"pipe-write")?;
    // Parent end is never inheritable. Only the exact opposite endpoint is
    // placed in PROC_THREAD_ATTRIBUTE_HANDLE_LIST.
    let parent=if child_reads{w.0}else{r.0};
    check(unsafe{SetHandleInformation(parent,HANDLE_FLAG_INHERIT,0)},"clear-parent-inherit")?;
    Ok(if child_reads{(w,r)}else{(r,w)})
}
struct AttrList{_storage:Vec<usize>,ptr:LPPROC_THREAD_ATTRIBUTE_LIST}
impl AttrList{
    fn new()->Result<Self,String>{
        let mut bytes=0usize;
        let first=unsafe{InitializeProcThreadAttributeList(null_mut(),2,0,&mut bytes)};
        if first!=0||bytes==0||bytes>64*1024{return Err("attribute-list sizing rejected".into())}
        // Allocation alignment at least pointer size; kept alive until delete.
        let mut storage=vec![0usize;bytes.div_ceil(size_of::<usize>())];
        let ptr=storage.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        check(unsafe{InitializeProcThreadAttributeList(ptr,2,0,&mut bytes)},"initialize-attributes")?;
        Ok(Self{_storage:storage,ptr})
    }
    fn add(&mut self,attr:u32,handles:&[HANDLE])->Result<(),String>{
        check(unsafe{UpdateProcThreadAttribute(self.ptr,0,attr as usize,handles.as_ptr().cast::<c_void>(),std::mem::size_of_val(handles),null_mut(),null_mut())},"set-creation-attribute")
    }
}
impl Drop for AttrList{fn drop(&mut self){unsafe{DeleteProcThreadAttributeList(self.ptr)}}}
fn job()->Result<Handle,String>{
    let job=Handle::new(unsafe{CreateJobObjectW(null(),null())},"create-job")?;
    let mut limits:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=unsafe{zeroed()};
    limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit=1;
    check(unsafe{SetInformationJobObject(job.0,JobObjectExtendedLimitInformation,(&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32)},"set-job-limits")?;
    Ok(job)
}
#[derive(Clone)]
struct FixturePin{path:PathBuf,sha:String}
struct FixtureApproval{pin:FixturePin,expires:Instant}
fn verify_approval(pin:&FixturePin,approval:&FixtureApproval)->Result<(),String>{
    if pin.path!=approval.pin.path||pin.sha!=approval.pin.sha||approval.expires<=Instant::now(){Err("fixture approval missing or stale".into())}else{Ok(())}
}
fn hash_locked(path:&Path,expected:&str)->Result<(PathBuf,File),String>{
    if !path.is_absolute()||!path.extension().and_then(|s|s.to_str()).is_some_and(|x|x.eq_ignore_ascii_case("exe"))||
       expected.len()!=64||!expected.bytes().all(|x|x.is_ascii_hexdigit()){return Err("invalid fixture pin".into())}
    let canonical=path.canonicalize().map_err(|_|"fixture path rejected")?;
    let mut f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&canonical).map_err(|_|"fixture lock rejected")?;
    let meta=f.metadata().map_err(|_|"fixture metadata unavailable")?;
    if !meta.is_file()||meta.len()<2||meta.len()>MAX_SIZE{return Err("invalid fixture size/type".into())}
    let mut first=[0u8;2];f.read_exact(&mut first).map_err(|_|"fixture read failed")?;
    if &first!=b"MZ"{return Err("not exact executable".into())}
    let mut h=Sha256::new();h.update(first);let mut total=2u64;let mut buf=[0u8;65536];
    loop{let n=f.read(&mut buf).map_err(|_|"fixture read failed")?;if n==0{break}total+=n as u64;if total>MAX_SIZE{return Err("fixture size changed".into())}h.update(&buf[..n]);}
    if total!=meta.len()||format!("{:x}",h.finalize())!=expected.to_lowercase(){return Err("independent fixture digest mismatch".into())}
    Ok((canonical,f))
}
fn file_id(file:&File)->Result<(u32,u32,u32),String>{
    let mut info:BY_HANDLE_FILE_INFORMATION=unsafe{zeroed()};
    check(unsafe{GetFileInformationByHandle(file.as_raw_handle(),&mut info)},"image-file-id")?;
    Ok((info.dwVolumeSerialNumber,info.nFileIndexHigh,info.nFileIndexLow))
}
fn image_path(process:HANDLE)->Result<PathBuf,String>{
    let mut buf=vec![0u16;32768];let mut len=buf.len() as u32;
    check(unsafe{QueryFullProcessImageNameW(process,0,buf.as_mut_ptr(),&mut len)},"query-process-image")?;
    if len==0||len as usize>buf.len(){return Err("bad process image length".into())}
    PathBuf::from(OsString::from_wide(&buf[..len as usize])).canonicalize().map_err(|_|"process image canonicalization failed".into())
}
fn wide(s:&std::ffi::OsStr)->Vec<u16>{s.encode_wide().chain(Some(0)).collect()}
fn in_job(process:HANDLE,job:HANDLE)->Result<bool,String>{let mut found=0;check(unsafe{IsProcessInJob(process,job,&mut found)},"is-process-in-job")?;Ok(found!=0)}
struct Process{process:Handle,thread:Handle}
impl Drop for Process{fn drop(&mut self){unsafe{TerminateProcess(self.process.0,1);WaitForSingleObject(self.process.0,TIMEOUT);}}}
struct Child{job:Option<Handle>,process:Process,input:Option<Handle>,output:Option<Handle>,stderr:Option<Handle>,_pinned:File,decoy:Handle,resumed:bool,expires:Instant}
impl Child{
    /// Test-only path + args originate from verified workflow/fixture code.
    /// The job-list attribute atomically assigns the job at creation, before
    /// initial execution; CREATE_SUSPENDED additionally permits image checks.
    fn spawn_suspended(pin:&FixturePin,approval:&FixtureApproval)->Result<Self,String>{
        verify_approval(pin,approval)?;
        let(path,locked)=hash_locked(&pin.path,&pin.sha)?;
        let identity=file_id(&locked)?;
        let job=job()?;
        let(parent_in,child_in)=pipe(true)?;
        let(parent_out,child_out)=pipe(false)?;
        let(parent_err,child_err)=pipe(false)?;
        // Deliberately inheritable unrelated decoy object, never in handle list.
        // Child attempts to signal its numeric value; parent event must stay clear.
        let decoy=Handle::new(unsafe{CreateEventW(&attrs(),1,0,null())},"create-decoy")?;
        let child_handles=[child_in.0,child_out.0,child_err.0];
        let child_jobs=[job.0];
        let mut list=AttrList::new()?;
        list.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST,&child_handles)?;
        list.add(PROC_THREAD_ATTRIBUTE_JOB_LIST,&child_jobs)?;
        let mut si:STARTUPINFOEXW=unsafe{zeroed()};
        si.StartupInfo.cb=size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags=STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput=child_in.0;si.StartupInfo.hStdOutput=child_out.0;si.StartupInfo.hStdError=child_err.0;
        si.lpAttributeList=list.ptr;
        let mut pi:PROCESS_INFORMATION=unsafe{zeroed()};
        let exe=wide(path.as_os_str());let dir=wide(path.parent().ok_or("fixture directory missing")?.as_os_str());
        // Exact executable passed separately, argv[0] quoted; no shell, no
        // external args. Numeric decoy is synthetic only, not an IPC capability.
        let exe_text=path.to_str().ok_or("fixture path encoding rejected")?;
        if exe_text.contains('"'){return Err("fixture path rejected".into())}
        let mut cmd=format!("\"{exe_text}\" --atomic-fixture-v1 {:x}",decoy.0 as usize).encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        // Explicit environment block, no inherited user/vendor credentials.
        // SystemRoot only, copied from known OS runtime property if present.
        let mut env=Vec::<u16>::new();
        if let Some(root)=std::env::var_os("SystemRoot"){
            env.extend("SystemRoot=".encode_utf16());env.extend(root.encode_wide());env.push(0);
        }else{env.push(0)}
        env.push(0);
        let created=unsafe{CreateProcessW(exe.as_ptr(),cmd.as_mut_ptr(),null(),null(),1,
            EXTENDED_STARTUPINFO_PRESENT|CREATE_SUSPENDED|CREATE_NO_WINDOW|CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr().cast::<c_void>(),dir.as_ptr(),&si.StartupInfo,&mut pi)};
        check(created,"create-suspended-job-process")?;
        let process=Process{process:Handle::new(pi.hProcess,"process-handle")?,thread:Handle::new(pi.hThread,"thread-handle")?};
        drop(list);drop(child_in);drop(child_out);drop(child_err);
        if !in_job(process.process.0,job.0)?{return Err("process not assigned atomically to owned job".into())}
        let actual=image_path(process.process.0)?;
        if !actual.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()){
            return Err("actual process image differs from pinned path".into())
        }
        let(_,actual_file)=hash_locked(&actual,&pin.sha)?;
        if file_id(&actual_file)!=Ok(identity){return Err("actual process file identity differs".into())}
        verify_approval(pin,approval)?;
        Ok(Self{job:Some(job),process,input:Some(parent_in),output:Some(parent_out),stderr:Some(parent_err),_pinned:locked,decoy,resumed:false,expires:approval.expires})
    }
    fn bytes_pending(&self)->Result<u32,String>{
        let out=self.output.as_ref().ok_or("stdout unavailable")?;
        let mut bytes=0;
        check(unsafe{PeekNamedPipe(out.0,null_mut(),0,null_mut(),&mut bytes,null_mut())},"peek-stdout")?;
        Ok(bytes)
    }
    fn resume(&mut self)->Result<(),String>{
        if self.resumed||Instant::now()>=self.expires||!in_job(self.process.process.0,self.job.as_ref().ok_or("job revoked")?.0)?||self.bytes_pending()?!=0{
            return Err("not a verified suspended job member".into())
        }
        let prior=unsafe{ResumeThread(self.process.thread.0)};
        if prior!=1{return Err("unexpected initial thread suspend count".into())}
        self.resumed=true;Ok(())
    }
    fn start_protocol(&mut self)->Result<(File,mpsc::Receiver<Result<String,String>>),String>{
        if !self.resumed{return Err("fixture still suspended".into())}
        let input=self.input.take().ok_or("stdin missing")?.file();
        let stdout=self.output.take().ok_or("stdout missing")?.file();
        // Only stdout has protocol; stderr is an explicitly inherited separate
        // pipe with no logging of untrusted output.
        let stderr=self.stderr.take().ok_or("stderr missing")?.file();
        std::thread::spawn(move||{let mut r=stderr;let _=std::io::copy(&mut r,&mut std::io::sink());});
        let(tx,rx)=mpsc::sync_channel(2);
        std::thread::spawn(move||{
            let mut r=BufReader::new(stdout);
            loop{let mut line=String::new();match (&mut r).take(257).read_line(&mut line){
                Ok(0)=>break,
                Ok(n)if n<=256&&line.ends_with('\n')=>{if tx.send(Ok(line.trim_end_matches(&['\r','\n'][..]).to_owned())).is_err(){break}},
                _=>{let _=tx.send(Err("invalid synthetic frame".into()));break}
            }}
        });
        Ok((input,rx))
    }
    fn decoy_clear(&self)->bool{(unsafe{WaitForSingleObject(self.decoy.0,0)})==WAIT_TIMEOUT}
    fn revoke_job(&mut self)->Result<(),String>{
        self.job.take(); // last non-inherited job handle closes; kernel terminates child.
        if unsafe{WaitForSingleObject(self.process.process.0,TIMEOUT)}!=WAIT_OBJECT_0{return Err("job close did not terminate exact process".into())}
        Ok(())
    }
}
impl Drop for Child{fn drop(&mut self){let _=self.revoke_job();}}
fn fixture()->(FixturePin,FixtureApproval){
    let pin=FixturePin{path:PathBuf::from(std::env::var_os("MINTERNET_ATOMIC_FIXTURE").expect("workflow fixture required")),sha:std::env::var("MINTERNET_ATOMIC_FIXTURE_SHA").expect("workflow-derived independent digest required")};
    let approval=FixtureApproval{pin:pin.clone(),expires:Instant::now()+Duration::from_secs(60)};
    (pin,approval)
}
#[test]fn atomic_job_handle_allowlist_and_exact_image_before_resume(){
    let(pin,approval)=fixture();let mut child=Child::spawn_suspended(&pin,&approval).unwrap();
    assert!(in_job(child.process.process.0,child.job.as_ref().unwrap().0).unwrap());
    assert_eq!(child.bytes_pending().unwrap(),0);
    assert!(child.decoy_clear());child.resume().unwrap();
    let(mut input,rx)=child.start_protocol().unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap(),"READY");
    input.write_all(b"VERSION\n").unwrap();input.flush().unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap(),"fixture-1.0");
    assert!(child.decoy_clear());child.revoke_job().unwrap();
    assert!(child.decoy_clear());
}
#[test]fn wrong_digest_or_expired_approval_fails_before_spawn(){
    let(pin,approval)=fixture();let mut wrong=pin.clone();wrong.sha="0".repeat(64);
    assert!(Child::spawn_suspended(&wrong,&approval).is_err());
    let approved_wrong=FixtureApproval{pin:wrong.clone(),expires:Instant::now()+Duration::from_secs(60)};
    assert!(Child::spawn_suspended(&wrong,&approved_wrong).is_err());
    let expired=FixtureApproval{pin:pin.clone(),expires:Instant::now()};
    assert!(Child::spawn_suspended(&pin,&expired).is_err());
}
#[test]fn closing_job_kills_suspended_before_any_execution(){
    let(pin,approval)=fixture();let mut child=Child::spawn_suspended(&pin,&approval).unwrap();
    assert_eq!(child.bytes_pending().unwrap(),0);assert!(child.decoy_clear());
    child.revoke_job().unwrap();assert!(child.decoy_clear());
}
#[test]fn expiry_between_creation_and_resume_fails_closed(){
    let(pin,approval)=fixture();let mut child=Child::spawn_suspended(&pin,&approval).unwrap();
    child.expires=Instant::now();assert!(child.resume().is_err());
    assert_eq!(child.bytes_pending().unwrap(),0);child.revoke_job().unwrap();
}

 // Standalone test-only worker. OS process/pipe handles never cross threads.
mod typed_worker_tests {
use super::*;
use std::sync::{Arc,atomic::{AtomicU64,Ordering}};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Op{Read,ActivationPlan,SlowRead}
impl Op{
 fn parse(s:&str)->Option<Self>{match s{"read"=>Some(Self::Read),"activation-plan"=>Some(Self::ActivationPlan),_=>None}}
 fn wire(self)->(&'static str,&'static str){match self{Self::Read=>("READ","TAB:synthetic-public"),Self::ActivationPlan=>("PLAN","PLAN:synthetic-public"),Self::SlowRead=>("SLOW-READ","TAB:synthetic-public")}}
}
struct Request{generation:u64,sequence:u64,op:Op,deadline:Instant,reply:mpsc::SyncSender<Result<Reply,String>>,accepted:mpsc::SyncSender<()>}
#[derive(Debug,PartialEq,Eq)]struct Reply{generation:u64,sequence:u64,value:&'static str}
struct Ticket{accepted:mpsc::Receiver<()>,reply:mpsc::Receiver<Result<Reply,String>>}
struct Worker{generation:Arc<AtomicU64>,queue:mpsc::SyncSender<Request>,finished:mpsc::Receiver<Result<(),String>>,join:Option<std::thread::JoinHandle<()>>}
impl Worker{
 fn start(pin:FixturePin,approval:FixtureApproval)->Result<Self,String>{
  let generation=Arc::new(AtomicU64::new(1));let g=generation.clone();
  let(queue,requests)=mpsc::sync_channel::<Request>(1);
  let(ready_tx,ready)=mpsc::sync_channel(1);let(done,finished)=mpsc::sync_channel(1);
  let join=std::thread::spawn(move||{
   let result=(||->Result<(),String>{
    let mut child=Child::spawn_suspended(&pin,&approval)?;
    child.resume()?;let(mut input,rx)=child.start_protocol()?;
    if rx.recv_timeout(Duration::from_secs(3)).map_err(|_|"ready timeout")??!="READY"||!child.decoy_clear(){return Err("bad child handshake".into())}
    ready_tx.send(()).map_err(|_|"caller gone")?;
    let mut last=0;
    // A cancellation permanently retires this process generation.
    loop{
     if g.load(Ordering::Acquire)!=1||Instant::now()>=approval.expires{break}
     let req=match requests.recv_timeout(Duration::from_millis(20)){Ok(x)=>x,Err(mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>break};
     if req.generation!=1||req.sequence<=last||req.deadline<=Instant::now(){let _=req.reply.send(Err("stale request".into()));continue}
     last=req.sequence;
     let (cmd,expected)=req.op.wire();
     // Fixed enum only, single outstanding short frame, no arbitrary inputs.
     let wire=format!("{cmd}:{}:{}\n",req.generation,req.sequence);
     if g.load(Ordering::Acquire)!=1{let _=req.reply.send(Err("cancelled".into()));break}
     input.write_all(wire.as_bytes()).map_err(|_|"pipe write failed")?;input.flush().map_err(|_|"pipe flush failed")?;
     let _=req.accepted.send(());
     let response=loop{
      if g.load(Ordering::Acquire)!=1||Instant::now()>=approval.expires||Instant::now()>=req.deadline{break Err("expired or cancelled".into())}
      match rx.recv_timeout(Duration::from_millis(20)){
       Ok(Ok(line))=>{let want=format!("{expected}:{}:{}",req.generation,req.sequence);
        if line==want&&g.load(Ordering::Acquire)==1&&Instant::now()<req.deadline&&Instant::now()<approval.expires{break Ok(Reply{generation:req.generation,sequence:req.sequence,value:expected})}
        break Err("mismatched or stale reply".into())
       }
       Ok(Err(_))|Err(mpsc::RecvTimeoutError::Disconnected)=>break Err("child pipe closed".into()),
       Err(mpsc::RecvTimeoutError::Timeout)=>{}
      }
     };
     let stop=response.is_err();let _=req.reply.send(response);
     if stop{break}
    }
    drop(input);child.revoke_job()?;if !child.decoy_clear(){return Err("decoy inherited".into())}Ok(())
   })();
   let _=done.send(result);
  });
  let mut worker=Self{generation,queue,finished,join:Some(join)};
  if ready.recv_timeout(Duration::from_secs(10)).is_err(){worker.cancel();let _=worker.wait();return Err("worker startup failed".into())}
  Ok(worker)
 }
 fn submit(&self,generation:u64,sequence:u64,op:Op,budget:Duration)->Result<Ticket,String>{
  if generation!=self.generation.load(Ordering::Acquire)||generation!=1||sequence==0||budget.is_zero()||budget>Duration::from_secs(3){return Err("request rejected".into())}
  let(tx,reply)=mpsc::sync_channel(1);let(atx,accepted)=mpsc::sync_channel(1);
  self.queue.try_send(Request{generation,sequence,op,deadline:Instant::now()+budget,reply:tx,accepted:atx}).map_err(|_|"worker unavailable")?;
  Ok(Ticket{accepted,reply})
 }
 fn cancel(&self){self.generation.store(2,Ordering::Release);}
 fn receive(&self,t:Ticket)->Result<Reply,String>{
  let r=t.reply.recv_timeout(Duration::from_secs(4)).map_err(|_|"reply unavailable")??;
  if r.generation!=self.generation.load(Ordering::Acquire){return Err("stale generation".into())}Ok(r)
 }
 fn wait(&mut self)->Result<(),String>{
  let result=self.finished.recv_timeout(Duration::from_secs(8)).map_err(|_|"worker termination deadline")?;
  if let Some(j)=self.join.take(){j.join().map_err(|_|"worker panicked")?;}result
 }
}
impl Drop for Worker{fn drop(&mut self){self.cancel();if self.join.is_some(){let _=self.wait();}}}
#[test]fn typed_read_and_activation_plan_fixed_scope(){
 let(pin,approval)=fixture();let mut w=Worker::start(pin,approval).unwrap();
 assert!(Op::parse("shell").is_none());assert!(Op::parse("eval").is_none());assert!(Op::parse("slow-read").is_none());
 assert!(w.submit(2,1,Op::Read,Duration::from_secs(1)).is_err());
 let t=w.submit(1,1,Op::parse("read").unwrap(),Duration::from_secs(2)).unwrap();
 assert_eq!(w.receive(t).unwrap(),Reply{generation:1,sequence:1,value:"TAB:synthetic-public"});
 let t=w.submit(1,2,Op::parse("activation-plan").unwrap(),Duration::from_secs(2)).unwrap();
 assert_eq!(w.receive(t).unwrap(),Reply{generation:1,sequence:2,value:"PLAN:synthetic-public"});
 let stale=w.submit(1,2,Op::Read,Duration::from_secs(2)).unwrap();assert!(w.receive(stale).is_err());
 w.cancel();w.wait().unwrap();assert!(w.submit(1,3,Op::Read,Duration::from_secs(1)).is_err());
}
#[test]fn cancel_during_delayed_read_kills_exact_child(){
 let(pin,approval)=fixture();let mut w=Worker::start(pin,approval).unwrap();
 let t=w.submit(1,1,Op::SlowRead,Duration::from_secs(3)).unwrap();
 t.accepted.recv_timeout(Duration::from_secs(1)).unwrap();w.cancel();
 assert!(w.receive(t).is_err());w.wait().unwrap();
 assert!(w.submit(1,2,Op::Read,Duration::from_secs(1)).is_err());
}
#[test]fn deadline_during_delayed_read_kills_exact_child(){
 let(pin,approval)=fixture();let mut w=Worker::start(pin,approval).unwrap();
 let t=w.submit(1,1,Op::SlowRead,Duration::from_millis(200)).unwrap();
 t.accepted.recv_timeout(Duration::from_secs(1)).unwrap();
 assert!(w.receive(t).is_err());w.wait().unwrap();
 assert!(w.submit(1,2,Op::Read,Duration::from_secs(1)).is_err());
}
#[test]fn independent_wrong_pin_denied_at_worker_start(){
 let(mut pin,_)=fixture();pin.sha="0".repeat(64);
 let approval=FixtureApproval{pin:pin.clone(),expires:Instant::now()+Duration::from_secs(60)};
 assert!(Worker::start(pin,approval).is_err());
}
}
