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
    <p style="margin:0 0 8px;max-width:52ch">Sign in with the same Somniel account as Confluence and explicitly enable persistent hosting once on this device. While Minternet is running, individually approved friends can connect through Access, including after restarting the browser. Sharing includes the desktop and system sound when available. Use the toolbar indicator to stop sharing at any time.</p>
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
  if(indicator)indicator.onclick=()=>void change('screen-access-set-enabled',{enabled:false});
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
    if(indicator){indicator.hidden=!state.enabled&&!state.hosting;indicator.textContent=state.hosting?'● Sharing · Stop':state.ready?'● Host online · Stop':'● Host waiting · Stop';indicator.title=state.hosting?'Screen sharing with '+(state.viewer||'an approved friend')+' — click to stop':'Persistent Confluence hosting enabled — click to take offline';indicator.style.color=state.hosting?'#ff5757':state.ready?'#36b37e':'#d5a44b';}
    status.textContent=state.hosting
      ? `${state.viewer||'A friend'} is viewing this screen now.`
      : (state.status||'');
  }
  let busy=false,refreshing=false,uiGeneration=0;
  async function refresh(){if(busy||refreshing)return;refreshing=true;const g=uiGeneration;try{const state=await command('screen-access-get');if(!busy&&g===uiGeneration)render(state);}catch{/* keep last */}finally{refreshing=false;}}
  async function change(name,value){if(busy)return;busy=true;uiGeneration++;try{render(await command(name,value));}catch(error){status.textContent=String(error?.message||error);}finally{busy=false;}}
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
