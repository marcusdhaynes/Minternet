'use strict';
const traceStage=stage=>{document.title='fixture:'+stage;};
window.addEventListener('error',()=>traceStage('error'));
traceStage('loaded');
const ipcReady=typeof window.__TAURI__?.core?.invoke==='function';
traceStage(ipcReady?'ipc-ok':'ipc-missing');
const invoke=action=>window.__TAURI__.core.invoke('fixture_bridge',{action});
const status=document.querySelector('#status');
let busy=false;
for(const [id,action] of [['read','read'],['preview','preview'],['commit','commit'],['probe','probe-after-revoke']]){
 document.querySelector('#'+id).addEventListener('click',async()=>{if(busy)return;busy=true;try{const result=await invoke(action);status.textContent=JSON.stringify(result);traceStage(action+'-ok');}catch{status.textContent=action+' denied';traceStage(action+'-denied');}finally{busy=false;}});
}
invoke('approve').catch(()=>{status.textContent='Self-approval denied'});
const seen=new Set();let firstStatus=true;
setInterval(async()=>{try{if(busy)return;const {phase}=await invoke('status');if(firstStatus){firstStatus=false;traceStage('status-ok');}const target={1:'read',2:'preview',4:'commit',6:'probe'}[phase];if(target&&!seen.has(target)){seen.add(target);document.querySelector('#'+target).click();}}catch{if(firstStatus){firstStatus=false;traceStage('status-denied');}}},200);
