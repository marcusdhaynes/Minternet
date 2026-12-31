'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict');
const {Registry,token,digest}=require('./pairing-registry.cjs'),{DeviceEnrollment}=require('./device-enrollment.cjs');
function fixture(){let now=0;const clock=()=>now;const registry=new Registry({clock,verifyOwner:async a=>a==='verified-owner'?'owner:test':null});const enrollment=new DeviceEnrollment({registry,clock,maxPending:4});const device=token(),connector=token(),digests={deviceDigest:digest(device),connectorDigest:digest(connector)};return{registry,enrollment,device,connector,digests,advance:n=>now+=n};}
test('one-click native setup opens verification URI; official owner approval binds two independent credentials',async()=>{
 const f=fixture(),d=f.enrollment.start(f.digests,'trusted-edge-1');assert(d.verificationUriComplete.startsWith('https://minternet-relay.somniel.com/connect?code='));
 assert(!d.verificationUriComplete.includes(d.deviceCode));assert(!d.verificationUriComplete.includes(f.device));assert(!f.registry.resolve('device',f.device));
 assert.deepEqual(f.enrollment.poll(d.deviceCode),{approved:false});
 await assert.rejects(f.enrollment.approve({userCode:d.userCode,approved:false},'verified-owner'),/Explicit/);
 await assert.rejects(f.enrollment.approve({userCode:d.userCode,approved:true},'not-authenticated'),/Authentication/);
 await f.enrollment.approve({userCode:d.userCode,approved:true},'verified-owner');
 assert.throws(()=>f.enrollment.poll(d.deviceCode),/Slow down/);f.advance(3001);
 assert.deepEqual(f.enrollment.poll(d.deviceCode),{approved:true});assert.throws(()=>f.enrollment.poll(d.deviceCode),/unavailable/);
 assert(f.registry.resolve('device',f.device));assert(f.registry.resolve('connector',f.connector));
 assert.equal(f.registry.resolve('connector',f.device),null);assert.equal(f.registry.resolve('device',f.connector),null);
});
test('expired enrollment, guessing user code without device token, and bounded admission',async()=>{
 const f=fixture(),d=f.enrollment.start(f.digests,'edge-1');
 assert.throws(()=>f.enrollment.poll(d.userCode),/unavailable/);f.advance(300001);
 await assert.rejects(f.enrollment.approve({userCode:d.userCode,approved:true},'verified-owner'),/unavailable/);
 for(let i=0;i<4;i++)f.enrollment.start({deviceDigest:digest(token()),connectorDigest:digest(token())},'edge-2');
 assert.throws(()=>f.enrollment.start(f.digests,'edge-2'),/busy/);
});
