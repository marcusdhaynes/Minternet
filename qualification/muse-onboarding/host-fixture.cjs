'use strict';
// Real TLS process for Linux restart qualification only. No public bind,
// real owner credentials or general browser commands. A production host
// must provide real verified identity, secure secrets and rate limiting.
const https=require('node:https'),fs=require('node:fs'),{Readable}=require('node:stream');
const {Registry}=require('./pairing-registry.cjs'),{DigestStore}=require('./digest-store.cjs'),{DeviceEnrollment}=require('./device-enrollment.cjs'),{createEnrollmentHandler,EXACT}=require('./enrollment-http.cjs');
const {createHash}=require('node:crypto');
const HOST='minternet-relay.somniel.com';
const json=(status,body)=>new Response(JSON.stringify(body),{status,headers:{'content-type':'application/json;charset=utf-8','cache-control':'no-store','x-content-type-options':'nosniff'}});
function makeHost({tls,store,identity,authenticateBrowser,maxPairs=8}){
 const registry=new Registry({store,verifyOwner:identity,maxPairs}),enrollment=new DeviceEnrollment({registry,maxPending:16});
 const handler=createEnrollmentHandler({registry,enrollment,authenticateBrowser,edgeSource:()=> 'loopback-test-only'});
 async function fetch(req){
  const url=new URL(req.url),path=url.pathname;
  if(req.method==='GET'&&path==='/health'&&!url.search)return json(200,{status:'ok',scope:'isolated-fixture'});
  const operations={'/v1/inspect':'connector','/v1/device/arm':'device','/v1/device/poll':'device','/v1/device/result':'device','/v1/device/revoke':'device'};
  if(!Object.hasOwn(operations,path))return handler(req);
  if(req.method!=='POST'||url.search||req.headers.has('origin')||req.headers.has('cookie'))return json(403,{error:'Not authorized'});
  const m=/^Bearer ([A-Za-z0-9_-]{43})$/.exec(req.headers.get('authorization')||'');
  const p=m&&registry.resolve(operations[path],m[1]);if(!p)return json(401,{error:'Not authorized'});
  const raw=await req.text();if(Buffer.byteLength(raw)>2048)return json(413,{error:'Body too large'});
  const data=JSON.parse(raw);if(!data||typeof data!=='object'||Array.isArray(data))return json(400,{error:'Invalid body'});
  if(path==='/v1/inspect'){
   if(Object.keys(data).length)return json(400,{error:'Invalid body'});
   const result=await p.invoke(m[1],'inspect_shared_page',{});return result?json(result.isError?409:200,JSON.parse(result.content[0].text)):json(401,{error:'Unauthorized'});
  }
  if(path==='/v1/device/arm'){if(Object.keys(data).length)return json(400,{error:'Invalid body'});return json(200,p.arm(m[1]));}
  if(path==='/v1/device/result'){
   const names=new Set(['Synthetic test','Ordinary fixture input','Apply fixture']);
   if(!Array.isArray(data.result?.elements))return json(400,{error:'Invalid fixture result'});
   data.result={elements:data.result.elements.filter(e=>names.has(e?.name)).map(({id,name,role})=>({id,name,role}))};
  }
  const result=path==='/v1/device/poll'?p.poll(m[1],data):path==='/v1/device/result'?p.complete(m[1],data):p.deviceRevoke(m[1],data);
  return result?json(200,result):json(401,{error:'Lease invalid'});
 }
 return https.createServer({...tls,minVersion:'TLSv1.2',maxHeaderSize:8192,requestTimeout:12000,headersTimeout:6000},async(req,res)=>{
  try{
   if(req.headers.host!==HOST||req.socket.remoteAddress!=='127.0.0.1'||!req.url?.startsWith('/')||req.url.startsWith('//')){res.writeHead(403);return res.end();}
   if(Number(req.headers['content-length']||0)>2048){res.writeHead(413);return res.end();}
   const r=await fetch(new Request(EXACT+req.url,{method:req.method,headers:req.headers,...(req.method==='POST'?{body:Readable.toWeb(req),duplex:'half'}:{})}));
   res.writeHead(r.status,Object.fromEntries(r.headers));res.end(await r.text());
  }catch{res.writeHead(400);res.end();}
 });
}
if(require.main===module){
 // Explicit synthetic child process. Reject other invocation modes.
 if(process.env.MUSE_ONBOARDING_HOST_FIXTURE!=='1'||process.platform==='win32'||!process.send)process.exit(2);
 const c=JSON.parse(fs.readFileSync(process.argv[2],'utf8'));const valid=/^[a-z0-9_-]{43}$/i;
 if(!valid.test(c.alice)||!valid.test(c.bob)||!valid.test(c.csrf))process.exit(3);
 const secrets=new Map([[c.alice,'owner:alice'],[c.bob,'owner:bob']]);
 const server=makeHost({tls:{key:fs.readFileSync(c.tlsKey),cert:fs.readFileSync(c.cert)},store:new DigestStore({file:c.store,key:fs.readFileSync(c.storeKey)}),identity:async proof=>secrets.get(proof),authenticateBrowser:async req=>req.headers.get('x-csrf-token')===c.csrf?req.headers.get('cookie')?.replace(/^fixture=/,''):null});
 server.listen(0,'127.0.0.1',()=>process.send({port:server.address().port}));
 process.on('SIGTERM',()=>{server.close();server.closeAllConnections();});
}
module.exports={makeHost};
