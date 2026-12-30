'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict');
const {Registry,token,digest}=require('./pairing-registry.cjs');
const identities=new Map([['valid-alice','owner:alice'],['valid-bob','owner:bob']]);
const registry=(options={})=>new Registry({verifyOwner:async assertion=>identities.get(assertion),...options});
const keys=()=>{const device=token(),connector=token();return {device,connector,deviceDigest:digest(device),connectorDigest:digest(connector)};};
async function provision(r,owner,k){const {claim}=await r.begin(owner);return r.finish(owner,{claim,deviceDigest:k.deviceDigest,connectorDigest:k.connectorDigest});}
test('anonymous request or supplied account id cannot enroll',async()=>{
 const r=registry();await assert.rejects(r.begin('owner:alice'),/Authentication required/);await assert.rejects(r.finish('fake',{claim:token()}),/Authentication required/);
});
test('one-use claim bound to verified owner, separate role credentials',async()=>{
 const r=registry(),a=keys(),b=keys(),{claim}=await r.begin('valid-alice');
 await assert.rejects(r.finish('valid-bob',{claim,...b}),/Enrollment unavailable/);
 assert.deepEqual(await r.finish('valid-alice',{claim,...a}),{paired:true});
 await assert.rejects(r.finish('valid-alice',{claim,...b}),/Enrollment unavailable/);
 assert(r.resolve('device',a.device));assert(r.resolve('connector',a.connector));
 assert.equal(r.resolve('device',a.connector),null);assert.equal(r.resolve('connector',a.device),null);
});
test('two user pairings are isolated and neither can arm or query the other',async()=>{
 const r=registry(),a=keys(),b=keys();await provision(r,'valid-alice',a);await provision(r,'valid-bob',b);
 const p=r.resolve('device',a.device),q=r.resolve('device',b.device);
 assert.notEqual(p,q);assert.equal(p.arm(b.device),null);assert.equal(q.arm(a.device),null);
 const arm=p.arm(a.device);
 assert.equal(q.poll(b.device,{leaseId:arm.leaseId}),null);
 assert.equal(p.poll(a.device,{leaseId:arm.leaseId}).request,null);
 assert.equal(p.list?.(b.connector),undefined);
 await r.disconnect('valid-alice');
 assert.equal(r.resolve('device',a.device),null);assert.equal(r.resolve('connector',a.connector),null);
 assert(r.resolve('device',b.device));assert(r.resolve('connector',b.connector));
});
test('connector cannot repurpose existing pairing, revoke invalidates old leases',async()=>{
 const r=registry(),a=keys(),b=keys();await provision(r,'valid-alice',a);
 await assert.rejects(provision(r,'valid-bob',{...b,deviceDigest:a.connectorDigest}),/Enrollment unavailable/);
 await assert.rejects(provision(r,'valid-alice',b),/Disconnect existing/);
 const p=r.resolve('device',a.device),l=p.arm(a.device);await r.disconnect('valid-alice');
 assert.equal(p.poll(a.device,{leaseId:l.leaseId}),null);
 await provision(r,'valid-alice',b);assert.equal(r.resolve('device',a.device),null);assert(r.resolve('device',b.device));
});
test('expiry, distinct keys, bounded enrollment and pairing capacity',async()=>{
 let now=0;const r=registry({clock:()=>now,maxPairs:1}),a=keys();const {claim}=await r.begin('valid-alice');
 now=120001;await assert.rejects(r.finish('valid-alice',{claim,...a}),/Enrollment unavailable/);
 const fresh=await r.begin('valid-alice');await assert.rejects(r.finish('valid-alice',{claim:fresh.claim,deviceDigest:a.deviceDigest,connectorDigest:a.deviceDigest}),/Invalid pairing claim/);
 await r.finish('valid-alice',{claim:fresh.claim,...a});await assert.rejects(r.begin('valid-bob'),/capacity/);
});
