'use strict';
(() => {
  // No bridge outside this owner's static fixture. Epochs are native challenge
  // values, not credentials. Stale replay is deliberately synthetic.
  const bridge=window.chrome?.webview;
  if(!bridge){document.title='fixture:ipc-missing';return;}
  document.title='fixture:panel-script-ready';
  let epoch=null, timer=null;
  let attempts=0;const probe=setInterval(()=>{if(++attempts>=30){clearInterval(probe);return;}if(!epoch)bridge.postMessage('minternet-owner-origin-fixture:'+JSON.stringify({op:'read',runtime_id:chrome.runtime?.id,epoch:'00000000000000000000000000000000'}));},350);
  bridge.addEventListener('message',({data})=>{
    if(data?.kind==='challenge'&&typeof data.epoch==='string'){
      if(epoch===data.epoch)return;
      epoch=data.epoch;clearInterval(probe);
      if(typeof data.stale==='string')bridge.postMessage('minternet-owner-origin-fixture:'+JSON.stringify({op:'read',runtime_id:chrome.runtime?.id,epoch:data.stale}));
      bridge.postMessage('minternet-owner-origin-fixture:'+JSON.stringify({op:'read',runtime_id:chrome.runtime?.id,epoch}));
      clearInterval(timer);timer=setInterval(()=>bridge.postMessage('minternet-owner-origin-fixture:'+JSON.stringify({op:'read',runtime_id:chrome.runtime?.id,epoch})),250);
    }else if(data?.kind==='revoked'&&epoch){clearInterval(timer);bridge.postMessage('minternet-owner-origin-fixture:'+JSON.stringify({op:'read',runtime_id:chrome.runtime?.id,epoch}));}
  });
})();
