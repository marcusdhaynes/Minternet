'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict');
const {Registry}=require('./pairing-registry.cjs');
const {Setup,MUSE_ORIGIN,RELAY_ORIGIN,CONNECTOR_SCHEMA}=require('./setup-flow.cjs');
function harness(){
 const broker=new Registry({verifyOwner:async a=>a==='verified-alice'?'owner:alice':null});let key,clip,opened=[];
 const vault={read:async()=>key,write:async k=>{key=k},remove:async()=>{key=undefined}};
 const adapters={broker,vault,verifyTrustedGesture:e=>e===true,openMuse:async u=>opened.push(u),copyToClipboard:async v=>{clip=v}};
 return {adapters,broker,opened,get key(){return key},get clip(){return clip}};
}
test('normal setup in one native flow, no manual server or device key entry',async()=>{
 const h=harness(),s=new Setup(h.adapters);assert.equal(s.status().state,'unpaired');
 await assert.rejects(s.start(false,'verified-alice'),/Local user action/);
 await assert.rejects(s.start(true,'not-authorized'),/Authentication required/);
 const state=await s.start(true,'verified-alice');assert.deepEqual(state,{state:'linking',copyAvailable:true,provider:'Muse',schema:CONNECTOR_SCHEMA});
 assert.equal(h.key.origin,RELAY_ORIGIN);assert(h.broker.resolve('device',h.key.deviceKey));
 assert(!JSON.stringify(state).includes(h.key.deviceKey));
 await s.openProvider(true);assert.deepEqual(h.opened,[MUSE_ORIGIN]);await s.copyKey(true);
 assert(h.broker.resolve('connector',h.clip));assert.notEqual(h.clip,h.key.deviceKey);assert.equal(h.broker.resolve('device',h.clip),null);
 assert(!JSON.stringify(s.status()).includes(h.clip));await assert.rejects(s.copyKey(true),/no longer available/);
 await assert.rejects(s.finish(true,'verified-alice'),/Waiting for confirmation/);assert.equal(h.broker.confirmConnector(h.key.deviceKey),null);assert.deepEqual(h.broker.confirmConnector(h.clip),{linked:true});assert.equal((await s.finish(true,'verified-alice')).state,'paired');
 const reopened=new Setup(h.adapters);assert.equal((await reopened.restore('verified-alice')).state,'paired');assert.equal(reopened.status().copyAvailable,false);
 const oldKey=h.key.deviceKey,oldConnector=h.clip;assert.equal((await reopened.disconnect(true,'verified-alice')).state,'unpaired');assert.equal(h.key,undefined);
 assert.equal(h.broker.resolve('device',oldKey),null);assert.equal(h.broker.resolve('connector',oldConnector),null);
});
test('vault failure cancels broker pairing, no partial setup or credential shown',async()=>{
 const h=harness(),s=new Setup({...h.adapters,vault:{...h.adapters.vault,write:async()=>{throw Error('vault unavailable')}}});
 await assert.rejects(s.start(true,'verified-alice'),/vault unavailable/);assert.equal(s.status().state,'unpaired');assert.equal(s.status().copyAvailable,false);
 const normal=new Setup(h.adapters);assert.equal((await normal.start(true,'verified-alice')).state,'linking');
});
