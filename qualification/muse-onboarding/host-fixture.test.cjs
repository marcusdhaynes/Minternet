'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),https=require('node:https'),{fork,execFileSync}=require('node:child_process');
const {token,digest}=require('./pairing-registry.cjs'),{randomBytes}=require('node:crypto');
const HOST='minternet-relay.somniel.com';
const wait=ms=>new Promise(r=>setTimeout(r,ms));
test('real isolated TLS server restart: two owners enroll, connector proof persists, leases reset and revocation survives',{skip:process.platform==='win32',timeout:25000},async()=>{
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'muse-tls-restart-'));let child,port;
 const c={tlsKey:path.join(dir,'tls.key'),cert:path.join(dir,'tls.crt'),store:path.join(dir,'pairings.enc'),storeKey:path.join(dir,'store.key'),alice:token(),bob:token(),csrf:token()};
 const config=path.join(dir,'fixture.json');
 const keyset=()=>{const device=token(),connector=token();return{device,connector,digests:{deviceDigest:digest(device),connectorDigest:digest(connector)}};};
 const a=keyset(),b=keyset();
 async function start(){
  child=fork(path.join(__dirname,'host-fixture.cjs'),[config],{env:{...process.env,MUSE_ONBOARDING_HOST_FIXTURE:'1'},stdio:['ignore','ignore','ignore','ipc']});
  port=await new Promise((resolve,reject)=>{const timer=setTimeout(()=>reject(Error('Child startup timed out')),5000);child.once('message',m=>{clearTimeout(timer);resolve(m.port)});child.once('exit',()=>{clearTimeout(timer);reject(Error('Child exited'))});});
 }
 async function stop(){if(!child||child.exitCode!==null)return;const cur=child;await new Promise(r=>{cur.once('exit',r);cur.kill('SIGTERM');setTimeout(()=>{if(cur.exitCode===null)cur.kill('SIGKILL');},1000).unref();});child=null;}
 const req=(p,{key,owner,body={},method='POST',ca=fs.readFileSync(c.cert)}={})=>new Promise((resolve,reject)=>{
  const payload=method==='POST'?JSON.stringify(body):undefined;
  const headers={Host:HOST,...(key?{Authorization:'Bearer '+key}:{}),...(owner?{Origin:'https://'+HOST,Cookie:'fixture='+owner,'X-CSRF-Token':c.csrf}:{}),...(payload?{'Content-Type':'application/json','Content-Length':Buffer.byteLength(payload)}:{})};
  const r=https.request({hostname:'127.0.0.1',servername:HOST,port,path:p,method,ca,headers,timeout:10000},res=>{let s='';res.on('data',v=>s+=v);res.on('end',()=>{try{resolve({status:res.statusCode,body:JSON.parse(s)});}catch(e){reject(e);}})});r.on('error',reject);r.on('timeout',()=>r.destroy(Error('Timeout')));r.end(payload);
 });
 const post=(p,body={},key,owner)=>req(p,{key,owner,body});
 async function enroll(k,owner){const d=(await post('/v1/enrollment/start',k.digests)).body;assert(d.userCode);assert.equal((await post('/v1/enrollment/approve',{userCode:d.userCode,approved:true},undefined,owner)).status,200);assert.equal((await post('/v1/enrollment/poll',{deviceCode:d.deviceCode})).body.approved,true);assert.equal((await post('/v1/connector/confirm',{},k.connector)).body.linked,true);}
 try{
  fs.writeFileSync(c.storeKey,randomBytes(32),{mode:0o600});fs.writeFileSync(config,JSON.stringify(c),{mode:0o600});
  execFileSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN='+HOST,'-addext','subjectAltName=DNS:'+HOST,'-keyout',c.tlsKey,'-out',c.cert],{stdio:'ignore'});
  await start();await assert.rejects(req('/health',{method:'GET',ca:null}));await enroll(a,c.alice);await enroll(b,c.bob);
  const arm=(await post('/v1/device/arm',{},a.device)).body.leaseId;assert(arm);
  assert.equal((await post('/v1/device/poll',{leaseId:arm},b.device)).status,401);
  assert.equal((await post('/v1/inspect',{},b.connector)).status,409);
  const pending=post('/v1/inspect',{},a.connector);let job;for(let i=0;i<30&&!job;i++){job=(await post('/v1/device/poll',{leaseId:arm},a.device)).body.request;if(!job)await wait(10);}
  assert(job);assert.equal((await post('/v1/device/result',{leaseId:arm,id:job.id,ok:true,result:{elements:[{id:1,role:'button',name:'Synthetic test'},{id:2,role:'textbox',name:'Sensitive excluded'}]}},a.device)).status,200);
  assert.deepEqual((await pending).body,{elements:[{id:1,role:'button',name:'Synthetic test'}]});
  await stop();await start();assert.equal((await post('/v1/enrollment/device-status',{},a.device)).body.connectorConfirmed,true);
  assert.equal((await post('/v1/enrollment/device-status',{},b.device)).body.connectorConfirmed,true);
  assert.equal((await post('/v1/device/poll',{leaseId:arm},a.device)).status,401);
  assert.equal((await post('/v1/enrollment/device-disconnect',{},a.device)).status,200);
  await stop();await start();assert.equal((await post('/v1/enrollment/device-status',{},a.device)).status,401);assert.equal((await post('/v1/inspect',{},a.connector)).status,401);assert.equal((await post('/v1/enrollment/device-status',{},b.device)).body.connectorConfirmed,true);
 }finally{await stop();fs.rmSync(dir,{recursive:true,force:true});}
});
