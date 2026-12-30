'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),http=require('node:http');
const {createTestPairing}=require('../src/core/agent-relay-pairing.cjs');
const {createRelayHandler,openApiContract}=require('../src/core/agent-relay-http.cjs');
async function fixture(fn,options={loopbackFixture:true}){
 const {pairing,connectorKey,deviceKey}=createTestPairing();
 const server=http.createServer(createRelayHandler(pairing,options));
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 const url='http://127.0.0.1:'+server.address().port;
 const post=(path,key,body={},headers={})=>fetch(url+path,{method:'POST',headers:{Authorization:'Bearer '+key,'Content-Type':'application/json',...headers},body:JSON.stringify(body)});
 try{return await fn({pairing,c:connectorKey,d:deviceKey,post});}finally{pairing.revoke();await new Promise(r=>server.close(r));}
}
test('OpenAPI exposes only five connector tools, not device routes',()=>{
 const api=openApiContract();assert.equal(Object.keys(api.paths).length,5);
 assert(!JSON.stringify(api).includes('/device/'));assert(api.components.securitySchemes.connectorBearer.scheme==='bearer');
});
test('HTTPS is required unless explicitly running isolated loopback fixture',()=>fixture(async({c,post})=>{
 assert.equal((await post('/v1/inspect',c)).status,403);
},{loopbackFixture:false}));
test('actual local HTTP enforces auth role, Origin and unknown route',()=>fixture(async({c,d,post})=>{
 assert.equal((await post('/v1/device/poll',c)).status,401);
 assert.equal((await post('/v1/inspect',d)).status,401);
 assert.equal((await post('/v1/inspect',c,{}, {Origin:'https://evil.example'})).status,403);
 assert.equal((await post('/v1/arbitrary-eval',c,{script:'anything'})).status,404);
 assert.equal((await post('/v1/device/poll',d,{junk:true})).status,400);
}));
test('actual local HTTP request and response through independent credentials',()=>fixture(async({c,d,post})=>{
 const waiting=post('/v1/inspect',c);let r;
 for(let i=0;i<20&&!r;i++){r=(await (await post('/v1/device/poll',d)).json()).request;if(!r)await new Promise(resolve=>setTimeout(resolve,25));}
 assert(r);assert.deepEqual(r.operation,{op:'inspect'});
 const posted=await post('/v1/device/result',d,{id:r.id,ok:true,result:{elements:[{id:7,role:'button',name:'Confirm',value:'not-shared'}]}});
 assert.deepEqual(await posted.json(),{ok:true});
 const response=await waiting;assert.equal(response.status,200);
 assert.deepEqual(await response.json(),{elements:[{id:7,role:'button',name:'Confirm'}]});
}));
test('revocation via device endpoint immediately invalidates both roles',()=>fixture(async({c,d,post})=>{
 assert.equal((await post('/v1/device/revoke',d)).status,200);
 assert.equal((await post('/v1/inspect',c)).status,401);
 assert.equal((await post('/v1/device/poll',d)).status,401);
}));
