'use strict';
// Disposable actual HTTPS relay + native client fixture. No user profile,
// persistent trust changes, Meta traffic, or public listener.
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),https=require('node:https'),assert=require('node:assert/strict');
const {spawn,execFileSync}=require('node:child_process');
const {createTestOwnerPairing}=require('../../../src/core/agent-relay-pairing.cjs');
const {createRelayHandler}=require('../../../src/core/agent-relay-http.cjs');
const wait=ms=>new Promise(r=>setTimeout(r,ms));
function openssl(args,dir){
 const local='C:\\Program Files\\Git\\usr\\bin\\openssl.exe';
 execFileSync(fs.existsSync(local)?local:'openssl',args,{cwd:dir,stdio:['ignore','ignore','pipe']});
}
async function main(){
 assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted','Hosted fixture only');
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'minternet-relay-fixture-'));
 let server,child,pairing;
 try{
  // Ephemeral test CA and leaf; clients trust only this CA in memory.
  openssl(['req','-x509','-newkey','rsa:2048','-nodes','-keyout','ca.key','-out','ca.pem','-subj','/CN=Minternet Synthetic Test CA','-days','1','-addext','basicConstraints=critical,CA:TRUE','-addext','keyUsage=critical,keyCertSign,cRLSign'],dir);
  openssl(['req','-new','-newkey','rsa:2048','-nodes','-keyout','leaf.key','-out','leaf.csr','-subj','/CN=127.0.0.1'],dir);
  fs.writeFileSync(path.join(dir,'leaf.ext'),'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1\n');
  openssl(['x509','-req','-in','leaf.csr','-CA','ca.pem','-CAkey','ca.key','-CAcreateserial','-out','leaf.pem','-days','1','-extfile','leaf.ext'],dir);
  openssl(['x509','-in','ca.pem','-outform','DER','-out','ca.der'],dir);
  const ca=fs.readFileSync(path.join(dir,'ca.pem'));
  const fixture=createTestOwnerPairing();pairing=fixture.pairing;
  server=https.createServer({key:fs.readFileSync(path.join(dir,'leaf.key')),cert:fs.readFileSync(path.join(dir,'leaf.pem'))},createRelayHandler(pairing));
  await new Promise((r,j)=>{server.once('error',j);server.listen(0,'127.0.0.1',r);});
  const origin='https://127.0.0.1:'+server.address().port;
  const ready=path.join(dir,'ready'),actionsDone=path.join(dir,'actions-done'),firstStopped=path.join(dir,'first-stopped'),rearm=path.join(dir,'rearm'),secondReady=path.join(dir,'second-ready'),secondDone=path.join(dir,'second-done'),config=path.join(dir,'fixture.json');
  fs.writeFileSync(config,JSON.stringify({origin,deviceKey:fixture.deviceKey,caDer:path.join(dir,'ca.der'),ready,actionsDone,firstStopped,rearm,secondReady,secondDone}),{mode:0o600});
  const executable=path.join(__dirname,'target','release','minternet-agent-runtime-qualification.exe');
  child=spawn(executable,[],{cwd:__dirname,env:{...process.env,MINTERNET_AGENT_FIXTURE_FILE:config},stdio:'inherit',windowsHide:false});
  const done=new Promise((resolve,reject)=>{child.once('exit',code=>resolve(code));child.once('error',reject);});
  let exited=false;done.then(()=>{exited=true;},()=>{exited=true;});
  const waitFile=async(file,ms)=>{const deadline=Date.now()+ms;while(!fs.existsSync(file)){if(exited||Date.now()>=deadline)throw Error('Native relay fixture timed out');await wait(100);}};
  await waitFile(ready,70000);
  fs.unlinkSync(config);
  const request=(route,body,key=fixture.connectorKey)=>new Promise((resolve,reject)=>{
   const payload=JSON.stringify(body);
   const req=https.request(origin+route,{method:'POST',ca,timeout:12000,headers:{Authorization:'Bearer '+key,'Content-Type':'application/json','Content-Length':Buffer.byteLength(payload)}},res=>{
    const chunks=[];res.on('data',c=>chunks.push(c));res.on('end',()=>{try{resolve({status:res.statusCode,body:JSON.parse(Buffer.concat(chunks))});}catch(e){reject(e);}});
   });
   req.on('timeout',()=>req.destroy(Error('Fixture request timed out')));req.on('error',reject);req.end(payload);
  });
  const post=async(route,body)=>{const r=await request(route,body);assert.equal(r.status,200,route);return r.body;};
  const status=async(id,want)=>{
   for(let i=0;i<15;i++){const r=await post('/v1/request-status',{requestId:id});if(r.status===want)return;assert.equal(r.status,'awaiting_owner');await wait(350);}
   throw Error('Device did not confirm '+want);
  };
  const getElement=(r,name)=>{const e=r.elements.find(x=>x.name===name);assert(e);return e.id;};
  assert.equal((await request('/v1/device/poll',{})).status,401);
  assert.equal((await request('/v1/inspect',{},fixture.deviceKey)).status,401);
  let inspection;for(let i=0;i<10;i++){const response=await request('/v1/inspect',{});if(response.status===200){inspection=response.body;break;}assert.equal(response.status,409);await wait(300);}
  assert(inspection);assert(!JSON.stringify(inspection).includes('synthetic-not-a-secret'));
  let r=await post('/v1/text-requests',{element:getElement(inspection,'Ordinary fixture input'),text:'REMOTE-LIGHTWEIGHT-OK'});
  assert.equal(r.status,'awaiting_owner');await status(r.requestId,'completed');
  inspection=await post('/v1/inspect',{});
  r=await post('/v1/click-requests',{element:getElement(inspection,'Apply fixture')});
  assert.equal(r.status,'awaiting_owner');await status(r.requestId,'completed');
  inspection=await post('/v1/inspect',{});
  r=await post('/v1/click-requests',{element:getElement(inspection,'Apply fixture')});
  assert.equal(r.status,'awaiting_owner');await status(r.requestId,'denied');
  assert.deepEqual(await post('/v1/scroll',{deltaY:500}),{ok:true});
  fs.writeFileSync(actionsDone,'done');
  await waitFile(firstStopped,10000);
  assert.equal((await request('/v1/inspect',{})).status,409);
  fs.writeFileSync(rearm,'rearm');
  await waitFile(secondReady,10000);
  // The same connector authorization works after local re-arm, but it
  // still has no ability to arm the native browser itself.
  let second;for(let i=0;i<10;i++){const response=await request('/v1/inspect',{});if(response.status===200){second=response.body;break;}assert.equal(response.status,409);await wait(300);}
  assert(second);assert(getElement(second,'Apply fixture'));
  fs.writeFileSync(secondDone,'done');
  assert.equal(await done,0,'native runtime fixture exit');
  assert.equal((await request('/v1/inspect',{})).status,409);
  console.log('PASS: real authenticated HTTPS connector requests traversed native device worker and actual WebView2; local approvals, refusal and revocation confirmed');
 }finally{
  if(child&&child.exitCode===null)child.kill();
  pairing?.revoke();
  if(server)await new Promise(r=>server.close(r));
  fs.rmSync(dir,{recursive:true,force:true});
 }
}
main().catch(e=>{console.error('Fixture failed: '+e.message);process.exitCode=1;});
