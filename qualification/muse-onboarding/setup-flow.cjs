'use strict';
// Qualification state machine for native-only setup. The production
// adapter must use the OS vault and fixed, authenticated HTTPS service.
// No command line, external process, extension download or arbitrary URL.
const {token,digest}=require('./pairing-registry.cjs');
const MUSE_ORIGIN='https://muse.ai/';
const RELAY_ORIGIN='https://minternet-relay.somniel.com';
const CONNECTOR_SCHEMA=RELAY_ORIGIN+'/openapi.json';
class Setup {
 #broker;#vault;#trusted;#open;#copy;#state='unpaired';#pending=null;
 constructor({broker,vault,verifyTrustedGesture,openMuse,copyToClipboard}){
  if(!broker||!vault||typeof verifyTrustedGesture!=='function'||typeof openMuse!=='function'||typeof copyToClipboard!=='function') throw Error('Trusted local adapters required');
  this.#broker=broker;this.#vault=vault;this.#trusted=verifyTrustedGesture;this.#open=openMuse;this.#copy=copyToClipboard;
 }
 #gesture(event){if(!this.#trusted(event))throw Error('Local user action required');}
 status(){return {state:this.#state,copyAvailable:!!this.#pending,provider:'Muse',schema:CONNECTOR_SCHEMA};}
 async restore(verifiedAssertion){const saved=await this.#vault.read();if(saved?.origin===RELAY_ORIGIN&&typeof saved?.deviceKey==='string'&&/^[A-Za-z0-9_-]{43}$/.test(saved.deviceKey)){const proof=await this.#broker.status(verifiedAssertion,digest(saved.deviceKey));this.#state=proof.connectorConfirmed?'paired':proof.paired?'linking':'unpaired';}return this.status();}
 async start(event,verifiedAssertion){
  this.#gesture(event);if(this.#state!=='unpaired')throw Error('Disconnect or finish existing setup first');
  this.#state='registering';
  const deviceKey=token(),connectorKey=token();
  try{
   const {claim}=await this.#broker.begin(verifiedAssertion);
   await this.#broker.finish(verifiedAssertion,{claim,deviceDigest:digest(deviceKey),connectorDigest:digest(connectorKey)});
   try{await this.#vault.write({origin:RELAY_ORIGIN,deviceKey});}
   catch(e){await this.#broker.disconnect(verifiedAssertion);throw e;}
   this.#pending=Buffer.from(connectorKey);this.#state='linking';return this.status();
  }catch(e){this.#state='unpaired';throw e;}
 }
 async openProvider(event){this.#gesture(event);if(this.#state!=='linking'&&this.#state!=='paired')throw Error('Start setup first');await this.#open(MUSE_ORIGIN);}
 // User explicitly copies once for official provider's secure form. The
 // clipboard is not used for browsing data; no credential appears in
 // diagnostic status, localStorage, URL, or chat prompt.
 async copyKey(event){
  this.#gesture(event);if(this.#state!=='linking'||!this.#pending)throw Error('Pairing key is no longer available');
  await this.#copy(this.#pending.toString());this.#pending.fill(0);this.#pending=null;
  return this.status();
 }
 async checkConnection(verifiedAssertion){if(this.#state!=='linking'||this.#pending)return this.status();const saved=await this.#vault.read();if(!saved?.deviceKey)throw Error('Local pairing unavailable');const proof=await this.#broker.status(verifiedAssertion,digest(saved.deviceKey));if(proof.connectorConfirmed)this.#state='paired';return this.status();}
 async finish(event,verifiedAssertion){this.#gesture(event);if(this.#state!=='linking'||this.#pending)throw Error('Complete the secure Muse connector step first');const state=await this.checkConnection(verifiedAssertion);if(state.state!=='paired')throw Error('Waiting for confirmation from Muse');return state;}
 async disconnect(event,verifiedAssertion){
  this.#gesture(event);if(this.#state==='registering')throw Error('Wait for setup to finish');
  // Stop local usage first, even if host isn't reachable.
  const saved=await this.#vault.read();if(saved?.deviceKey){const proof=await this.#broker.status(verifiedAssertion,digest(saved.deviceKey));if(!proof.paired)throw Error('Sign into the account that owns this pairing');}
  this.#pending?.fill(0);this.#pending=null;await this.#vault.remove();this.#state='unpaired';
  await this.#broker.disconnect(verifiedAssertion);return this.status();
 }
}
module.exports={Setup,CONNECTOR_SCHEMA,MUSE_ORIGIN,RELAY_ORIGIN};
