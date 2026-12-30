'use strict';
// Device-authorization-style enrollment. Qualification only; no listener.
// Browser approval authenticates a real owner via the injected registry
// adapter. The native process keeps the high-entropy polling code private.
// The human verification code is only for approval, not a bearer credential.
const {randomBytes}=require('node:crypto');
const {token,digest}=require('./pairing-registry.cjs');
const URL='https://minternet-relay.somniel.com/connect';
const keyDigest=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const codeValid=c=>typeof c==='string'&&/^[A-Z0-9]{8}$/.test(c);
const roleToken=v=>typeof v==='string'&&/^[A-Za-z0-9_-]{43}$/.test(v);
class DeviceEnrollment {
 #registry;#clock;#max;#pending=new Map();#byCode=new Map();#rate=new Map();
 constructor({registry,clock=Date.now,maxPending=100}){if(!registry||!Number.isSafeInteger(maxPending)||maxPending<1||maxPending>1000)throw Error('Bounded registry required');this.#registry=registry;this.#clock=clock;this.#max=maxPending;}
 #remove(id){const d=this.#pending.get(id);if(d){this.#byCode.delete(d.userCode);this.#pending.delete(id);}}
 #prune(){const now=this.#clock();for(const [id,p] of this.#pending)if(p.expires<=now)this.#remove(id);for(const [source,r] of this.#rate)if(r.reset<=now)this.#rate.delete(source);}
 #allow(source){if(typeof source!=='string'||source.length<1||source.length>128)throw Error('Trusted edge source required');let r=this.#rate.get(source);if(!r){if(this.#rate.size>=this.#max*4)throw Error('Enrollment busy');r={count:0,reset:this.#clock()+60000};this.#rate.set(source,r);}if(++r.count>4)throw Error('Enrollment busy');}
 // Only the trusted host adapter supplies a rate-limit source; never trust a
 // client-provided IP header. Device sends digests, not raw role secrets.
 start({deviceDigest,connectorDigest},trustedSource){
  this.#prune();this.#allow(trustedSource);
  if(!keyDigest(deviceDigest)||!keyDigest(connectorDigest)||deviceDigest===connectorDigest)throw Error('Invalid independent pairing digests');
  if(this.#pending.size>=this.#max)throw Error('Enrollment busy');
  const deviceCode=token(),id=digest(deviceCode);let userCode;do{userCode=randomBytes(4).toString('hex').toUpperCase();}while(this.#byCode.has(userCode));
  this.#pending.set(id,{deviceDigest,connectorDigest,userCode,expires:this.#clock()+300000,status:'pending',nextPoll:0});this.#byCode.set(userCode,id);
  return {deviceCode,userCode,verificationUri:URL,verificationUriComplete:URL+'?code='+userCode,expiresInSeconds:300,intervalSeconds:3};
 }
 // No account identifiers in browser request other than authenticated
 // assertion. User must explicitly approve the displayed code and scopes.
 async approve({userCode,approved},verifiedAssertion){
  this.#prune();if(!codeValid(userCode)||approved!==true)throw Error('Explicit enrollment approval required');
  const id=this.#byCode.get(userCode),d=this.#pending.get(id);
  if(!d||d.status!=='pending')throw Error('Enrollment unavailable');
  d.status='processing';
  try{
    const {claim}=await this.#registry.begin(verifiedAssertion);
    if(this.#pending.get(id)!==d||d.expires<=this.#clock())throw Error('Enrollment expired');
    await this.#registry.finish(verifiedAssertion,{claim,deviceDigest:d.deviceDigest,connectorDigest:d.connectorDigest});
    if(this.#pending.get(id)!==d||d.expires<=this.#clock()){
      await this.#registry.disconnect(verifiedAssertion);throw Error('Enrollment expired');
    }
    d.status='approved';return {approved:true};
  }catch(e){if(this.#pending.get(id)===d)d.status='pending';throw e;}
 }
 poll(deviceCode){
  this.#prune();if(!roleToken(deviceCode))throw Error('Enrollment unavailable');
  const id=digest(deviceCode),d=this.#pending.get(id);if(!d)throw Error('Enrollment unavailable');
  const now=this.#clock();if(d.nextPoll>now)throw Error('Slow down');
  d.nextPoll=now+3000;
  if(d.status!=='approved')return {approved:false};
  this.#remove(id);return {approved:true};
 }
}
module.exports={DeviceEnrollment};
