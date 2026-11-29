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
    <p style="margin:0 0 8px;max-width:52ch">Sign in once with the Somniel
      account you use in Confluence. After that, a friend you have given
      access permissions in Confluence can view this screen when they press
      Access &mdash; no prompt and no click needed here. Sharing always
      includes system sound.</p>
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
        Allow permitted friends to view this screen</label>
      <p id="screenAccessStatus" role="status" style="margin:6px 0"></p>
    </div>`;
  const footer=panel.querySelector('.bookmark-settings-foot');
  if(footer)panel.insertBefore(section,footer);else panel.append(section);
  const $=id=>section.querySelector('#'+id);
  const email=$('screenAccessEmail'),password=$('screenAccessPassword'),
    signIn=$('screenAccessSignIn'),signOut=$('screenAccessSignOut'),
    enabled=$('screenAccessEnabled'),status=$('screenAccessStatus');
  function render(state){
    if(!state)return;
    email.value=state.email||'';
    email.disabled=password.disabled=signIn.disabled=!!state.signedIn;
    signOut.disabled=!state.signedIn;
    enabled.checked=!!state.enabled;
    enabled.disabled=!state.signedIn;
    status.textContent=state.hosting
      ? `${state.viewer||'A friend'} is viewing this screen now.`
      : (state.status||'');
  }
  async function refresh(){
    try{render(await command('screen-access-get'));}catch{/* keep last */}
  }
  signIn.addEventListener('click',async()=>{
    status.textContent='Signing in…';
    try{
      render(await command('screen-access-sign-in',
        {email:email.value.trim(),password:password.value}));
      password.value='';
    }catch(error){status.textContent=String(error?.message||error);}
  });
  signOut.addEventListener('click',async()=>{
    try{render(await command('screen-access-sign-out'));}
    catch(error){status.textContent=String(error?.message||error);}
  });
  enabled.addEventListener('change',async()=>{
    try{render(await command('screen-access-set-enabled',
      {enabled:enabled.checked}));}
    catch(error){status.textContent=String(error?.message||error);}
  });
  if(window.__TAURI__?.event?.listen){
    void window.__TAURI__.event.listen('minternet:screen-access',
      event=>render(event.payload));
  }
  setInterval(()=>{if(!panel.hidden)void refresh();},3000);
  void refresh();
})();
