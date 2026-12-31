'use strict';
// The restored tab is already selected natively before the browser is shown.
// Keep the browser window hidden until this trusted, opaque chrome surface is
// rendered; do not reveal a white or unpainted website WebView2 at startup.
(() => {
  if (!window.__minternetStartupArmed) return;
  const root=document.documentElement;
  const curtain=document.getElementById('startupCurtain');
  const status=document.getElementById('startupCurtainStatus');
  const retry=document.getElementById('startupCurtainRetry');
  if (!curtain) return;
  // The WebView2 initialization script can run again after chrome itself
  // reloads. Its original true flag is NOT proof startup is still active.
  // The native, one-use restoration lease is authoritative.
  let completed=false,requested=false;
  let failureTimer=null;
  function failure(){
    if(completed)return;
    if(status)status.textContent='The last tab has not rendered yet. Retry without losing your session, or use any browser menu or choose another tab above.';
    if(retry)retry.hidden=false;
  }
  window.minternetStartup={
    finish(){
      if(completed)return;
      completed=true;
      clearTimeout(failureTimer);
      root.classList.remove('minternet-startup-armed');
      curtain.setAttribute('aria-hidden','true');
    },
    failed:failure
  };
  retry?.addEventListener('click',async()=>{
    if(completed)return;
    retry.disabled=true;
    if(status)status.textContent='Retrying the last tab…';
    // The native startup curtain remains in place while reloading.
    await window.minternet?.command('reload');
    retry.disabled=false;
    failureTimer=setTimeout(failure,12000);
  });
  async function present(){
    if(completed||requested)return;
    const box=curtain.getBoundingClientRect();
    const style=getComputedStyle(curtain);
    // Secondary fallback for the native chrome-ready callback.
    // A hidden WebView2 window can suspend animation frames indefinitely.
    // This proof is local: no untrusted website can decide when to show it.
    if(style.display==='none'||style.backgroundColor==='rgba(0, 0, 0, 0)'||
       box.height<120||box.width<300){
      setTimeout(present,150);
      return;
    }
    requested=true;
    const result=await window.minternet?.command('startup-present',{curtainReady:true});
    if(result?.message){
      requested=false;
      if(status)status.textContent='Preparing the browser window…';
      setTimeout(present,350);
    }
  }
  void (async()=>{
    const state=await window.minternet?.command('startup-status');
    if(completed||state?.armed!==true)return;
    root.classList.add('minternet-startup-armed');
    curtain.setAttribute('aria-hidden','false');
    setTimeout(present,80);
    failureTimer=setTimeout(failure,12000);
  })();
})();
