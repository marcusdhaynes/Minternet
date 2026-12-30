'use strict';
// In-memory qualification of one-time, per-account enrollment. Not an
// internet listener. The host must authenticate the owner independently;
// no request-body "user id" is accepted and no shared database is touched.
const {randomBytes,createHash,timingSafeEqual}=require('node:crypto');
const {OwnerPairing}=require('../../src/core/agent-relay-pairing.cjs');
const token=()=>randomBytes(32).toString('base64url');
const digest=v=>createHash('sha256').update(v).digest('hex');
const valid=v=>typeof v==='string'&&/^[A-Za-z0-9_-]{43}$/.test(v);
const subject=v=>typeof v==='string'&&v.length>=8&&v.length<=128&&/^[a-zA-Z0-9:_-]+$/.test(v);
const hex=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const eq=(a,b)=>hex(a)&&hex(b)&&timingSafeEqual(Buffer.from(a,'hex'),Buffer.from(b,'hex'));
class Registry {
 #owners=new Map();#intents=new Map();#byKey=new Map();#verifyOwner;#clock;#max;#store;
 constructor({verifyOwner,clock=Date.now,maxPairs=100,store=null}){
  if(typeof verifyOwner!=='function'||!Number.isSafeInteger(maxPairs)||maxPairs<1||maxPairs>1000)throw Error('Verified owner adapter and bounded capacity required');
  this.#verifyOwner=verifyOwner;this.#clock=clock;this.#max=maxPairs;this.#store=store;
  if(store){const rows=store.read();if(rows.length>maxPairs)throw Error('Pairing capacity exceeded');for(const row of rows)this.#insert(row);}
 }
 #insert(row){
  const {owner,deviceDigest,connectorDigest,connectorConfirmed}=row;
  const pairing=new OwnerPairing({connectorDigest:Buffer.from(connectorDigest,'hex'),deviceDigest:Buffer.from(deviceDigest,'hex'),clock:this.#clock});
  const rec={owner,pairing,deviceDigest,connectorDigest,connectorConfirmed};this.#owners.set(owner,rec);
  this.#byKey.set(deviceDigest,{rec,role:'device'});this.#byKey.set(connectorDigest,{rec,role:'connector'});return rec;
 }
 #rows(){return [...this.#owners.values()].map(({owner,deviceDigest,connectorDigest,connectorConfirmed})=>({owner,deviceDigest,connectorDigest,connectorConfirmed}));
 }
 #prune(){for(const [k,intent] of this.#intents)if(intent.expires<=this.#clock())this.#intents.delete(k);}
 async #owner(assertion){const id=await this.#verifyOwner(assertion);if(!subject(id))throw Error('Authentication required');return id;}
 // An authenticated owner creates an opaque short-lived enrollment grant.
 async begin(assertion){
  const owner=await this.#owner(assertion);this.#prune();
  if(this.#owners.size>=this.#max&&!this.#owners.has(owner))throw Error('Pairing capacity reached');
  if(this.#intents.size>=this.#max*2)throw Error('Enrollment capacity reached');
  for(const [k,i] of this.#intents)if(i.owner===owner)this.#intents.delete(k);
  const claim=token();this.#intents.set(digest(claim),{owner,expires:this.#clock()+120000});
  return {claim,expiresInSeconds:120};
 }
 // Native user generates two independent role secrets locally. Host stores
 // digests only; the device key or connector key is never returned over HTTP.
 async finish(assertion,{claim,deviceDigest,connectorDigest}={}){
  const owner=await this.#owner(assertion);this.#prune();
  if(!valid(claim)||!hex(deviceDigest)||!hex(connectorDigest)||eq(deviceDigest,connectorDigest))throw Error('Invalid pairing claim');
  const key=digest(claim),intent=this.#intents.get(key);
  if(!intent||intent.owner!==owner)throw Error('Enrollment unavailable');
  if(this.#owners.has(owner))throw Error('Disconnect existing pairing first');
  if(this.#owners.size>=this.#max||this.#byKey.has(deviceDigest)||this.#byKey.has(connectorDigest))throw Error('Enrollment unavailable');
  const row={owner,deviceDigest,connectorDigest,connectorConfirmed:false};
  this.#store?.write([...this.#rows(),row]);this.#intents.delete(key);this.#insert(row);
  return {paired:true};
 }
 // Lookup by digest; never select a different tenant using a request-supplied
 // identifier, and never give the connector credential the native role.
 resolve(role,key){
  if(!['device','connector'].includes(role)||!valid(key))return null;
  const entry=this.#byKey.get(digest(key));
  return entry?.role===role&&entry.rec.pairing.authenticate(role,key)?entry.rec.pairing:null;
 }
 // Separate no-content probe validates that the connector holds its role
 // credential before the local UI claims connection. It cannot arm a tab.
 confirmConnector(key){
  if(!valid(key))return null;
  const e=this.#byKey.get(digest(key));
  if(e?.role!=='connector'||!e.rec.pairing.authenticate('connector',key))return null;
  if(!e.rec.connectorConfirmed){this.#store?.write(this.#rows().map(r=>r.owner===e.rec.owner?{...r,connectorConfirmed:true}:r));e.rec.connectorConfirmed=true;}return {linked:true};
 }
 async status(assertion,localDeviceDigest){
  const owner=await this.#owner(assertion),rec=this.#owners.get(owner);
  if(localDeviceDigest!==undefined&&(!rec||!eq(localDeviceDigest,rec.deviceDigest)))return {paired:false,connectorConfirmed:false};
  return {paired:!!rec,connectorConfirmed:!!rec?.connectorConfirmed};
 }
 statusDevice(key){
  if(!valid(key))return null;const e=this.#byKey.get(digest(key));
  return e?.role==='device'&&e.rec.pairing.authenticate('device',key)?{connectorConfirmed:e.rec.connectorConfirmed}:null;
 }
 disconnectDevice(key){
  if(!valid(key))return null;const e=this.#byKey.get(digest(key));
  if(e?.role!=='device'||!e.rec.pairing.authenticate('device',key))return null;
  return this.#disconnectOwner(e.rec.owner);
 }
 #disconnectOwner(owner){
  const rec=this.#owners.get(owner);
  for(const [k,i] of this.#intents)if(i.owner===owner)this.#intents.delete(k);
  if(!rec)return {disconnected:true};
  rec.pairing.revoke();this.#store?.write(this.#rows().filter(r=>r.owner!==owner));this.#byKey.delete(rec.deviceDigest);this.#byKey.delete(rec.connectorDigest);this.#owners.delete(owner);return {disconnected:true};
 }
 async disconnect(assertion){
  const owner=await this.#owner(assertion);return this.#disconnectOwner(owner);
 }
}
module.exports={Registry,token,digest};
