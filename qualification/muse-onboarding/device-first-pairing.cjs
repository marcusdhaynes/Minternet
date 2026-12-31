'use strict';
// Alternative no-extra-account qualification. A local installation owns
// its pairing by proving possession of a private 256-bit device token.
// The separate connector token is presented only in Muse's official
// credential form. This does not assert or collect Muse's account identity.
// No listener or live general-user enrollment route is enabled here.
const {Registry,digest}=require('./pairing-registry.cjs');
const valid=k=>typeof k==='string'&&/^[A-Za-z0-9_-]{43}$/.test(k);
const hex=k=>typeof k==='string'&&/^[a-f0-9]{64}$/.test(k);
class DeviceFirst {
 #registry;#rate=new Map();#clock;#max;
 constructor({store=null,clock=Date.now,maxPairs=100}={}){
  this.#clock=clock;this.#max=maxPairs;this.#registry=new Registry({store,clock,maxPairs,verifyOwner:async token=>valid(token)?'device:'+digest(token):null});
 }
 #allow(source){
  const now=this.#clock();for(const [k,v] of this.#rate)if(v.until<=now)this.#rate.delete(k);
  if(typeof source!=='string'||source.length<1||source.length>128)throw Error('Trusted rate-limit source required');
  let r=this.#rate.get(source);if(!r){if(this.#rate.size>=this.#max*4)throw Error('Enrollment busy');r={count:0,until:now+60000};this.#rate.set(source,r);}
  if(++r.count>4)throw Error('Enrollment busy');
 }
 // Admission only registers role digests. It does not arm a page, expose
 // browsing data, reuse another account or allow a connector to provision.
 async enroll(deviceToken,{connectorDigest}={},trustedSource){
  this.#allow(trustedSource);if(!valid(deviceToken)||!hex(connectorDigest)||digest(deviceToken)===connectorDigest)throw Error('Invalid independent device credentials');
  const status=await this.#registry.status(deviceToken,digest(deviceToken));if(status.paired)throw Error('Existing device pairing; disconnect first');
  const {claim}=await this.#registry.begin(deviceToken);
  return this.#registry.finish(deviceToken,{claim,deviceDigest:digest(deviceToken),connectorDigest});
 }
 status(deviceToken){return this.#registry.statusDevice(deviceToken);}
 confirm(connectorToken){return this.#registry.confirmConnector(connectorToken);}
 disconnect(deviceToken){return this.#registry.disconnectDevice(deviceToken);}
 resolve(role,k){return this.#registry.resolve(role,k);}
}
module.exports={DeviceFirst};
