'use strict';
// Trusted-chrome only. A product build must inject a native-only adapter
// implementing Setup, not a page JS object or an arbitrary remote endpoint.
function mountMuseSetup({document,root,setup,authenticateOwner,showStatus=()=>{},isTrusted=e=>e.isTrusted===true}){
 if(!root||typeof authenticateOwner!=='function'||!setup)throw Error('Trusted setup adapter required');
 let busy=false,closed=false;let ownerProof=null;
 const make=(tag,text)=>{const el=document.createElement(tag);el.textContent=text;return el;};
 const heading=make('h2','Connect Muse');
 const help=make('p','Connect your Muse account once. Only an ordinary tab you explicitly share can be inspected. Private and Tor tabs are never shared.');
 const status=make('p','Not connected');status.setAttribute('role','status');status.setAttribute('aria-live','polite');
 const start=make('button','Connect Muse'),open=make('button','Open Muse'),copy=make('button','Copy connection key'),verify=make('button','Confirm connection'),disconnect=make('button','Disconnect Muse');
 for(const el of [start,open,copy,verify,disconnect])el.type='button';
 const instructions=make('p','In Muse, connect the Minternet connector using its secure API key form. Paste the one-time connection key there; never paste it into chat.');
 const schema=make('code','https://minternet-relay.somniel.com/openapi.json');
 root.append(heading,help,status,start,instructions,schema,open,copy,verify,disconnect);
 function paint(){
  if(closed)return;const s=setup.status(),linking=s.state==='linking',paired=s.state==='paired';
  start.hidden=s.state!=='unpaired';instructions.hidden=!linking;schema.hidden=!linking;open.hidden=!linking;copy.hidden=!linking||!s.copyAvailable;verify.hidden=!linking||s.copyAvailable;disconnect.hidden=!linking&&!paired;
  for(const b of [start,open,copy,verify,disconnect])b.disabled=busy;
  status.textContent=paired?'Muse connected':linking?'Finish connecting in Muse':s.state==='registering'?'Connecting securely…':'Not connected';
 }
 const perform=fn=>async e=>{
  if(closed||busy||!isTrusted(e))return;busy=true;paint();
  try{await fn(e);}catch(error){showStatus(String(error?.message||'Could not connect'));}finally{busy=false;paint();}
 };
 start.addEventListener('click',perform(async e=>{const proof=await authenticateOwner();ownerProof=proof;await setup.start(e,proof);await setup.openProvider(e);}));
 open.addEventListener('click',perform(e=>setup.openProvider(e)));
 copy.addEventListener('click',perform(e=>setup.copyKey(e)));
 verify.addEventListener('click',perform(async e=>{const proof=ownerProof??await authenticateOwner();await setup.finish(e,proof);}));
 disconnect.addEventListener('click',perform(async e=>{const proof=await authenticateOwner();await setup.disconnect(e,proof);ownerProof=null;}));
 // Poll only a pending connector proof, not browsing data. The host/test
 // adapter accepts existing authenticated proof; no new popup or login.
 const timer=setInterval(async()=>{if(closed||busy||!ownerProof||setup.status().state!=='linking'||setup.status().copyAvailable||typeof setup.checkConnection!=='function')return;busy=true;try{await setup.checkConnection(ownerProof);}catch{}finally{busy=false;paint();}},2500);timer.unref?.();
 paint();
 return {paint,dispose(){closed=true;clearInterval(timer);ownerProof=null;for(const el of [heading,help,status,start,instructions,schema,open,copy,verify,disconnect])el.remove();}};
}
module.exports={mountMuseSetup};
