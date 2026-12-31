'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict');
const {DeviceFirst}=require('./device-first-pairing.cjs'),{token,digest}=require('./pairing-registry.cjs');
test('one local setup plus official connector credential proof, no second account signup or manual operator steps',async()=>{
 const svc=new DeviceFirst(),a=token(),ac=token(),b=token(),bc=token();
 await svc.enroll(a,{connectorDigest:digest(ac)},'trusted-a');await svc.enroll(b,{connectorDigest:digest(bc)},'trusted-b');
 assert.deepEqual(svc.status(a),{connectorConfirmed:false});
 assert.equal(svc.status(ac),null);assert.equal(svc.confirm(a),null);assert.deepEqual(svc.confirm(ac),{linked:true});assert.deepEqual(svc.status(a),{connectorConfirmed:true});
 assert.deepEqual(svc.status(b),{connectorConfirmed:false});assert.deepEqual(svc.confirm(bc),{linked:true});
 const da=svc.resolve('device',a),db=svc.resolve('device',b),ca=svc.resolve('connector',ac);assert.notEqual(da,db);assert.equal(da,ca);
 const l=da.arm(a);assert(l);assert.equal(db.poll(b,{leaseId:l.leaseId}),null);assert.equal(da.arm(ac),null);
 await assert.rejects(svc.enroll(b,{connectorDigest:digest(ac)},'trusted-b'),/Existing device pairing/);
 assert.equal(svc.disconnect(ac),null);assert.deepEqual(svc.disconnect(a),{disconnected:true});
 assert.equal(svc.resolve('connector',ac),null);assert(svc.resolve('connector',bc));
});
test('strict bounded admission, no shared role tokens and duplicate claims rejected',async()=>{
 const svc=new DeviceFirst({maxPairs:1}),a=token(),b=token(),c=token();
 await assert.rejects(svc.enroll(a,{connectorDigest:digest(a)},'edge'),/Invalid independent/);
 await svc.enroll(a,{connectorDigest:digest(b)},'edge');
 await assert.rejects(svc.enroll(c,{connectorDigest:digest(b)},'edge'),/capacity/);
 assert.equal(svc.resolve('device',b),null);
 assert.equal(svc.resolve('connector',a),null);
});
