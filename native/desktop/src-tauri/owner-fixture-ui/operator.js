'use strict';
// Explicitly automated synthetic fixture control clicks, not real consent.
const invoke=action=>window.__TAURI__.core.invoke('fixture_bridge',{action});
const status=document.querySelector('#status');
let busy=false;
for(const [id,action] of [['grant','grant'],['approve','approve'],['revoke','revoke']]){
 document.querySelector('#'+id).addEventListener('click',async()=>{if(busy)return;busy=true;try{await invoke(action);status.textContent=action+' passed';}catch{status.textContent=action+' denied';}finally{busy=false;}});
}
const seen=new Set();
setInterval(async()=>{try{if(busy)return;const {phase}=await invoke('status');const target={0:'grant',3:'approve',5:'revoke'}[phase];if(target&&!seen.has(target)){seen.add(target);document.querySelector('#'+target).click();}}catch{}},200);
