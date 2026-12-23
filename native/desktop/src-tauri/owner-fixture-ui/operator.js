'use strict';
const traceStage=stage=>{document.title='fixture:'+stage;};
window.addEventListener('error',()=>traceStage('error'));
traceStage('loaded');
const ipcReady=typeof window.__TAURI__?.core?.invoke==='function';
traceStage(ipcReady?'ipc-ok':'ipc-missing');
// Explicitly automated synthetic fixture control clicks, not real consent.
const invoke=action=>window.__TAURI__.core.invoke('fixture_bridge',{action});
const status=document.querySelector('#status');
let busy=false;
for(const [id,action] of [['grant','grant'],['approve','approve'],['revoke','revoke']]){
 document.querySelector('#'+id).addEventListener('click',async()=>{if(busy)return;busy=true;try{await invoke(action);status.textContent=action+' passed';traceStage(action+'-ok');}catch{status.textContent=action+' denied';traceStage(action+'-denied');}finally{busy=false;}});
}
const seen=new Set();let firstStatus=true;
setInterval(async()=>{try{if(busy)return;const {phase}=await invoke('status');if(firstStatus){firstStatus=false;traceStage('status-ok');}const target={0:'grant',3:'approve',5:'revoke'}[phase];if(target&&!seen.has(target)){seen.add(target);document.querySelector('#'+target).click();}}catch{if(firstStatus){firstStatus=false;traceStage('status-denied');}}},200);
