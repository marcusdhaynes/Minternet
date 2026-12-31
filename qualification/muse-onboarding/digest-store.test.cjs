'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{randomBytes}=require('node:crypto');
const {DigestStore}=require('./digest-store.cjs'),{Registry,token,digest}=require('./pairing-registry.cjs');
test('persistent encrypted owner pairing survives restart; old lease does not; revocation survives restart',{skip:process.platform==='win32'},async()=>{
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'minternet-muse-pairs-'));const file=path.join(dir,'pairings');const key=randomBytes(32),verifyOwner=async a=>a==='valid'?'owner:test':null;
 try{
  const registry=()=>new Registry({verifyOwner,store:new DigestStore({file,key})});
  const a=registry(),device=token(),connector=token(),deviceDigest=digest(device),connectorDigest=digest(connector);
  const {claim}=await a.begin('valid');await a.finish('valid',{claim,deviceDigest,connectorDigest});
  a.confirmConnector(connector);
  const leaseId=a.resolve('device',device).arm(device).leaseId;
  const persisted=fs.readFileSync(file,'utf8');for(const sensitive of [device,connector,deviceDigest,connectorDigest,'owner:test',leaseId])assert(!persisted.includes(sensitive));
  const b=registry();assert.deepEqual(await b.status('valid',deviceDigest),{paired:true,connectorConfirmed:true});assert(b.resolve('connector',connector));
  assert.equal(b.resolve('device',device).poll(device,{leaseId}),null);
  await b.disconnect('valid');const c=registry();assert.equal(c.resolve('device',device),null);assert.equal(c.resolve('connector',connector),null);
  const x=JSON.parse(fs.readFileSync(file,'utf8'));x.tag=randomBytes(16).toString('base64url');fs.writeFileSync(file,JSON.stringify(x));assert.throws(registry);
 }finally{fs.rmSync(dir,{recursive:true,force:true});}
});

test('Windows must reject POSIX server storage rather than silently weaken ACL checks',{skip:process.platform!=='win32'},()=>assert.throws(()=>new DigestStore({file:path.resolve('synthetic-pairs'),key:randomBytes(32)}),/Linux POSIX server storage required/));
