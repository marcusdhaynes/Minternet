'use strict';
(() => {
  // No bridge outside this owner's static fixture. Epochs are native challenge
  // values, not credentials. Stale replay is deliberately synthetic.
  const bridge=window.chrome?.webview;
  if(!bridge)return;
  let epoch=null, timer=null;
  bridge.addEventListener('message',({data})=>{
    if(data?.kind==='challenge'&&typeof data.epoch==='string'){
      epoch=data.epoch;
      if(typeof data.stale==='string')bridge.postMessage({op:'read',epoch:data.stale});
      bridge.postMessage({op:'read',epoch});
      clearInterval(timer);timer=setInterval(()=>bridge.postMessage({op:'read',epoch}),250);
    }else if(data?.kind==='revoked'&&epoch){clearInterval(timer);bridge.postMessage({op:'read',epoch});}
  });
})();
