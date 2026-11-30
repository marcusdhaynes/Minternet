'use strict';
// Settings -> Confluence screen access. One-time Somniel sign-in; after
// that, friends who already hold Confluence access permissions can view
// this screen with no per-session click (native Minternet host).
(() => {
  const api=window.minternet;
  const panel=document.getElementById('bookmarkSettings');
  if(!api||!panel)return;
  const command=(name,value)=>api.command(name,value);
  const section=document.createElement('section');
  section.id='screenAccessSettings';
  section.className='screen-access-settings';
  section.innerHTML=`
    <h3 style="margin:14px 0 6px">Confluence screen access</h3>
    <p style="margin:0 0 8px;max-width:52ch">Sign in with the same Somniel account as Confluence and explicitly enable persistent hosting once on this device. While Minternet is running, individually approved friends can connect through Access, including after restarting the browser. Sharing includes the desktop and system sound when available. Use the Confluence toolbar button to view status, enable or disable hosting, or stop sharing.</p>
    <div class="screen-access-form">
      <label style="display:block;margin:6px 0">Email
        <input id="screenAccessEmail" type="email" autocomplete="username"
          style="display:block;width:100%;max-width:340px"></label>
      <label style="display:block;margin:6px 0">Password
        <input id="screenAccessPassword" type="password"
          autocomplete="current-password"
          style="display:block;width:100%;max-width:340px"></label>
      <div style="display:flex;gap:8px;margin:8px 0">
        <button id="screenAccessSignIn" type="button">Sign in</button>
        <button id="screenAccessSignOut" type="button">Sign out</button>
      </div>
      <label style="display:flex;gap:8px;align-items:center;margin:8px 0">
        <input id="screenAccessEnabled" type="checkbox">
        Enable persistent desktop hosting for approved friends (including after restart)</label>
      <p id="screenAccessStatus" role="status" style="margin:6px 0"></p>
    </div>`;
  const footer=panel.querySelector('.bookmark-settings-foot');
  if(footer)panel.insertBefore(section,footer);else panel.append(section);
  const indicator=document.getElementById('screenAccessIndicator');
  const popup=document.createElement('section');
  popup.id='confluencePopup';popup.className='confluence-popup';popup.hidden=true;
  popup.setAttribute('role','dialog');popup.setAttribute('aria-label','Confluence extension');
  popup.innerHTML=`<div class="confluence-popup-header"><strong>Confluence</strong><button type="button" data-close aria-label="Close Confluence menu">×</button></div>
    <div class="confluence-popup-state"><span data-dot></span><strong data-state-label>Checking status…</strong></div>
    <p data-detail role="status"></p><small data-account></small>
    <button type="button" data-toggle hidden></button>
    <button type="button" data-settings>Confluence Settings</button>
    <button type="button" data-signout hidden>Sign Out</button>`;
  document.body.append(popup);
  const q=selector=>popup.querySelector(selector);
  const toggle=q('[data-toggle]'),menuStatus=q('[data-detail]'),menuSignout=q('[data-signout]');
  let current=null;
  function position(){
    if(popup.hidden||!indicator)return;
    const rect=indicator.getBoundingClientRect();
    popup.style.left=Math.max(4,Math.min(innerWidth-popup.offsetWidth-4,rect.right-popup.offsetWidth))+'px';
    popup.style.top=(rect.bottom+5)+'px';
    popup.style.maxHeight=Math.max(40,innerHeight-rect.bottom-9)+'px';
  }
  function closeMenu(){
    if(popup.hidden)return;
    popup.hidden=true;indicator?.setAttribute('aria-expanded','false');
    if(window.__TAURI__)void command('chrome-overlay',false).catch(()=>{});
  }
  function openSettings(){
    closeMenu();
    if(panel.hidden)document.getElementById('settings')?.click();
    const category=section.closest('details');if(category)category.open=true;
    section.scrollIntoView({block:'nearest'});
    if(!current?.signedIn)email.focus();
  }
  indicator?.addEventListener('click',()=>{
    if(!popup.hidden){closeMenu();return;}
    popup.hidden=false;indicator.setAttribute('aria-expanded','true');
    if(window.__TAURI__)void command('chrome-overlay',true).catch(()=>{});
    position();void refresh();q('[data-close]').focus();
  });
  q('[data-close]').addEventListener('click',()=>{closeMenu();indicator?.focus();});
  q('[data-settings]').addEventListener('click',openSettings);
  toggle.addEventListener('click',()=>{
    if(!current||busy)return;
    // Enabling is an explicit local consent action. Disabling ends sharing
    // and prevents further sessions until the user enables hosting again.
    void change('screen-access-set-enabled',{enabled:!current.enabled&&!current.hosting,consentVersion:3});
  });
  menuSignout.addEventListener('click',()=>void change('screen-access-sign-out'));
  document.addEventListener('pointerdown',event=>{
    if(!popup.hidden&&!popup.contains(event.target)&&!indicator?.contains(event.target))closeMenu();
  },true);
  document.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&!popup.hidden){event.preventDefault();closeMenu();indicator?.focus();}
  },true);
  window.addEventListener('resize',position);
  window.addEventListener('blur',closeMenu);
  const $=id=>section.querySelector('#'+id);
  const email=$('screenAccessEmail'),password=$('screenAccessPassword'),
    signIn=$('screenAccessSignIn'),signOut=$('screenAccessSignOut'),
    enabled=$('screenAccessEnabled'),status=$('screenAccessStatus');
  function render(state){
    if(!state)return;
    if(state.signedIn||document.activeElement!==email&&!email.value)email.value=state.email||'';
    email.disabled=password.disabled=signIn.disabled=!!state.signedIn;
    signOut.disabled=!state.signedIn;
    enabled.checked=!!state.enabled;
    enabled.disabled=!state.signedIn||state.supported===false;
    current=state;
    const kind=state.hosting?'sharing':state.supported===false?'unavailable':!state.enabled?'offline':state.ready?'ready':'waiting';
    const label={sharing:'Sharing',ready:'Online',waiting:'Waiting for connection',offline:'Offline',unavailable:'Unavailable'}[kind];
    if(indicator){
      indicator.dataset.state=kind;indicator.title='Confluence · '+label;
      indicator.setAttribute('aria-label',indicator.title);
    }
    popup.dataset.state=kind;q('[data-state-label]').textContent=label;
    menuStatus.textContent=state.hosting?((state.viewer||'An approved friend')+' is viewing this screen.'):state.status||'';
    q('[data-account]').textContent=state.signedIn?(state.email||'Signed in'):'Not signed in';
    q('[data-settings]').textContent=state.signedIn?'Confluence Settings':'Sign In / Confluence Settings';
    toggle.hidden=!state.signedIn||state.supported===false;
    toggle.textContent=state.hosting?'Stop Sharing & Go Offline':state.enabled?'Disable Hosting':'Enable Hosting for Approved Friends';
    menuSignout.hidden=!state.signedIn;
    position();
    status.textContent=state.hosting
      ? `${state.viewer||'A friend'} is viewing this screen now.`
      : (state.status||'');
  }
  let busy=false,refreshing=false,uiGeneration=0;
  async function refresh(){if(busy||refreshing)return;refreshing=true;const g=uiGeneration;try{const state=await command('screen-access-get');if(!busy&&g===uiGeneration)render(state);}catch(error){if(!current)menuStatus.textContent='Cannot read hosting status: '+String(error?.message||error);}finally{refreshing=false;}}
  async function change(name,value){if(busy)return;busy=true;uiGeneration++;toggle.disabled=menuSignout.disabled=true;try{render(await command(name,value));}catch(error){status.textContent=menuStatus.textContent=String(error?.message||error);}finally{busy=false;toggle.disabled=menuSignout.disabled=false;}}
  signIn.addEventListener('click',async()=>{
    status.textContent='Signing in…';await change('screen-access-sign-in',{email:email.value.trim(),password:password.value});password.value='';
  });
  signOut.addEventListener('click',async()=>{
    await change('screen-access-sign-out');
  });
  enabled.addEventListener('change',async()=>{
    await change('screen-access-set-enabled',{enabled:enabled.checked,consentVersion:3});
  });
  if(window.__TAURI__?.event?.listen){
    void window.__TAURI__.event.listen('minternet:screen-access',
      event=>{if(!busy)render(event.payload);});
  }
  setInterval(()=>{void refresh();},3000);
  void refresh();
})();
