'use strict';
// Separate service-side transport core. No listener is created here. A
// deployment must use an authenticated HTTPS endpoint and a locally armed
// device. Never use this module to expose a browser debugging endpoint.
const {randomBytes,createHash,timingSafeEqual}=require('node:crypto');
const {ConnectorContract}=require('./agent-connector-contract.cjs');
const token=()=>randomBytes(32).toString('base64url');
const digest=s=>createHash('sha256').update(s).digest();
const validToken=s=>typeof s==='string'&&/^[A-Za-z0-9_-]{43}$/.test(s);
const matches=(s,d)=>validToken(s)&&timingSafeEqual(digest(s),d);
const MAX_WAIT=8_000,MAX_PAIR=10*60_000,MAX_QUEUE=8;
const idOk=validToken;
class DeviceQueue {
 #entries=new Map();#closed=false;
 constructor(clock=Date.now){this.clock=clock;}
 #reject(id,reason){const e=this.#entries.get(id);if(!e)return;clearTimeout(e.timer);this.#entries.delete(id);e.reject(Error(reason));}
 #prune(){for(const [id,e] of this.#entries)if(this.clock()>=e.expires)this.#reject(id,'Device request expired');}
 #enqueue(kind,operation,requestId,ownerTTL){
  this.#prune();
  if(this.#closed||this.#entries.size>=MAX_QUEUE)return Promise.reject(Error('Device unavailable'));
  const id=token(),expires=this.clock()+MAX_WAIT;
  return new Promise((resolve,reject)=>{
   const timer=setTimeout(()=>this.#reject(id,'Device did not confirm request'),MAX_WAIT);timer.unref?.();
   this.#entries.set(id,{kind,operation,requestId,ownerTTL,created:this.clock(),expires,delivered:false,timer,resolve,reject});
  });
 }
 execute(op){return this.#enqueue('execute',op);}
 requestOwnerApproval(requestId,op,ttl){return this.#enqueue('ownerApproval',op,requestId,ttl);}
 // Expiration must cancel the corresponding local owner prompt. A device
 // enforces its own monotonic deadline even if the relay cannot deliver a
 // cancellation. Never turn a late response into a confirmed action.
 cancelOwnerRequest(requestId){
  for(const [id,e] of this.#entries)if(e.requestId===requestId)this.#reject(id,'Approval request canceled');
 }
 poll(){
  this.#prune();if(this.#closed)return null;
  for(const [id,e] of this.#entries){
   if(e.delivered)continue;e.delivered=true;
   return {id,kind:e.kind,operation:e.operation,...(e.requestId?{requestId:e.requestId,ownerTTL:Math.max(0,e.ownerTTL-(this.clock()-e.created))}:{}),ttlMs:Math.max(0,e.expires-this.clock())};
  }
  return null;
 }
 complete(id,ok,result){
  this.#prune();const e=this.#entries.get(id);
  if(this.#closed||!e||!e.delivered||typeof ok!=='boolean')return false;
  this.#entries.delete(id);clearTimeout(e.timer);
  if(!ok){e.reject(Error('Device could not perform operation'));return true;}
  if(e.kind==='ownerApproval'){e.resolve(result?.accepted===true);return true;}
  // Only exact projected results from a locally authenticated device; the
  // outer connector contract also projects known fields before disclosure.
  e.resolve(result);return true;
 }
 revoke(){
  this.#closed=true;
  for(const id of this.#entries.keys())this.#reject(id,'Pairing revoked');
 }
}
class RelayPairing {
 #connectorDigest;#deviceDigest;#expires;#closed=false;#queue;#contract;#clock;
 constructor({connectorKey,deviceKey,clock=Date.now}){
  if(!validToken(connectorKey)||!validToken(deviceKey)||connectorKey===deviceKey)throw Error('Independent 256-bit pairing keys are required');
  this.#connectorDigest=digest(connectorKey);this.#deviceDigest=digest(deviceKey);this.#clock=clock;this.#expires=clock()+MAX_PAIR;
  this.#queue=new DeviceQueue(clock);
  this.#contract=new ConnectorContract(this.#queue,clock);
 }
 authenticate(role,key){
  if(this.#clock()>=this.#expires)this.revoke();
  if(this.#closed)return false;
  return role==='connector'?matches(key,this.#connectorDigest):role==='device'?matches(key,this.#deviceDigest):false;
 }
 list(key){return this.authenticate('connector',key)?this.#contract.listTools():null;}
 async invoke(key,name,args){
  if(!this.authenticate('connector',key))return null;
  const value=await this.#contract.call(name,args);
  return this.authenticate('connector',key)?value:null;
 }
 poll(key){return this.authenticate('device',key)?{request:this.#queue.poll()}:null;}
 complete(key,body){
  if(!this.authenticate('device',key))return null;
  if(!body||!idOk(body.id)||typeof body.ok!=='boolean')return {ok:false};
  return {ok:this.#queue.complete(body.id,body.ok,body.result)};
 }
 outcome(key,body){
  if(!this.authenticate('device',key))return null;
  return {ok:!!body&&idOk(body.requestId)&&this.#contract.recordDeviceOutcome(body.requestId,body.status)};
 }
 deviceRevoke(key){
  if(!this.authenticate('device',key))return null;
  this.revoke();return {ok:true};
 }
 revoke(){if(this.#closed)return;this.#closed=true;this.#contract.revoke();}
}
// Provisioned locally by the owner/admin, never by a browser/model request.
// Only test fixtures use the convenience constructor for plaintext keys.
function createTestPairing(clock=Date.now){
 const connectorKey=token(),deviceKey=token();
 return {connectorKey,deviceKey,pairing:new RelayPairing({connectorKey,deviceKey,clock})};
}
module.exports={RelayPairing,createTestPairing};
