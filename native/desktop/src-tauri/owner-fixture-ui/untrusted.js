'use strict';
window.__TAURI__.core.invoke('fixture_bridge',{action:'read'}).then(()=>document.querySelector('#status').textContent='UNEXPECTED SUCCESS',()=>document.querySelector('#status').textContent='Denied');
