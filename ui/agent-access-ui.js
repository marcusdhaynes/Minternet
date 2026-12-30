'use strict';
// Trusted chrome owner controls only. Not a Muse chat imitation. This
// optional lab entry makes no request in ordinary production builds.
(()=>{
 if(window.__minternetAgentLab!==true||!window.minternet||!window.__TAURI__)return;
 const api=window.minternet,toolbar=document.getElementById('nativeExtensionButtons');
 if(!toolbar)return;
 let state={configured:false,active:false,connected:false,pending:null},enrollment={state:"unpaired"},open=false,busy=false,enrollBusy=false;
 const el=(tag,text)=>{const x=document.createElement(tag);if(text)x.textContent=text;return x;};
 const icon=el('button','◉');icon.type='button';icon.className='icon-btn native-extension-button';icon.title='Private agent access';icon.setAttribute('aria-label','Private agent access');icon.setAttribute('aria-expanded','false');
 const panel=el('section');panel.className='native-extension-popup';panel.hidden=true;panel.setAttribute('role','dialog');panel.setAttribute('aria-label','Private agent access');
 const head=el('strong','Private agent access'),info=el('p');
 const form=el('div'),key=el('input');key.type='password';key.autocomplete='off';key.maxLength=43;key.placeholder='Private device pairing key';key.setAttribute('aria-label','Private device pairing key');
 const mode=el('select');for(const [value,label]of [['read','Read only'],['interact','Read and request actions']]){const option=el('option',label);option.value=value;mode.append(option);}
 mode.setAttribute('aria-label','Permission scope');
 const rememberLabel=el('label','Remember this device securely');const remember=el('input');remember.type='checkbox';rememberLabel.prepend(remember);
 const explanation=el('p','Share this ordinary tab for up to five minutes. Navigation or tab switching ends access. Private, Tor and Secret Tabs are excluded. Every click or text entry requires your approval.');
 const connect=el('button','Allow access to this tab');connect.type='button';connect.className='extensions-action';
 const stop=el('button','Stop sharing');stop.type='button';stop.className='extensions-action';
 const forget=el('button','Forget local pairing key');forget.type='button';forget.className='extensions-action';
 const setup=el('section');setup.setAttribute('aria-label','Muse connection');setup.hidden=true;
 const setupTitle=el('strong','Muse connection'),setupStatus=el('p','Not connected'),setupGuide=el('p','Open Muse, connect the Minternet connector, and paste the one-time key in its secure API key form, never into chat.');
 const setupSchema=el('code','https://minternet-relay.somniel.com/openapi.json');
 const setupStart=el('button','Connect Muse'),setupCopy=el('button','Copy connection key and open Muse'),setupOpen=el('button','Open Muse'),setupDisconnect=el('button','Disconnect Muse');
 for(const b of [setupStart,setupCopy,setupOpen,setupDisconnect]){b.type='button';b.className='extensions-action';}
 setup.append(setupTitle,setupStatus,setupStart,setupGuide,setupSchema,setupCopy,setupOpen,setupDisconnect);
 const pending=el('div');pending.setAttribute('role','group');pending.setAttribute('aria-label','Requested action');const proposed=el('p'),exactText=el('pre');exactText.style.cssText='white-space:pre-wrap;overflow-wrap:anywhere;max-height:160px;overflow:auto';
 const approve=el('button','Approve this action'),deny=el('button','Deny');for(const b of [approve,deny]){b.type='button';b.className='extensions-action';}
 pending.append(proposed,exactText,approve,deny);form.append(explanation,key,rememberLabel,mode,connect);panel.append(head,info,setup,form,stop,forget,pending);toolbar.append(icon);document.body.append(panel);
 const message=e=>window.minternetToast?.(String(e?.message||e||'Action unavailable'));
 async function cmd(name,value){const r=await api.command(name,value);if(!r||r.message)throw Error(r?.message||'Action unavailable');return r;}
 function paint(){
  icon.dataset.state=state.connected?'ready':state.active?'waiting':'offline';
  icon.title=state.connected?'Private agent access · sharing current tab':state.active?'Private agent access · connecting':'Private agent access';
  icon.setAttribute('aria-label',icon.title);
  info.textContent=!state.configured?'No approved private relay configured in this build.':state.connected?'Sharing the selected tab.':state.active?'Connecting to private relay…':state.scope?'Not sharing · '+state.scope:'Choose one ordinary website tab.';
  const simple=state.enrollmentAvailable===true;
  form.hidden=state.active||!state.configured||(simple&&enrollment.state!=='paired');stop.hidden=!state.active;forget.hidden=!state.hasSavedKey||simple;pending.hidden=!state.pending;
  key.hidden=simple;rememberLabel.hidden=simple;setup.hidden=!simple||state.active;
  setupStatus.textContent=enrollment.state==='paired'?'Muse connected':enrollment.state==='approving'?'Finish approval in the opened page':enrollment.state==='linking'?'Connect in Muse to finish':'Not connected';
  const linking=enrollment.state==='linking';
  setupStart.hidden=enrollment.state!=='unpaired';setupGuide.hidden=!linking;setupSchema.hidden=!linking;
  setupCopy.hidden=!linking||!enrollment.copyAvailable;setupOpen.hidden=!linking;
  setupDisconnect.hidden=enrollment.state==='unpaired';
  for(const b of [setupStart,setupCopy,setupOpen,setupDisconnect])b.disabled=enrollBusy||busy;
  key.placeholder=state.hasSavedKey?'Leave blank to use remembered device key':'Private device pairing key';
  if(state.notice)info.textContent+=' '+state.notice;
  if(state.pending){
   proposed.textContent=(state.pending.operation==='type'?'Enter text in ':'Click ')+state.pending.role+': '+state.pending.label;
   exactText.hidden=state.pending.operation!=='type';exactText.textContent=state.pending.text||'';
  }else{exactText.textContent='';proposed.textContent='';}
  for(const b of [stop,forget,approve,deny])b.disabled=busy;connect.disabled=busy||!state.scope;
 }
 function position(){if(!open)return;const r=icon.getBoundingClientRect();panel.style.left=Math.max(5,Math.min(innerWidth-panel.offsetWidth-5,r.right-panel.offsetWidth))+'px';panel.style.top=(r.bottom+4)+'px';}
 async function refresh(){try{state=await cmd('agent-device-status');paint();position();}catch{icon.hidden=true;}}
 async function refreshEnrollment(){
  if(!state.enrollmentAvailable||state.active||enrollBusy)return;
  enrollBusy=true;try{enrollment=await cmd('agent-device-enroll-status',null);if(enrollment.notice)message(enrollment.notice);}catch(error){message(error);}finally{enrollBusy=false;paint();position();}
 }
 async function setupAction(e,fn){
  if(!e.isTrusted||enrollBusy||busy)return;enrollBusy=true;paint();
  try{await fn();}catch(error){message(error);}finally{enrollBusy=false;await refresh();await refreshEnrollment();}
 }
 setupStart.addEventListener('click',e=>void setupAction(e,async()=>{
  const r=await cmd('agent-device-enroll-begin',null);if(r.providerUrl==='https://muse.ai/'){enrollment={state:'linking',copyAvailable:true};message('Copy the connection key and open Muse to finish the one-time connection.');return;}enrollment={state:'approving'};
  // The native command constructs the exact pinned verification URL.
  const u=new URL(r.verificationUrl);if(u.origin!=='https://minternet-relay.somniel.com'||u.pathname!=='/connect'||!(/^[A-Z0-9]{8}$/).test(u.searchParams.get('code')||''))throw Error('Invalid connection approval URL');
  await close();await cmd('new-url',u.href);
 }));
 setupCopy.addEventListener('click',e=>void setupAction(e,async()=>{
  await cmd('agent-device-enroll-copy',null);await close();await cmd('new-url','https://muse.ai/');message('Connection key copied. Paste in the secure Muse connector form.');
 }));
 setupOpen.addEventListener('click',e=>void setupAction(e,async()=>{await close();await cmd('new-url','https://muse.ai/');}));
 setupDisconnect.addEventListener('click',e=>void setupAction(e,async()=>{await cmd('agent-device-enroll-disconnect',null);enrollment={state:'unpaired'};}));
 async function close(){
  if(!open)return;
  open=false;panel.hidden=true;icon.setAttribute('aria-expanded','false');
  await api.command('chrome-overlay',false);
 }
 icon.addEventListener('click',async e=>{
  if(!e.isTrusted)return;if(open){await close();return;}
  open=true;panel.hidden=false;icon.setAttribute('aria-expanded','true');await api.command('chrome-overlay',true);await refresh();await refreshEnrollment();
 });
 document.addEventListener('pointerdown',e=>{if(open&&!panel.contains(e.target)&&!icon.contains(e.target))void close();},true);
 document.addEventListener('keydown',e=>{if(open&&e.key==='Escape'){void close();icon.focus();}},true);
 connect.addEventListener('click',async e=>{
  if(!e.isTrusted||busy)return;busy=true;paint();
  const deviceKey=key.value;key.value='';
  try{await close();await cmd('agent-device-start',{mode:mode.value,deviceKey:deviceKey||null,remember:remember.checked});}catch(error){message(error);}finally{busy=false;await refresh();}
 });
 stop.addEventListener('click',async e=>{
  if(!e.isTrusted||busy)return;busy=true;paint();
  try{await cmd('agent-device-stop');await close();}catch(error){message(error);}finally{busy=false;await refresh();}
 });
 forget.addEventListener('click',async e=>{
  if(!e.isTrusted||busy)return;busy=true;paint();
  try{await cmd('agent-device-forget');await close();}catch(error){message(error);}finally{busy=false;await refresh();}
 });
 async function decide(e,answer){
  if(!e.isTrusted||busy||!state.pending)return;busy=true;paint();const nonce=state.pending.nonce;
  try{await close();await cmd('agent-device-decide',{nonce,approve:answer});}catch(error){message(error);}finally{busy=false;await refresh();}
 }
 approve.addEventListener('click',e=>void decide(e,true));deny.addEventListener('click',e=>void decide(e,false));
 window.addEventListener('resize',position);
 window.__TAURI__.event.listen('minternet:agent-device-state',()=>void refresh()).catch(()=>{});
 // No inactive background polling, no remote traffic from chrome JS.
 setInterval(()=>{if(open||state.active)void refresh();},1200);
 setInterval(()=>{if(open&&state.enrollmentAvailable&&!state.active)void refreshEnrollment();},3500);
 void refresh();
})();
