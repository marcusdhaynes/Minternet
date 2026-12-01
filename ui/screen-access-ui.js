'use strict';
// A single explicit device connection authorizes persistent hosting. Native
// authorization and each friend's existing Access privilege remain mandatory.
(() => {
  const api=window.minternet;
  const panel=document.getElementById('bookmarkSettings');
  const indicator=document.getElementById('screenAccessIndicator');
  if(!api||!panel)return;
  const command=(name,value)=>api.command(name,value);
  const section=document.createElement('section');
  section.id='screenAccessSettings';section.className='screen-access-settings confluence-compact';
  section.innerHTML=`
    <div class="confluence-popup-state"><span data-dot></span><strong data-state-label>Checking…</strong><small data-account></small></div>
    <p data-detail role="status"></p>
    <div class="confluence-action-row"><button type="button" data-primary>Connect Device</button><button type="button" data-web>Open Confluence ↗</button><button type="button" data-signout hidden>Disconnect</button></div>
    <form data-connect-form hidden autocomplete="on">
      <p>Connecting this device enables persistent desktop and system audio access for friends you approve in Confluence.</p>
      <input id="screenAccessEmail" name="username" type="email" autocomplete="username" placeholder="Somniel email" aria-label="Somniel email" required>
      <input id="screenAccessPassword" name="password" type="password" autocomplete="current-password" placeholder="Password" aria-label="Password" required>
      <div class="confluence-action-row"><button type="submit" data-submit>Connect &amp; Authorize</button><button type="button" data-cancel>Cancel</button></div>
    </form>
    <details data-relay-settings>
      <summary>Network relay <small data-relay-state></small></summary>
      <p>Optional TURN fallback for restrictive networks. Configure an authorized relay once on this device. Direct connections remain preferred.</p>
      <form data-relay-form autocomplete="off">
        <textarea data-relay-urls rows="2" placeholder="turn:relay.example.com:3478?transport=udp" aria-label="TURN server URLs, one per line" required></textarea>
        <input data-relay-user type="text" placeholder="TURN username" aria-label="TURN username" required>
        <input data-relay-password type="password" autocomplete="new-password" placeholder="TURN credential" aria-label="TURN credential" required>
        <div class="confluence-action-row"><button type="submit">Save relay</button><button type="button" data-relay-clear>Clear</button></div>
      </form>
    </details>`;
  const footer=panel.querySelector('.bookmark-settings-foot');
  if(footer)panel.insertBefore(section,footer);else panel.append(section);
  const popup=document.createElement('section');
  popup.id='confluencePopup';popup.className='confluence-popup confluence-compact';popup.hidden=true;
  popup.setAttribute('role','dialog');popup.setAttribute('aria-label','Confluence extension');
  popup.innerHTML=`<div class="confluence-popup-header"><strong>Confluence</strong><button type="button" data-close aria-label="Close">×</button></div>
    <div class="confluence-popup-state"><span data-dot></span><strong data-state-label>Checking…</strong><small data-account></small></div>
    <p data-detail role="status"></p>
    <div class="confluence-action-row"><button type="button" data-primary>Connect Device</button><button type="button" data-web>Open ↗</button><button type="button" data-signout hidden>Disconnect</button></div>`;
  document.body.append(popup);
  const q=(root,selector)=>root.querySelector(selector);
  const form=q(section,'[data-connect-form]'),email=q(section,'#screenAccessEmail'),password=q(section,'#screenAccessPassword');
  let current=null,busy=false,refreshing=false,uiGeneration=0,notice='';
  function position(){
    if(popup.hidden||!indicator)return;
    const rect=indicator.getBoundingClientRect();
    popup.style.left=Math.max(4,Math.min(innerWidth-popup.offsetWidth-4,rect.right-popup.offsetWidth))+'px';
    popup.style.top=(rect.bottom+4)+'px';
    popup.style.maxHeight=Math.max(40,innerHeight-rect.bottom-8)+'px';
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
  }
  function connectForm(){
    openSettings();form.hidden=false;email.focus();
  }
  function openWeb(){
    closeMenu();
    void command('new-url','https://marcusdhaynes.github.io/Confluence/').catch(error=>window.minternetToast?.(String(error?.message||error)));
  }
  function setNotice(message){notice=message;render(current);}
  function render(state){
    if(state)current=state;
    const s=current||{};
    const kind=s.hosting?'sharing':s.supported===false?'unavailable':!s.signedIn?'offline':!s.enabled?'paused':s.ready?'ready':'waiting';
    const label={sharing:'Sharing',ready:'Online',waiting:'Connecting…',offline:'Not connected',paused:'Paused',unavailable:'Unavailable'}[kind];
    const detail=notice||(s.hosting?(s.viewer||'An approved friend')+' is connected.':
      kind==='waiting'?(s.status||'Connecting to Confluence…'):
      kind==='unavailable'?'Windows native hosting is required.':'');
    if(indicator){
      indicator.dataset.state=kind;indicator.title='Confluence · '+label;
      indicator.setAttribute('aria-label',indicator.title);
    }
    for(const root of [section,popup]){
      root.dataset.state=kind;q(root,'[data-state-label]').textContent=label;
      const account=q(root,'[data-account]');account.textContent=s.signedIn?(s.email||'Somniel account'):'';account.title=account.textContent;
      account.hidden=!account.textContent;
      const info=q(root,'[data-detail]');info.textContent=detail;info.hidden=!detail;
      const primary=q(root,'[data-primary]');
      primary.textContent=!s.signedIn?'Connect Device':s.hosting?'Stop & Pause':s.enabled?'Pause':'Resume';
      primary.disabled=busy||s.supported===false;
      const signout=q(root,'[data-signout]');signout.hidden=!s.signedIn;signout.disabled=busy;
    }
    q(form,'[data-submit]').disabled=busy;
    q(section,'[data-relay-state]').textContent=s.relayConfigured?'· Configured':'· Direct only';
    q(section,'[data-relay-clear]').disabled=busy||!s.relayConfigured;
    q(section,'[data-relay-form] button[type=submit]').disabled=busy||s.supported===false;
    if(s.signedIn){form.hidden=true;password.value='';}
    position();
  }
  async function refresh(){
    if(busy||refreshing)return;refreshing=true;const g=uiGeneration;
    try{const state=await command('screen-access-get');if(!busy&&g===uiGeneration)render(state);}
    catch(error){if(!current)setNotice('Confluence status unavailable.');}
    finally{refreshing=false;}
  }
  async function change(name,value){
    if(busy)return;busy=true;uiGeneration++;notice='';render(current);
    try{const result=await command(name,value);notice='';render(result);}
    catch(error){notice=String(error?.message||error);render(current);}
    finally{busy=false;render(current);}
  }
  function primary(){
    if(busy)return;
    if(!current?.signedIn){connectForm();return;}
    void change('screen-access-set-enabled',{enabled:!current.enabled&&!current.hosting,consentVersion:3});
  }
  for(const root of [section,popup]){
    q(root,'[data-primary]').addEventListener('click',primary);
    q(root,'[data-web]').addEventListener('click',openWeb);
    q(root,'[data-signout]').addEventListener('click',()=>void change('screen-access-sign-out'));
  }
  form.addEventListener('submit',async event=>{
    event.preventDefault();if(busy)return;
    const credentials={email:email.value.trim(),password:password.value,consentVersion:3};
    password.value='';await change('screen-access-sign-in',credentials);credentials.password='';
  });
  const relayForm=q(section,'[data-relay-form]');
  relayForm.addEventListener('submit',async event=>{
    event.preventDefault();if(busy)return;
    const secret=q(relayForm,'[data-relay-password]');
    const config={urls:q(relayForm,'[data-relay-urls]').value,username:q(relayForm,'[data-relay-user]').value,credential:secret.value};
    secret.value='';await change('screen-access-relay-save',config);config.credential='';
    if(current?.relayConfigured)relayForm.reset();
  });
  q(relayForm,'[data-relay-clear]').addEventListener('click',()=>{relayForm.reset();void change('screen-access-relay-clear');});
  q(form,'[data-cancel]').addEventListener('click',()=>{form.hidden=true;password.value='';});
  indicator?.addEventListener('click',()=>{
    if(!popup.hidden){closeMenu();return;}
    popup.hidden=false;indicator.setAttribute('aria-expanded','true');
    if(window.__TAURI__)void command('chrome-overlay',true).catch(()=>{});
    position();void refresh();q(popup,'[data-close]').focus();
  });
  q(popup,'[data-close]').addEventListener('click',()=>{closeMenu();indicator?.focus();});
  document.addEventListener('pointerdown',event=>{
    if(!popup.hidden&&!popup.contains(event.target)&&!indicator?.contains(event.target))closeMenu();
  },true);
  document.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&!popup.hidden){event.preventDefault();closeMenu();indicator?.focus();}
  },true);
  window.addEventListener('resize',position);window.addEventListener('blur',closeMenu);
  if(window.__TAURI__?.event?.listen){
    void window.__TAURI__.event.listen('minternet:screen-access',event=>{if(!busy)render(event.payload);});
  }
  render(null);setInterval(()=>{void refresh();},3000);void refresh();
})();
