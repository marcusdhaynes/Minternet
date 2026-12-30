'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {createTestPairing,RelayPairing}=require('../src/core/agent-relay-pairing.cjs');
const parse=r=>JSON.parse(r.content[0].text);
test('role credentials are independent and cannot grant or take over a device',()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestPairing();
 assert.equal(p.list(d),null);assert.equal(p.poll(c),null);assert.equal(p.deviceRevoke(c),null);
 assert.equal(p.list(c).length,5);assert.deepEqual(p.poll(d),{request:null});
 assert.throws(()=>new RelayPairing({connectorKey:c,deviceKey:c}));
 p.revoke();
});
test('approved page inspection routes exactly once through authenticated device',async()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestPairing(),promise=p.invoke(c,'inspect_shared_page',{});
 const {request:r}=p.poll(d);assert.deepEqual(r.operation,{op:'inspect'});assert.equal(p.poll(d).request,null);
 assert.equal(p.complete(c,{id:r.id,ok:true,result:{}}),null);
 assert.deepEqual(p.complete(d,{id:r.id,ok:true,result:{elements:[{id:1,role:'button',name:'Apply',value:'secret'}]}}),{ok:true});
 assert.deepEqual(parse(await promise),{elements:[{id:1,role:'button',name:'Apply'}]});
 assert.deepEqual(p.complete(d,{id:r.id,ok:true,result:{}}),{ok:false});p.revoke();
});
test('device can only acknowledge proposal, actual mutation outcome is separate',async()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestPairing(),promise=p.invoke(c,'request_page_click',{element:9});
 const r=p.poll(d).request;assert.equal(r.kind,'ownerApproval');assert.deepEqual(r.operation,{op:'click',element:9});
 p.complete(d,{id:r.id,ok:true,result:{accepted:true}});
 const value=parse(await promise);assert.equal(value.status,'awaiting_owner');
 assert.equal(p.outcome(c,{requestId:value.requestId,status:'completed'}),null);
 assert.equal(parse(await p.invoke(c,'check_page_request',{requestId:value.requestId})).status,'awaiting_owner');
 assert.deepEqual(p.outcome(d,{requestId:value.requestId,status:'completed'}),{ok:true});
 assert.equal(parse(await p.invoke(c,'check_page_request',{requestId:value.requestId})).status,'completed');p.revoke();
});
test('cross-pairing identities cannot obtain queued data or forge result',async()=>{
 const a=createTestPairing(),b=createTestPairing(),promise=a.pairing.invoke(a.connectorKey,'inspect_shared_page',{});
 const r=a.pairing.poll(a.deviceKey).request;
 assert.equal(a.pairing.poll(b.deviceKey),null);
 assert.equal(a.pairing.complete(b.deviceKey,{id:r.id,ok:true,result:{}}),null);
 assert.deepEqual(b.pairing.complete(b.deviceKey,{id:r.id,ok:true,result:{}}),{ok:false});
 a.pairing.revoke();assert.equal(await promise,null);b.pairing.revoke();
});
test('revocation discards inflight response and disables both roles',async()=>{
 const {pairing:p,connectorKey:c,deviceKey:d}=createTestPairing(),promise=p.invoke(c,'inspect_shared_page',{});
 const r=p.poll(d).request;assert.deepEqual(p.deviceRevoke(d),{ok:true});
 assert.equal(p.complete(d,{id:r.id,ok:true,result:{elements:[{id:1,name:'sensitive',role:'button'}]}}),null);
 assert.equal(await promise,null);assert.equal(p.list(c),null);assert.equal(p.poll(d),null);
});
test('short device deadline rejects late result; pairing expiry closes',async()=>{
 let now=0;const {pairing:p,connectorKey:c,deviceKey:d}=createTestPairing(()=>now);
 const promise=p.invoke(c,'inspect_shared_page',{});const r=p.poll(d).request;
 now=8000;assert.deepEqual(p.complete(d,{id:r.id,ok:true,result:{}}),{ok:false});assert((await promise).isError);
 now=600000;assert.equal(p.list(c),null);assert.equal(p.poll(d),null);
});
