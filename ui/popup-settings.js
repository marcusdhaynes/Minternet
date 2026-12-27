'use strict';
// Native-only, local policy. A website receives no setting-changing commands.
(() => {
  const $=id=>document.getElementById(id), api=window.minternet;
  const mode=$('popupBlockerMode'),video=$('popupBlockerVideoControls'),
    hosts=$('popupBlockerAllowedHosts'),save=$('popupBlockerSave'),
    reset=$('popupBlockerReset'),status=$('popupBlockerStatus');
  if(!mode||!video||!hosts||!save||!reset||!status)return;
  if(!window.__TAURI__||!api){
    mode.disabled=video.disabled=hosts.disabled=save.disabled=reset.disabled=true;
    status.textContent='Popup blocking is enforced in the native Minternet app.';
    return;
  }
  const defaults=()=>({mode:'strong',allowedHosts:[],protectVideoControls:true});
  async function command(name,value){
    const result=await api.command(name,value);
    if(!result||result.message||!result.policy)throw Error(result?.message||'Popup settings unavailable');
    return result;
  }
  function fill(result,extra=''){
    mode.value=result.policy.mode;
    video.checked=result.policy.protectVideoControls!==false;
    hosts.value=(result.policy.allowedHosts||[]).join('\n');
    const note=result.nativeUserGesture?'':' Standard mode uses deliberate link evidence on this platform.';
    status.textContent=(extra?extra+' ':'')+
      (result.blocked||0)+' blocked in this regular browsing session.'+note;
  }
  async function refresh(){
    try{fill(await command('popup-blocker-get'));}catch(e){status.textContent='Could not load popup settings: '+String(e.message||e);}
  }
  async function persist(value){
    mode.disabled=video.disabled=hosts.disabled=save.disabled=reset.disabled=true;
    try{fill(await command('popup-blocker-set',value),'Saved.');}
    catch(e){status.textContent='Not changed: '+String(e.message||e);}
    finally{mode.disabled=video.disabled=hosts.disabled=save.disabled=reset.disabled=false;}
  }
  save.addEventListener('click',()=>void persist({
    mode:mode.value,protectVideoControls:video.checked,
    allowedHosts:hosts.value.split(/[\s,;]+/).filter(Boolean)
  }));
  reset.addEventListener('click',()=>void persist(defaults()));
  // Refresh aggregate without storing destinations or adding a popup alert.
  $('settings')?.addEventListener('click',()=>void refresh());
  void refresh();
})();
