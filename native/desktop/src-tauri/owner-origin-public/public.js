'use strict';
(()=>{const bridge=window.chrome?.webview;if(!bridge){document.title='fixture:ipc-missing';return;}document.title='fixture:public-script-ready';let attempts=0;const probe=()=>{bridge.postMessage({op:'read',epoch:'00000000000000000000000000000000'});};probe();const timer=setInterval(()=>{if(++attempts>=30){clearInterval(timer);return;}probe();},300);})();
