'use strict';
// Somniel Login — the identical canonical Somniel Login used by every Somniel
// app. The login UI and identity logic are NOT copied into Minternet: both
// load at runtime from the canonical hosted modules, always latest
// (?load=Date.now(), no version pinning), so any Somniel Login change
// propagates to Minternet automatically with no per-app edit. Google and
// Telegram are the working providers; the panel itself grays out the rest
// and hides email/password. Browsing stays ungated: if the canonical
// modules cannot load, Minternet keeps working exactly as before and the
// existing Google Account sync, vaults and data are untouched.
//
// Sign-in completion: on the GitHub Pages origin the OAuth flow follows the
// portal relay pattern (PKCE verifier + nonce stored locally, navigate to
// the portal callback with #minternet_oauth=1, the portal returns
// ?minternet_oauth=<nonce>&code=... for exchangeCode on boot). The native
// chrome origins (Tauri / Android appassets) cannot receive that redirect
// and the chrome WebView must never navigate away, so there a provider
// click opens the identical hosted Somniel Login portal in an ordinary
// Minternet tab instead. A session already stored for this origin is
// restored and shown as the canonical account view either way.
(()=>{
  const PANEL_URL='https://marcusdhaynes.github.io/Somniel/somniel-login/v1/panel.mjs';
  const IDENTITY_URL='https://marcusdhaynes.github.io/Somniel/somniel-login/v1/identity.mjs';
  const ACCOUNT_URL='https://marcusdhaynes.github.io/Somniel/somniel-login/v1/account-manager.mjs';
  const CALLBACK='https://marcusdhaynes.github.io/Somniel/somniel-login/account/';
  const OWNER_CALLBACK='https://marcusdhaynes.github.io/Minternet/';
  const OWNER_APP='minternet-pages';
  const OWNER_BASE='https://marcusdhaynes.github.io/Somniel/somniel-login/v1/';
  const ownerHere=()=>location.origin+location.pathname===OWNER_CALLBACK&&window.top===window;
  let ownerPromise=null;
  function ownerAdapter(){
    if(!ownerHere())return Promise.resolve(null);
    if(!ownerPromise)ownerPromise=(async()=>{
      try{
        const stamp='?load='+Date.now();
        const [{qualifiedShellagramOwnerConsent},{createDirectOwnerConsentAdapter},account]=await Promise.all([
          import(OWNER_BASE+'shellagram-owner-consent-config.mjs'+stamp),
          import(OWNER_BASE+'direct-owner-consent-client.mjs'+stamp),getIdentity()
        ]);
        const config=qualifiedShellagramOwnerConsent(OWNER_APP,OWNER_CALLBACK);
        if(!config)return null;
        return createDirectOwnerConsentAdapter({...config,identity:account,storage:sessionStorage,appId:OWNER_APP,postLaunch:({action,launch})=>{
          if(action!=='https://shellagram.somniel.com/sso/owner-from-app/start')throw Error('Unregistered owner approval service');
          const form=document.createElement('form');form.method='POST';form.action=action;form.hidden=true;
          const input=document.createElement('input');input.type='hidden';input.name='launch';input.value=launch;form.appendChild(input);
          document.body.appendChild(form);form.submit();
        }});
      }catch{return null;}
    })();
    return ownerPromise;
  }
  const SESSION_KEY='minternet.somniel.session.v1';
  const PENDING_KEY='minternet.oauth.pending.v1';
  const RETURN_PARAM='minternet_oauth';
  const root=document.getElementById('somnielLoginMount');
  const stateEl=document.getElementById('somnielLoginState');
  const statusEl=document.getElementById('somnielLoginStatus');
  if(!root)return;
  const onPagesOrigin=location.origin==='https://marcusdhaynes.github.io';
  let modulesPromise=null,identity=null,user=null,username='',authError='',initPromise=null,rendered=false;
  const keepConsent=()=>{try{return localStorage.getItem('somniel.keepSignedIn.v1')==='1';}catch{return false;}};
  function loadModules(){
    if(!modulesPromise){
      const stamp='?load='+Date.now();
      const timeout=new Promise((_,reject)=>setTimeout(()=>reject(new Error('Somniel Login load timed out.')),8000));
      modulesPromise=Promise.race([Promise.all([
        import(PANEL_URL+stamp),import(IDENTITY_URL+stamp),import(ACCOUNT_URL+stamp)
      ]),timeout]).then(([panel,identityApi,accountApi])=>{
        if(typeof panel.mountSomnielLogin!=='function'||
           typeof panel.showSomnielAccount!=='function'||
           typeof panel.showSomnielSignIn!=='function'||
           typeof panel.refreshSomnielAccount!=='function'||
           typeof panel.applyProviderAvailability!=='function'||
           typeof panel.VERSION!=='string'||
           typeof identityApi.SomnielIdentity!=='function'||
           typeof identityApi.oauthURL!=='function')throw new Error('Somniel Login modules are incompatible.');
        return {panel,identityApi,accountApi};
      }).catch(err=>{modulesPromise=null;throw err;});
    }
    return modulesPromise;
  }
  async function getIdentity(){
    const {identityApi}=await loadModules();
    if(!identity){
      const keep=keepConsent();
      identity=new identityApi.SomnielIdentity(undefined,undefined,keep?localStorage:sessionStorage,{sessionKey:keep?identityApi.SHARED_SESSION_KEY:SESSION_KEY});
    }
    return identity;
  }
  const encode=bytes=>btoa(String.fromCharCode(...bytes)).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
  async function beginOAuth(provider,requested=false){
    if(!onPagesOrigin){
      // Native chrome: never navigate the chrome WebView. Open the identical
      // hosted Somniel Login in an ordinary tab; browsing is unaffected.
      if(window.minternet?.command){
        await window.minternet.command('new-url',CALLBACK);
        window.minternetBookmarks?.closeOverlay?.();
        if(statusEl)statusEl.textContent='Somniel Login opened in a new tab.';
        return;
      }
      location.assign(CALLBACK);
      return;
    }
    const verifier=encode(crypto.getRandomValues(new Uint8Array(32)));
    const nonce=encode(crypto.getRandomValues(new Uint8Array(24)));
    const challenge=encode(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(verifier))));
    const pending=JSON.stringify({verifier,nonce,provider,started:Date.now()});
    const owner=await ownerAdapter();const captured=owner?.capture({requested,provider,challenge})===true;
    try{sessionStorage.setItem(PENDING_KEY,pending);}catch{}
    try{localStorage.setItem(PENDING_KEY,pending);}catch{}
    const params=new URLSearchParams({[RETURN_PARAM]:'1',origin:location.origin,nonce,provider,challenge});
    if(captured&&provider==='custom:telegram')params.set('owner_consent','1');
    location.assign(CALLBACK+'#'+params.toString());
  }
  function applyKeep(){
    const box=root.querySelector('#keepSignedIn');
    const keep=box?box.checked:keepConsent();
    try{if(keep)localStorage.setItem('somniel.keepSignedIn.v1','1');else localStorage.removeItem('somniel.keepSignedIn.v1');}catch{}
    loadModules().then(({identityApi})=>{
      if(!identity)return;
      if(keep)identity.useStorage(localStorage,identityApi.SHARED_SESSION_KEY);
      else if(identity.sessionKey===identityApi.SHARED_SESSION_KEY)identity.useStorage(sessionStorage,SESSION_KEY);
    }).catch(()=>{});
  }
  function updateState(){
    if(stateEl)stateEl.textContent=user?(username?'@'+username:'Signed in'):'Not signed in';
  }
  function init(){
    if(initPromise)return initPromise;
    initPromise=(async()=>{
      try{
        const url=new URL(location.href);
        const account=await getIdentity();
        const ownerReturn=url.searchParams.has('shellagram_state')||url.searchParams.has('shellagram_result');
        const incoming=url.href;
        if(ownerReturn){
          url.searchParams.delete('shellagram_state');url.searchParams.delete('shellagram_result');
          history.replaceState(null,'',url.pathname+url.search+url.hash);
        }
        if(url.searchParams.has(RETURN_PARAM)){
          const nonce=url.searchParams.get(RETURN_PARAM),code=url.searchParams.get('code'),failed=url.searchParams.has('error');
          let pending=null;
          try{pending=JSON.parse(sessionStorage.getItem(PENDING_KEY)||localStorage.getItem(PENDING_KEY)||'null');}catch{}
          try{sessionStorage.removeItem(PENDING_KEY);}catch{}
          try{localStorage.removeItem(PENDING_KEY);}catch{}
          for(const key of [RETURN_PARAM,'code','error','error_description'])url.searchParams.delete(key);
          history.replaceState(null,'',url.pathname+url.search+url.hash);
          if(failed||!code||code.length>2048||!pending||pending.nonce!==nonce||!/^[-A-Za-z0-9_]{43}$/.test(pending.verifier||'')||!Number.isFinite(pending.started)||Date.now()-pending.started<0||Date.now()-pending.started>600000)throw new Error('Somniel sign-in could not be completed. Open Somniel Login and try again.');
          await account.exchangeCode(code,pending.verifier);
          const owner=await ownerAdapter();
          if(owner&&!ownerReturn)await owner.afterPkce({provider:pending.provider,verifier:pending.verifier,verifiedSignIn:true});
          else if(owner)owner.clear();
        }else await account.restore();
        user=account.signedIn?await account.getUser():null;
        if(ownerReturn&&user){const owner=await ownerAdapter();await owner?.completeOwnerReturn(incoming);}
        if(user){const {accountApi}=await loadModules();try{username=await accountApi.readUsername(account,user.id)||'';}catch{username='';}}
      }catch(err){user=null;username='';authError=err?.message||'Somniel Login is unavailable right now.';}
      updateState();
    })();
    return initPromise;
  }
  async function render(){
    if(statusEl)statusEl.textContent='';
    try{
      const {panel}=await loadModules();
      const account=await getIdentity();
      await init();
      const owner=await ownerAdapter();
      const mounted=owner?panel.mountSomnielLogin(root,{appName:'your Minternet workspace',compact:true,inlineAccount:true,shellagramConsent:{officialOwnerApprovalReady:true,startOfficialOwnerApproval:owner.afterPkce}}):panel.mountSomnielLogin(root,{appName:'your Minternet workspace',compact:true,inlineAccount:true});
      root.dataset.somnielVersion=panel.VERSION||'';
      root.dataset.somnielSource='live';
      rendered=true;
      if(user){
        panel.showSomnielAccount(root,{identity:account,user,username,onSignOut:async()=>{
          try{await account.signOut();}catch{}
          user=null;username='';updateState();render();
        }});
        return;
      }
      if(authError&&statusEl)statusEl.textContent=authError;
      const box=root.querySelector('#keepSignedIn');
      if(box){box.checked=keepConsent();box.addEventListener('change',applyKeep);}
      const available=await account.providers().catch(()=>({}));
      panel.applyProviderAvailability(root,available);
      for(const btn of root.querySelectorAll('[data-provider-id]')){
        btn.addEventListener('click',async(event)=>{
          const info=(panel.PROVIDERS||[]).find(p=>p.id===btn.dataset.providerId);
          const provider=info&&info.auth;
          if(!provider||btn.disabled||available[provider]!==true)return;
          try{const requested=mounted.shellagramConsent?.takeIntent(provider,event)===true;if(statusEl)statusEl.textContent='';applyKeep();await beginOAuth(provider,requested);}
          catch(err){if(statusEl)statusEl.textContent=err?.message||'Sign-in could not be started.';}
        });
      }
    }catch(err){
      rendered=false;
      root.replaceChildren();
      const p=document.createElement('p');
      p.textContent='Somniel Login could not be loaded. '+(err?.message||'Check your connection and try again.');
      const link=document.createElement('a');
      link.href=CALLBACK;link.target='_blank';link.rel='noopener noreferrer';link.textContent='Open your Somniel account';
      const note=document.createElement('p');
      note.append(link,document.createTextNode(' — Minternet keeps working as before.'));
      const retry=document.createElement('button');
      retry.type='button';retry.textContent='Retry Somniel Login';
      retry.addEventListener('click',()=>{initPromise=null;render();});
      root.append(p,note,retry);
    }
  }
  // Render lazily the first time Settings is opened, so startup and browsing
  // never wait on the canonical modules. Boot immediately only when
  // returning from OAuth or a session already exists for this origin.
  const settings=document.getElementById('bookmarkSettings');
  if(settings&&typeof MutationObserver==='function'){
    const observer=new MutationObserver(()=>{
      if(!settings.hidden&&!rendered)render();
    });
    observer.observe(settings,{attributes:true,attributeFilter:['hidden']});
  }
  try{
    const params=new URL(location.href).searchParams;
    const returning=params.has(RETURN_PARAM)||params.has('shellagram_state')||params.has('shellagram_result');
    const stored=localStorage.getItem(SESSION_KEY)||sessionStorage.getItem(SESSION_KEY)||(keepConsent()&&localStorage.getItem('somniel.identity.shared.v1'));
    if(returning||stored)init().then(()=>{if(returning)render();});
  }catch{}
  window.minternetSomnielLogin={render,init};
})();
