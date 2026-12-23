'use strict';
const traceStage=stage=>{document.title='fixture:'+stage;};
window.addEventListener('error',()=>traceStage('error'));
traceStage('loaded');
const ipcReady=typeof window.__TAURI__?.core?.invoke==='function';
traceStage(ipcReady?'ipc-ok':'ipc-missing');
window.__TAURI__.core.invoke('fixture_bridge',{action:'read'}).then(()=>{document.querySelector('#status').textContent='UNEXPECTED SUCCESS';traceStage('read-ok');},()=>{document.querySelector('#status').textContent='Denied';traceStage('read-denied');});
