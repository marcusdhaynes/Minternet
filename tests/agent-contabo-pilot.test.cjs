'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),https=require('node:https'),{execFileSync}=require('node:child_process'),{randomBytes,createHash}=require('node:crypto');
const key=()=>randomBytes(32).toString('base64url'),digest=k=>createHash('sha256').update(k).digest('hex');
test('dedicated VPS HTTPS relay: exact host, trust, fixture projection, revocation',async()=>{
 const {makeServer}=await import('../tools/agent-relay/contabo/server.mjs');
 const t=fs.mkdtempSync(path.join(os.tmpdir(),'minternet-vps-test-'));
 try{
 const cert=path.join(t,'cert.pem'),priv=path.join(t,'key.pem');execFileSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=minternet-relay.somniel.com','-addext','subjectAltName=DNS:minternet-relay.somniel.com','-keyout',priv,'-out',cert],{stdio:'ignore'});
 const ca=fs.readFileSync(cert),c=key(),d=key(),env={PILOT_ORIGIN:'https://minternet-relay.somniel.com:8443',PILOT_EXPIRES_MS:String(Date.now()+60000),CONNECTOR_DIGEST:digest(c),DEVICE_DIGEST:digest(d)};
 const p=makeServer({env,tls:{cert:ca,key:fs.readFileSync(priv)}});
 try{
 await new Promise((r,j)=>{p.server.once('error',j);p.server.listen(0,'127.0.0.1',r)});
 const request=(url,{method='GET',k,body,headers={},trust=ca}={})=>new Promise((r,j)=>{let data=body===undefined?undefined:JSON.stringify(body);let req=https.request({hostname:'127.0.0.1',servername:'minternet-relay.somniel.com',port:p.server.address().port,path:url,method,ca:trust,headers:{Host:'minternet-relay.somniel.com:8443',...(data?{'Content-Type':'application/json','Content-Length':Buffer.byteLength(data)}:{}),...(k?{Authorization:'Bearer '+k}:{}),...headers}},res=>{let text='';res.on('data',c=>text+=c);res.on('end',()=>r({status:res.statusCode,body:JSON.parse(text)}))});req.on('error',j);req.end(data)});
 const post=(u,k,body={})=>request(u,{method:'POST',k,body});
 assert.equal((await request('/health')).status,200);assert.equal((await request('/health',{headers:{Host:'shellagram.somniel.com'}})).status,403);assert.equal((await request('/health',{headers:{Origin:'https://example.com'}})).status,403);await assert.rejects(request('/health',{trust:null}));
 const spec=(await request('/openapi.json')).body;assert.equal(spec.servers[0].url,env.PILOT_ORIGIN);assert.equal(Object.keys(spec.paths).length,5);assert(!JSON.stringify(spec).includes('/device/'));
 assert.equal((await post('/v1/inspect',d)).status,401);assert.equal((await post('/v1/device/arm',c)).status,401);assert.equal((await post('/v1/inspect',c)).status,409);
 const a=(await post('/v1/device/arm',d)).body.leaseId;assert(a);assert.equal((await post('/v1/text-requests',c,{element:1,text:'arbitrary data'})).status,400);
 const pending=post('/v1/inspect',c);let job;for(let i=0;i<50&&!job;i++){job=(await post('/v1/device/poll',d,{leaseId:a})).body.request;if(!job) await new Promise(r=>setTimeout(r,10));}assert(job);assert.equal((await post('/v1/device/result',d,{leaseId:a,id:job.id,ok:true,result:{elements:[{id:1,role:'button',name:'Synthetic test',value:'never returned'},{id:2,role:'button',name:'Non-fixture data'}]}})).status,200);assert.deepEqual((await pending).body,{elements:[{id:1,role:'button',name:'Synthetic test'}]});
 assert.equal((await post('/v1/device/revoke',d,{leaseId:a})).status,200);assert.equal((await post('/v1/inspect',c)).status,409);
 env.PILOT_EXPIRES_MS=String(Date.now()-1);assert.equal((await request('/health')).status,410);
 }finally{p.stop();await new Promise(r=>p.server.close(r));}
 }finally{fs.rmSync(t,{recursive:true,force:true});}
});

test('self-contained synthetic inspection fixture does not require any device credentials or browser',async()=>{
 const {makeServer}=await import('../tools/agent-relay/contabo/server.mjs'),tmp=fs.mkdtempSync(path.join(os.tmpdir(),'minternet-fixture-'));
 try{
  const cert=path.join(tmp,'cert.pem'),priv=path.join(tmp,'key.pem');execFileSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=minternet-relay.somniel.com','-addext','subjectAltName=DNS:minternet-relay.somniel.com','-keyout',priv,'-out',cert],{stdio:'ignore'});
  const ca=fs.readFileSync(cert),c=key(),env={PILOT_ORIGIN:'https://minternet-relay.somniel.com:8443',PILOT_EXPIRES_MS:String(Date.now()+60000),CONNECTOR_DIGEST:digest(c),PILOT_LOCAL_FIXTURE:'1'};
  const p=makeServer({env,tls:{cert:ca,key:fs.readFileSync(priv)}});
  try{
   await new Promise((r,j)=>{p.server.once('error',j);p.server.listen(0,'127.0.0.1',r)});
   const post=(url,k,body={})=>new Promise((r,j)=>{const data=JSON.stringify(body),req=https.request({hostname:'127.0.0.1',servername:'minternet-relay.somniel.com',port:p.server.address().port,path:url,method:'POST',ca,headers:{Host:'minternet-relay.somniel.com:8443','Content-Type':'application/json','Content-Length':Buffer.byteLength(data),Authorization:'Bearer '+k}},res=>{let s='';res.on('data',v=>s+=v);res.on('end',()=>r({status:res.statusCode,body:JSON.parse(s)}));});req.on('error',j);req.end(data)});
   assert.equal((await post('/v1/device/arm',key())).status,404);assert.equal((await post('/v1/inspect',key())).status,401);
   let inspected=await post('/v1/inspect',c);if(inspected.status===409)inspected=await post('/v1/inspect',c);assert.equal(inspected.status,200);assert.deepEqual(inspected.body.elements.map(x=>x.name),['Synthetic test','Ordinary fixture input']);
   assert.equal((await post('/v1/click-requests',c,{element:1})).status,409);
   assert.equal((await post('/v1/text-requests',c,{element:1,text:'secret'})).status,400);
  }finally{p.stop();await new Promise(r=>p.server.close(r));}
 }finally{fs.rmSync(tmp,{recursive:true,force:true});}
});

test('combined relay permits only read-only connector calls and authenticates native proof',async()=>{
 const {PilotRelay}=await import('../tools/agent-relay/contabo/worker.mjs');
 const c=key(),d=key(),origin='https://minternet-relay.somniel.com:8443';
 const p=new PilotRelay({}, {PILOT_ORIGIN:origin,PILOT_EXPIRES_MS:String(Date.now()+60000),CONNECTOR_DIGEST:digest(c),DEVICE_DIGEST:digest(d),PILOT_COMBINED_READ_ONLY:'1'});
 const post=(path,k,b={})=>p.fetch(new Request(origin+path,{method:'POST',headers:{authorization:'Bearer '+k,'content-type':'application/json'},body:JSON.stringify(b)}));
 assert.equal((await post('/v1/device/proof',c)).status,401);
 assert.equal((await post('/v1/click-requests',c,{element:1})).status,404);
 assert.equal((await post('/v1/text-requests',c,{element:1,text:'ARLO-MINTERNET-PILOT'})).status,404);
 assert.deepEqual(await (await post('/v1/device/proof',d)).json(),{successfulFixtureInspections:0});
 const leaseId=(await (await post('/v1/device/arm',d)).json()).leaseId;
 const pending=post('/v1/inspect',c);
 let job;for(let i=0;i<20&&!job;i++){job=(await (await post('/v1/device/poll',d,{leaseId})).json()).request;if(!job)await new Promise(r=>setTimeout(r,10));}
 assert(job);
 const elements=[{id:1,role:'button',name:'Synthetic test'},{id:2,role:'textbox',name:'Ordinary fixture input'},{id:3,role:'button',name:'Apply fixture'}];
 assert.equal((await post('/v1/device/result',d,{leaseId,id:job.id,ok:true,result:{elements:[...elements,{id:4,role:'textbox',name:'Excluded synthetic password',value:'never disclosed'}]}})).status,200);
 assert.deepEqual(await (await pending).json(),{elements});
 assert.deepEqual(await (await post('/v1/device/proof',d)).json(),{successfulFixtureInspections:1});
 assert.equal((await post('/v1/device/revoke',d,{leaseId})).status,200);
 assert.equal((await post('/v1/inspect',c)).status,409);
});
