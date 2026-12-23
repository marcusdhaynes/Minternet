'use strict';
window.chrome?.webview?.postMessage('minternet-owner-origin-fixture:'+JSON.stringify({op:'read',runtime_id:chrome.runtime?.id,epoch:'00000000000000000000000000000000'}));
