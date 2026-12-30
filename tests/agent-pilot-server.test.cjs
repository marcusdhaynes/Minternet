'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),http=require('node:http'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {createHash,randomBytes}=require('node:crypto');
const {makePilot}=require('../tools/agent-relay/pilot-server.cjs');
const hash=k=>createHash('sha256').update(k).digest();
const key=()=>randomBytes(32).toString('base64url');
async function fixture(fn){
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'agent-pilot-'));const sock=path.join(temp,'relay.sock');
 const c=key(),d=key(),origin='https://agent.example.test';let now=0;
 const p=makePilot({origin,connectorDigest:hash(c),deviceDigest:hash(d),unixSocket:true,clock:()=>now,ttlMs:60000});
 await new Promise((res,rej)=>{p.server.once('error',rej);p.server.listen(sock,res);});
 const req=(method,url,headers={},body)=>new Promise((res,rej)=>{const data=body===undefined?undefined:JSON.stringify(body);const r=http.request({socketPath:sock,path:url,method,headers:{Host:'agent.example.test','X-Forwarded-Proto':'https',...(data?{'Content-Type':'application/json','Content-Length':Buffer.byteLength(data)}:{}),...headers}},response=>{let s='';response.on('data',c=>s+=c);response.on('end',()=>res({status:response.statusCode,body:JSON.parse(s)}));});r.on('error',rej);r.end(data);});
 const post=(url,k,body={})=>req('POST',url,{Authorization:'Bearer '+k},body);
 try{await fn({req,post,c,d,expire:()=>now=60000});}finally{p.retire();await new Promise(r=>p.server.close(r));fs.rmSync(temp,{recursive:true,force:true});}
}
// The production Unix proxy boundary is intentionally tested only on POSIX.
test('exact synthetic-pilot host and trusted local HTTPS termination; tool spec excludes device operations',{skip:process.platform==='win32'},()=>fixture(async({req,post,c,d,expire})=>{
 assert.equal((await req('GET','/health')).status,200);
 assert.equal((await req('GET','/health',{Host:'wrong.example.test'})).status,403);
 assert.equal((await req('GET','/health',{'X-Forwarded-Proto':'http'})).status,403);
 assert.equal((await req('GET','/health',{Origin:'https://example.org'})).status,403);
 const api=(await req('GET','/openapi.json')).body;
 assert.deepEqual(api.servers,[{url:'https://agent.example.test'}]);assert.equal(Object.keys(api.paths).length,5);assert(!JSON.stringify(api).includes('/device/'));
 assert.equal((await post('/v1/inspect',d)).status,401);
 assert.equal((await post('/v1/device/arm',c)).status,401);
 assert.equal((await post('/v1/inspect',c)).status,409);
 const a=(await post('/v1/device/arm',d)).body.leaseId;assert(a);
 const waiting=post('/v1/inspect',c);let r;
 for(let i=0;i<20&&!r;i++){r=(await post('/v1/device/poll',d,{leaseId:a})).body.request;if(!r)await new Promise(res=>setTimeout(res,10));}
 assert(r);assert.equal((await post('/v1/device/result',d,{leaseId:a,id:r.id,ok:true,result:{elements:[{id:1,role:'button',name:'Synthetic',value:'do not return'}]}})).status,200);
 assert.deepEqual((await waiting).body,{elements:[{id:1,role:'button',name:'Synthetic'}]});
 assert.equal((await post('/v1/device/revoke',d,{leaseId:a})).status,200);
 expire();assert.equal((await req('GET','/health')).status,410);assert.equal((await post('/v1/device/arm',d)).status,410);
}));

test('direct TLS enforces the exact host, valid TLS trust, and pilot-only scope',{skip:process.platform==='win32'},async()=>{
 const {execFileSync}=require('node:child_process'),https=require('node:https');
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'agent-pilot-tls-'));
 try{
  const cert=path.join(temp,'cert.pem'),priv=path.join(temp,'key.pem');
  execFileSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=localhost','-addext','subjectAltName=DNS:localhost','-keyout',priv,'-out',cert],{stdio:'ignore'});
  const certBytes=fs.readFileSync(cert),c=key(),d=key();
  const p=makePilot({origin:'https://localhost',connectorDigest:hash(c),deviceDigest:hash(d),tls:{key:fs.readFileSync(priv),cert:certBytes}});
  try{
   await new Promise((res,rej)=>{p.server.once('error',rej);p.server.listen(0,'127.0.0.1',res);});
   const req=(host,ca=certBytes)=>new Promise((res,rej)=>{const r=https.request({hostname:'127.0.0.1',servername:'localhost',port:p.server.address().port,path:'/health',ca,headers:{Host:host}},response=>{response.resume();response.on('end',()=>res(response.statusCode));});r.on('error',rej);r.end();});
   assert.equal(await req('localhost'),200);assert.equal(await req('wrong.example.test'),403);await assert.rejects(req('localhost',null));
  }finally{p.retire();await new Promise(r=>p.server.close(r));}
 }finally{fs.rmSync(temp,{recursive:true,force:true});}
});
