'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {createTestOwnerPairing}=require('../src/core/agent-relay-pairing.cjs');
const parse=r=>JSON.parse(r.content[0].text);
test('long-lived pairing alone cannot share browser; device must arm a lease',async()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestOwnerPairing();
 assert.equal(p.authenticate('connector',c),true);
 assert((await p.invoke(c,'inspect_shared_page',{})).isError);
 assert.equal(p.arm(c),null);
 const lease=p.arm(d).leaseId;
 const call=p.invoke(c,'inspect_shared_page',{});
 const r=p.poll(d,{leaseId:lease}).request;
 assert.deepEqual(r.operation,{op:'inspect'});
 assert.equal(p.complete(d,{leaseId:'a'.repeat(43),id:r.id,ok:true,result:{elements:[]}}),null);
 assert.deepEqual(p.complete(d,{leaseId:lease,id:r.id,ok:true,result:{elements:[]}}),{ok:true});
 assert.deepEqual(parse(await call),{elements:[]});
 p.revoke();
});
test('stop sharing preserves pairing but no access; rearm is possible without connector re-registration',async()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestOwnerPairing();
 const a=p.arm(d).leaseId;
 assert.deepEqual(p.deviceRevoke(d,{leaseId:a}),{ok:true});
 assert.equal(p.authenticate('connector',c),true);
 assert((await p.invoke(c,'inspect_shared_page',{})).isError);
 const b=p.arm(d).leaseId;assert.notEqual(a,b);
 assert.equal(p.poll(d,{leaseId:a}),null);assert.equal(p.deviceRevoke(d,{leaseId:a}),null);
 assert.deepEqual(p.poll(d,{leaseId:b}),{request:null});
 p.revoke();assert.equal(p.arm(d),null);
});
test('rearm cancels inflight results and old worker cannot poll new lease',async()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestOwnerPairing();
 const a=p.arm(d).leaseId,call=p.invoke(c,'inspect_shared_page',{}),old=p.poll(d,{leaseId:a}).request;
 const b=p.arm(d).leaseId;
 assert.equal(await call,null);
 assert.equal(p.complete(d,{leaseId:a,id:old.id,ok:true,result:{elements:[{id:1,name:'old',role:'button'}]}}),null);
 const fresh=p.invoke(c,'inspect_shared_page',{});
 assert.equal(p.poll(d,{leaseId:a}),null);
 const r=p.poll(d,{leaseId:b}).request;
 assert.deepEqual(p.complete(d,{leaseId:b,id:r.id,ok:true,result:{elements:[]}}),{ok:true});
 assert.deepEqual(parse(await fresh),{elements:[]});p.revoke();
});
test('actual loopback HTTP keeps connector registration independent of local arm',async()=>{
 const http=require('node:http');
 const {createRelayHandler}=require('../src/core/agent-relay-http.cjs');
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestOwnerPairing();
 const server=http.createServer(createRelayHandler(p,{loopbackFixture:true}));
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 const base='http://127.0.0.1:'+server.address().port;
 const post=(route,k,body={})=>fetch(base+route,{method:'POST',headers:{Authorization:'Bearer '+k,'Content-Type':'application/json'},body:JSON.stringify(body)});
 try{
  assert.equal((await post('/v1/inspect',c)).status,409);
  assert.equal((await post('/v1/device/arm',c)).status,401);
  const a=(await (await post('/v1/device/arm',d)).json()).leaseId;
  assert.equal((await post('/v1/device/poll',d,{})).status,400);
  assert.equal((await post('/v1/device/revoke',d,{leaseId:a})).status,200);
  assert.equal((await post('/v1/inspect',c)).status,409);
  const b=(await (await post('/v1/device/arm',d)).json()).leaseId;
  assert.notEqual(a,b);
  assert.equal((await post('/v1/device/poll',d,{leaseId:a})).status,401);
  assert.deepEqual(await (await post('/v1/device/poll',d,{leaseId:b})).json(),{request:null});
 }finally{p.revoke();await new Promise(r=>server.close(r));}
});
