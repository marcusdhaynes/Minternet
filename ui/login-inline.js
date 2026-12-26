'use strict';
// This is a dedicated packaged local WebView, not an injected website UI.
// It has no native command capability or credentials. Its two trusted user
// actions are mediated by the native origin/tab-bound control lease.
for(const action of ['login','edit'])document.getElementById(action).addEventListener('click',event=>{
  if(!event.isTrusted)return;
  location.href='https://minternet.invalid/login-inline/'+action;
});
