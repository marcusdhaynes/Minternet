'use strict';
const byId = id => document.getElementById(id);
const api = window.minternet;
let snapshot = { tabs: [], activeId: null, extensionsCount: 0 };
let lastUrl = 'about:blank';
let pendingTorSite=null,torBoundaryTimeout=0;
function paintTorBoundary(){
  const button=byId('torBoundaryAction');
  if(!button)return;
  const pending=pendingTorSite;
  button.hidden=!pending||pending.until<=performance.now()||snapshot.activeId!==pending.tabId||
    !snapshot.tabs.some(t=>t.id===pending.tabId&&t.tor);
  if(!button.hidden){
    button.title='Open '+pending.host+' in a fresh isolated Tor tab';
    button.setAttribute('aria-label',button.title);
  }
}

let reloadFeedbackUntil=0,reloadFeedbackTimer=0,reloadFeedbackTab=null;
function paintReload(active){
  const button=byId('reload');
  const spinning=Boolean(active?.loading || (active?.id===reloadFeedbackTab && performance.now()<reloadFeedbackUntil));
  button.classList.toggle('refresh-spinning',spinning);
  if(spinning)button.setAttribute('aria-busy','true');else button.removeAttribute('aria-busy');
}
let addressFocused = false;
// Navigation has to commit before old-homepage load callbacks may replace
// what the user typed. Preserve their submitted address until new URL arrives.
let pendingNavigation=null;
// Native site WebViews can steal focus when their homepage begins rendering.
// A fresh tab has a short, cancellable address-focus lease.
let focusLease=0;
let focusCancelled=false;
let focusTargetTabId=null;
let addressEditedSinceNew=false;
function focusNewTabAddress(){
  const target=snapshot.activeId;
  if(target===focusTargetTabId&&!focusCancelled&&document.activeElement===byId('address'))return;
  focusTargetTabId=target;
  addressEditedSinceNew=false;
  byId('address')?.removeAttribute('data-minternet-typed');
  const lease=++focusLease;
  focusCancelled=false;
  const field=byId('address');
  const tryFocus=()=>{
    if(lease!==focusLease||focusCancelled||snapshot.activeId!==target)return;
    // In a multi-WebView2 window, document.activeElement can still be the
    // input while the OS keyboard focus is actually owned by a site child.
    // Always reclaim the native chrome controller during the short lease.
    if(document.activeElement instanceof HTMLElement && document.activeElement.matches('input:not(#address),textarea,[contenteditable="true"]')){focusCancelled=true;return;}
    if(window.__TAURI__)void api.command('focus-address').catch(()=>{});
    field?.focus({preventScroll:true});
    if(!addressEditedSinceNew)field?.select();
  };
  tryFocus();
  // WebView2 hands focus to its site as navigation starts and ends.
  // Reclaim only while this is the newest tab, never after a user click.
  for(const delay of [80,220,480,850,1350,2100,3300,5200])setTimeout(tryFocus,delay);
}
document.addEventListener('pointerdown',event=>{
  if(!event.target.closest('#newTab,#newPrivate,#addressForm')) {
    focusCancelled=true;
  }
},true);
const PRIVATE_EYE='<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 12s3.7-5.7 9.5-5.7 9.5 5.7 9.5 5.7-3.7 5.7-9.5 5.7S2.5 12 2.5 12Z"/><circle cx="12" cy="12" r="2.7"/></svg>';

const command = async (name, value) => {
  try {
    const result = await api.command(name, value);
    if (result?.message) {
      if(name==='navigate')pendingNavigation=null;
      toast(result.message);
    }
    if(name==='new'||name==='new-private')focusNewTabAddress();
    return result;
  } catch {
    if(name.startsWith('tor')&&name!=='tor-status'){
      // Only use native readiness diagnostics, never a webpage-controlled
      // error or raw Tor log with relay/destination details.
      try{
        const state=await api.command('tor-status');
        const progress=Number(state?.bootstrapProgressPercent||0);
        const blockage=typeof state?.bootstrapBlockage==='string'?state.bootstrapBlockage:'';
        toast('Tor connection not completed · '+Math.min(100,Math.max(0,progress))+'%'+(blockage?' · '+blockage:'')+' · No direct fallback');
      }catch{toast('Tor action could not be completed. No direct fallback was used.');}
    }else toast('The action could not be completed.');
  }
};
function toast(message) {
  const el = byId('toast');
  el.textContent = String(message);
  el.classList.add('visible');
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => el.classList.remove('visible'), 3800);
}
function tabTooltip(tab) {
  if(tab.secretTab)return (tab.secretPending?'Unloaded · ':'')+
    (window.minternetSecretTabNames?.get(tab.id)||'Secret Tab');
  const title=tab.title || (tab.url?.startsWith('https://') ? new URL(tab.url).hostname : 'New Tab');
  return (tab.tor?'Tor · ':tab.private?'Private · ':'')+(tab.suspended ? 'Unloaded · ' : tab.loading ? 'Loading · ' : '') + title;
}
// Render previously visited site icons directly from compact, persistent
// verified image bytes. The first visit to a new host still needs a network
// fetch, but later tab creation/restoration never waits for its favicon.
const FAVICON_STORE='minternet.tab-favicons.v2';
const faviconCache=new Map();
// Browser-native icons are tab scoped, not just host scoped: distinct GitHub
// Pages projects share one hostname but publish different icons.
const nativeTabIcons=new Map();
const cachedIconPattern=/^data:image\/(?:png|jpeg|webp|x-icon);base64,[a-z0-9+/=]+$/i;
function siteIconKey(address){
  try{
    const u=new URL(address);
    if(!/^https?:$/.test(u.protocol))return '';
    const host=u.hostname.toLowerCase();
    // Project-specific site roots on shared GitHub Pages hosts.
    if(host.endsWith('.github.io')){
      const project=u.pathname.split('/').filter(Boolean)[0]||'';
      return project?host+'/'+project.toLowerCase():host;
    }
    return host;
  }catch{return '';}
}
function restoreFaviconCache(){
  try{
    const entries=JSON.parse(localStorage.getItem(FAVICON_STORE)||'[]');
    if(!Array.isArray(entries))return;
    let used=0;
    for(const item of entries.slice(-120)){
      if(!Array.isArray(item)||item.length!==2)continue;
      const [host,src]=item;
      if(typeof host!=='string'||!/^[a-z0-9.\/-]{1,300}$/.test(host)||
         typeof src!=='string'||src.length>125000||!cachedIconPattern.test(src))continue;
      used+=src.length;
      if(used>1400000)break;
      faviconCache.set(host,{src,loading:false,persisted:true,native:true});
    }
  }catch{}
}
restoreFaviconCache();
try{
  const thumbnails=JSON.parse(localStorage.getItem('minternet.bookmark-icon-thumbnails.v1')||'{}');
  for(const [address,png] of Object.entries(thumbnails||{}).slice(-180)){
    if(typeof png!=='string'||png.length>10000||
       !/^data:image\/png;base64,[a-z0-9+/=]+$/i.test(png))continue;
    const u=new URL(address),host=siteIconKey(address);
    if(u.protocol==='https:'&&!faviconCache.has(host)&&host)
      faviconCache.set(host,{src:png,loading:false,persisted:true});
  }
}catch{}
function persistFavicon(key,image){
  if(!window.__TAURI__||!key||!cachedIconPattern.test(image)||image.length>125000)return;
  if(!snapshot.tabs.some(t=>!t.private&&!t.secretTab&&siteIconKey(t.url)===key))return;
  try{
    const stored=JSON.parse(localStorage.getItem(FAVICON_STORE)||'[]');
    const map=new Map(Array.isArray(stored)?stored.filter(e=>Array.isArray(e)&&e.length===2):[]);
    map.delete(key);map.set(key,image);
    let entries=[...map.entries()].slice(-100);
    while(entries.length&&JSON.stringify(entries).length>1400000)entries.shift();
    localStorage.setItem(FAVICON_STORE,JSON.stringify(entries));
  }catch{}
}
function rememberFavicon(host,source){
  if(!window.__TAURI__||!source||!source.startsWith('https://'))return;
  const state=faviconCache.get(host);
  if(!state||state.persisted||state.persisting||state.native)return;
  if(!snapshot.tabs.some(t=>!t.private&&!t.secretTab&&siteIconKey(t.url)===host))return;
  state.persisting=true;
  void api.command('bookmark-icon-data',source).then(image=>{
    state.persisting=false;
    if(typeof image!=='string'||image.length>125000||!cachedIconPattern.test(image)||state.native)return;
    state.src=image;state.persisted=true;
    persistFavicon(host,image);
    refreshHostIcons(host);
  }).catch(()=>{state.persisting=false;});
}
function iconCandidates(host,page){
  const root='https://'+host;
  const key=siteIconKey(page),project=key.startsWith(host+'/')?key.slice(host.length+1):'';
  const base=project?root+'/'+encodeURIComponent(project):root;
  const roots=[base+'/favicon.ico',base+'/favicon.svg',base+'/favicon-32x32.png',
    base+'/apple-touch-icon.png'];
  if(project)roots.push(root+'/favicon.ico',root+'/favicon.svg');
  return roots;
}
function iconFallback(host){
  const chip=document.createElement('span');
  chip.className='site-icon-fallback'+(host==='chatgpt.com'||host.endsWith('.chatgpt.com')?' site-icon-chatgpt':'');
  chip.textContent=chip.classList.contains('site-icon-chatgpt')?'✳':
    (host.replace(/^www\./,'').charAt(0).toUpperCase()||'◆');
  let hash=0;for(const c of host)hash=(hash*31+c.charCodeAt(0))>>>0;
  chip.style.setProperty('--favicon-hue',String(hash%360));
  return chip;
}
function paintIcon(slot,source){
  const img=document.createElement('img');
  img.alt='';img.decoding='async';img.loading='eager';img.referrerPolicy='no-referrer';
  img.src=source;slot.replaceChildren(img);
}
function refreshHostIcons(key){
  document.querySelectorAll('.tab-symbol[data-site-key]').forEach(slot=>{
    if(slot.dataset.siteKey!==key)return;
    const id=Number(slot.dataset.tabId);
    const state=nativeTabIcons.get(id);
    const src=(state?.key===key&&state.src)||faviconCache.get(key)?.src;
    if(src)paintIcon(slot,src);
  });
}
function discoverSiteIcon(host,page){
  const key=siteIconKey(page);
  if(!key)return;
  const previous=faviconCache.get(key);
  if(previous?.src||previous?.loading||
      (previous?.failedAt&&Date.now()-previous.failedAt<30000))return;
  const state={src:null,loading:true};
  faviconCache.set(key,state);
  const candidates=iconCandidates(host,page);
  const tryIcon=index=>{
    if(faviconCache.get(key)!==state)return;
    if(index>=candidates.length){
      if(!window.__TAURI__||!page||state.discovered){
        state.loading=false;state.failedAt=Date.now();return;
      }
      state.discovered=true;
      void api.command('bookmark-site-icons',page).then(found=>{
        if(faviconCache.get(key)!==state)return;
        const extras=Array.isArray(found)?found.filter(url=>typeof url==='string'&&url.startsWith('https://')).slice(0,5):[];
        if(extras.length){candidates.push(...extras);tryIcon(index);}
        else{state.loading=false;state.failedAt=Date.now();}
      }).catch(()=>{state.loading=false;state.failedAt=Date.now();});
      return;
    }
    const probe=new Image();
    probe.decoding='async';probe.referrerPolicy='no-referrer';
    probe.onload=()=>{
      if(faviconCache.get(key)!==state)return;
      if(probe.naturalWidth===0||probe.naturalHeight===0){tryIcon(index+1);return;}
      state.src=candidates[index];state.loading=false;refreshHostIcons(key);
      rememberFavicon(key,candidates[index]);
    };
    probe.onerror=()=>tryIcon(index+1);
    probe.src=candidates[index];
  };
  tryIcon(0);
}
function renderSiteIcon(tab,slot){
  slot.replaceChildren();
  slot.dataset.tabId=String(tab.id);
  if(tab.secretTab){
    slot.textContent='◈';
    slot.classList.add('secret-tab-icon');
    slot.removeAttribute('data-site-key');
    return;
  }
  slot.classList.remove('secret-tab-icon','private-eye');
  slot.removeAttribute('data-site-key');
  if(tab.tor){
    // Tor uses one onion glyph for ALL states, including the empty tab.
    // Never render the Minternet logo or attempt a direct favicon lookup.
    slot.textContent='🧅';
    slot.setAttribute('aria-label','Tor tab');
    return;
  }
  slot.removeAttribute('aria-label');
  if(!tab.url||!/^https?:\/\//i.test(tab.url)){
    if(!tab.url||tab.url==='about:blank'){
      const image=document.createElement('img');
      image.className='minternet-new-tab-icon';
      image.src='./minternet-brand.png';
      image.alt='';image.decoding='async';slot.append(image);
    }else slot.append(iconFallback(''));
    return;
  }
  const key=siteIconKey(tab.url),host=new URL(tab.url).hostname.toLowerCase();
  const native=nativeTabIcons.get(tab.id);
  // Private pages never make a discovery request through ordinary chrome
  // or reuse shared favicon cache entries. Only local image bytes from
  // this exact private WebView are eligible.
  if(tab.private){
    if(native?.key===key&&/^data:image\/png;base64,/i.test(native.src))paintIcon(slot,native.src);
    else slot.append(iconFallback(host));
    return;
  }
  slot.dataset.siteKey=key;
  const cached=faviconCache.get(key);
  const image=(native?.key===key&&native.src)||cached?.src;
  if(image){
    paintIcon(slot,image);
    if(!tab.private&&!cached?.persisted&&!cached?.native&&cached?.src)
      rememberFavicon(key,cached.src);
  }else{
    slot.append(iconFallback(host));
    discoverSiteIcon(host,tab.url);
  }
}
// Split pane icons use the same native/cached favicon as regular tabs.
window.minternetRenderSplitIcon=renderSiteIcon;
// WebView2 supplies the actual favicon image bytes from its own browser cache.
// There is no guessing or cross-site probe required for an opened Windows tab.
if(window.__TAURI__?.event){
  // A site cannot silently cross the tab's Tor circuit/profile boundary.
  void window.__TAURI__.event.listen('minternet:tor-site-boundary',event=>{
    const {tabId,token,host}=event.payload||{};
    if(snapshot.activeId!==tabId||!snapshot.tabs.some(t=>t.id===tabId&&t.tor)||
       typeof token!=='string'||!/^[a-f0-9]{32}$/.test(token)||
       typeof host!=='string'||!host||host.length>253)return;
    pendingTorSite={tabId,token,host,until:performance.now()+59000};
    paintTorBoundary();
    toast('Tor isolated this site. Use the arrow beside Tor to open '+host+' in a fresh tab.');
    clearTimeout(torBoundaryTimeout);
    torBoundaryTimeout=setTimeout(()=>{pendingTorSite=null;paintTorBoundary();},59000);
  }).catch(()=>{});
  // Fixed browser-owned warning: never render text supplied by the page.
  void window.__TAURI__.event.listen('minternet:install-scam-warning',()=>{
    toast('Suspicious browser-install request blocked. Do not install from this page. Use Back or close the tab.');
  }).catch(()=>{});
  void window.__TAURI__.event.listen('minternet:native-favicon',event=>{
    const {tabId,page,image}=event.payload||{};
    if(!Number.isSafeInteger(tabId)||typeof page!=='string'||
        typeof image!=='string'||image.length>125000||
        !/^data:image\/png;base64,[a-z0-9+/=]+$/i.test(image))return;
    const tab=snapshot.tabs.find(t=>t.id===tabId);
    if(!tab||tab.secretTab||tab.tor||!/^https?:\/\//.test(tab.url))return;
    let source,actual;
    try{source=new URL(page);actual=new URL(tab.url);}catch{return;}
    if(source.origin!==actual.origin)return;
    const key=siteIconKey(page);
    if(!key||key!==siteIconKey(tab.url))return;
    nativeTabIcons.set(tabId,{key,src:image});
    if(tab.private){
      for(const slot of document.querySelectorAll('.tab-symbol[data-tab-id]')){
        if(slot.dataset.tabId===String(tabId)&&slot.classList.contains('tab-symbol'))renderSiteIcon(tab,slot);
      }
      return;
    }else{
      faviconCache.set(key,{src:image,loading:false,persisted:true,native:true});
      persistFavicon(key,image);
    }
    refreshHostIcons(key);
  }).catch(()=>{});
}
function buildTab(tab, active) {
  const root = document.createElement('div');
  root.className = 'tab' + (active ? ' selected' : '') +
    (tab.private ? ' private-tab' : '') + (tab.tor ? ' tor-tab' : '') + (tab.pinned ? ' pinned-tab' : '') +
    (tab.suspended ? ' unloaded-tab' : '') + (tab.secretTab?' secret-tab':'');
  root.setAttribute('role', 'tab');
  root.setAttribute('aria-selected', String(active));
  root.title = tabTooltip(tab);
  const choose = document.createElement('button');
  choose.className = 'tab-choose';
  choose.title = (tab.pinned ? 'Pinned · ' : '') + tabTooltip(tab);
  choose.addEventListener('click', event => {
    if(event.detail>1)return;
    void command('activate', tab.id);
  });
  choose.addEventListener('dblclick', event => {
    event.preventDefault();event.stopPropagation();
    void command('unload-tab', tab.id);
  });
  const symbol = document.createElement('span');
  symbol.className = 'tab-symbol';
  renderSiteIcon(tab,symbol);
  const text = document.createElement('span');
  text.className = 'tab-text';
  text.textContent = tab.secretTab
    ?(window.minternetSecretTabNames?.get(tab.id)||'Secret Tab')
    :(tab.title || 'New Tab');
  choose.append(symbol, text);
  if(tab.tor){
    // The single onion glyph in .tab-symbol already communicates Tor mode.
    choose.setAttribute('aria-label','Tor tab · '+tabTooltip(tab));
  }
  else if(tab.private){const eye=document.createElement('span');eye.className='tab-private-eye';eye.innerHTML=PRIVATE_EYE;choose.append(eye);}
  const close = document.createElement('button');
  close.className = 'tab-close';
  close.textContent = '×';
  close.title = 'Close tab';
  close.setAttribute('aria-label', 'Close ' +
    (tab.secretTab?(window.minternetSecretTabNames?.get(tab.id)||'Secret Tab'):(tab.title||'tab')));
  close.addEventListener('click', () => command('close', tab.id));
  if(tab.audioPlaying){
    const audio=document.createElement('button');
    audio.type='button';audio.className='tab-audio';
    audio.title=tab.audioMuted?'Unmute this tab':'Mute this tab';
    audio.setAttribute('aria-label',audio.title);
    audio.textContent=tab.audioMuted?'◌':'♪';
    audio.addEventListener('click',event=>{
      event.stopPropagation();
      void command('mute-tab',tab.id);
    });
    root.append(audio);
  }
  root.append(choose);
  if(!tab.pinned)root.append(close);
  return root;
}
window.minternetToast = toast;
window.minternetRenderTabs = () => {
  if(window.minternetGroups?.renderTabs)
    window.minternetGroups.renderTabs(snapshot,byId('tabs'),buildTab);
};
function render(data) {
  const previouslyKnown=new Set(snapshot.tabs.map(tab=>tab.id));
  const isNewTab=Boolean(render.hasSnapshot && data.activeId && !previouslyKnown.has(data.activeId) &&
    data.tabs.some(tab=>tab.id===data.activeId&&!tab.secretTab));
  render.hasSnapshot=true;
  if(focusTargetTabId!==null&&data.activeId!==focusTargetTabId){
    focusCancelled=true;
  }
  snapshot = data;
  window.minternetMarmaladeToolbar?.setTabs(data);
  const ids=new Set(data.tabs.map(t=>t.id));
  for(const id of nativeTabIcons.keys())if(!ids.has(id))nativeTabIcons.delete(id);
  const tabs = byId('tabs');
  const active = data.tabs.find(t => t.id === data.activeId);
  if(pendingNavigation){
    const sameTab=active && active.id===pendingNavigation.id;
    if(!sameTab || Date.now()-pendingNavigation.started>14000 ||
       (active.url!==pendingNavigation.priorUrl && active.url!=='about:blank')){
      pendingNavigation=null;
    }
  }
  const signature = data.tabs.map(t => [t.id,t.title,t.url,t.private,t.tor,t.pinned,t.suspended,t.loading,t.audioPlaying,t.audioMuted,t.secretTab,t.secretPending]).join(';');
  if (window.minternetGroups?.renderTabs) {
    window.minternetGroups.renderTabs(data,tabs,buildTab);
    render.lastSignature = null;
  } else if (signature !== render.lastSignature) {
    tabs.replaceChildren(...data.tabs.map(t => buildTab(t, t.id === data.activeId)));
    render.lastSignature = signature;
  } else {
    // Reuse tab DOM nodes during loading/title updates: avoids pointless reflows.
    for (let i = 0; i < data.tabs.length; i++) {
      const tab = data.tabs[i];
      const el = tabs.children[i];
      const activeTab = tab.id === data.activeId;
      el.className = 'tab' + (activeTab ? ' selected' : '') +
        (tab.private ? ' private-tab' : '')+(tab.tor ? ' tor-tab' : '')+(tab.pinned ? ' pinned-tab' : '')+(tab.suspended ? ' unloaded-tab' : '')+
        (tab.secretTab?' secret-tab':'');
      el.setAttribute('aria-selected', String(activeTab));
      el.title = tabTooltip(tab);
      const symbol=el.querySelector('.tab-symbol');
      renderSiteIcon(tab,symbol);
      el.querySelector('.tab-text').textContent = tab.title || 'New Tab';
    }
  }
  document.documentElement.classList.toggle('private-active',Boolean(active?.private));
  document.documentElement.classList.toggle('tor-active',Boolean(active?.tor));
  byId('tor').classList.toggle('tor-selected',Boolean(active?.tor));
  paintTorBoundary();
  byId('address').title=active?.tor?'Tor-routed tab; not equivalent to Tor Browser fingerprint protection':'';
  if(isNewTab){
    requestAnimationFrame(()=>{
      const address=byId('address');
      address?.focus();
      address?.select();
      focusNewTabAddress();
    });
  }
  // Hold remains available for Undo even with no back navigation.
  byId('back').disabled = false;
  byId('back').dataset.navigationAvailable=String(Boolean(active?.canBack));
  byId('forward').disabled = !active?.canForward;
  byId('reload').disabled = !active || active.secretTab || active.url === 'about:blank';
  paintReload(active);
  const isBlank = !active || (active.url === 'about:blank'&&!active.secretTab);
  byId('homeScreen').hidden = !isBlank;
  byId('address').setAttribute('aria-label', active?.url?.startsWith('http://') ? 'Insecure HTTP address' : 'Search or enter address');
  // Preserve a live draft through focus losses and old page-load notifications.
  // A new active tab or a committed navigation ends that draft explicitly.
  const addressField=byId('address');
  if(render.lastAddressTab!==data.activeId){
    render.lastAddressTab=data.activeId;
    addressField.dataset.minternetTyped='false';
  }
  if (!addressFocused && addressField.dataset.minternetTyped!=='true')
    addressField.value = pendingNavigation?.text ||
      (isBlank||active?.secretTab ? '' : active.url);
  byId('address').placeholder=active?.secretTab?'Secret Tab · URL Concealed':'Search privately or enter a secure address';
  if (lastUrl !== active?.url) {
    lastUrl = active?.url;
    document.title = active?.title ? active.title + ' — Minternet' : 'Minternet';
  }
}
api.onState(render);
api.onFocusAddress(() => byId('address').focus());
const bind = (id, name) => byId(id).addEventListener('click', () => {
  if(name==='reload'){
    reloadFeedbackTab=snapshot.activeId;
    reloadFeedbackUntil=performance.now()+900;
    paintReload(snapshot.tabs.find(t=>t.id===snapshot.activeId));
    clearTimeout(reloadFeedbackTimer);
    reloadFeedbackTimer=setTimeout(()=>paintReload(snapshot.tabs.find(t=>t.id===snapshot.activeId)),920);
  }
  void command(name);
});
for (const [id, name] of [
  ['newTab','new'],['newPrivate','new-private'],['dashboardButton','deselect'],
  ['reload','reload'],
  ['minimize','minimize'],['maximize','maximize'],['quit','quit']
]) bind(id,name);
// Tor button: left-click opens a Tor tab; right-click exposes privacy controls
// in a browser-owned menu near the pointer, never an OS context menu.
byId('torBoundaryAction')?.addEventListener('click',async event=>{
  if(!event.isTrusted)return;
  const pending=pendingTorSite;
  if(!pending||pending.until<=performance.now()||snapshot.activeId!==pending.tabId)return;
  pendingTorSite=null;paintTorBoundary();
  try{
    const result=await api.command('tor-open-blocked-site',{tabId:pending.tabId,token:pending.token});
    if(result?.message)toast(result.message);
  }catch{toast('Could not open the fresh Tor site. Retry the link.');}
});
const torButton=byId('tor');
const torMenu=document.createElement('div');
torMenu.className='tor-action-menu';
torMenu.setAttribute('role','menu');
torMenu.setAttribute('aria-label','Tor tab actions');
torMenu.hidden=true;
const torItems=[
  {name:'New Tor Tab',action:'tor'},
  {name:'Open Site in Fresh Tor Tab',action:'duplicate',requiresTor:true},
  {name:'New Identity · Close All Tor Tabs',action:'tor-new-identity'},
  {name:'Reconnect Tor',action:'tor-reconnect',requiresTor:true},
  {name:'Verify Tor Exit',action:'tor-check',requiresTor:true},
  {name:'Tor Connection Status',action:'tor-status'}
];
for(const item of torItems){
  const button=document.createElement('button');
  button.type='button';
  button.setAttribute('role','menuitem');
  button.textContent=item.name;
  button.dataset.action=item.action;
  button.addEventListener('click',async()=>{
    const active=snapshot.tabs.find(t=>t.id===snapshot.activeId);
    torMenu.hidden=true;torButton.setAttribute('aria-expanded','false');
    if(item.requiresTor && !active?.tor)return toast('Select a Tor tab first.');
    torButton.disabled=true;
    try{
      // All selected-tab operations carry the exact identity to native code.
      const result=await command(item.action,item.requiresTor?active.id:undefined);
      if(item.action==='tor-status' && result && !result.message){
        const status=result.connectionState==='connecting'?'Connecting to Tor…':result.bootstrapped?'Tor client ready for traffic':'Tor client not ready';
        const listener=Number(result.activeTabs||0)>0?' · SOCKS listener active':' · No active SOCKS listener';
        toast(status+' · '+Number(result.bootstrapProgressPercent||0)+'% bootstrap'+listener+(result.bootstrapBlockage?' · '+result.bootstrapBlockage:'')+' · Not equivalent to Tor Browser');
      }
      if(result?.tor&&result.tabId===snapshot.activeId&&['tor','tor-new-identity','duplicate'].includes(item.action))focusNewTabAddress();
    }finally{torButton.disabled=false;}
  });
  torMenu.append(button);
}
document.body.append(torMenu);
torButton.setAttribute('aria-haspopup','menu');
torButton.setAttribute('aria-expanded','false');
const hideTorMenu=()=>{torMenu.hidden=true;torButton.setAttribute('aria-expanded','false');};
torButton.addEventListener('contextmenu',event=>{
  event.preventDefault();event.stopPropagation();
  const active=snapshot.tabs.find(t=>t.id===snapshot.activeId);
  for(const item of torItems){
    torMenu.querySelector('[data-action="'+item.action+'"]').disabled=Boolean(item.requiresTor&&!active?.tor);
  }
  torMenu.hidden=false;torButton.setAttribute('aria-expanded','true');
  const x=Math.min(Math.max(4,event.clientX),Math.max(4,innerWidth-247));
  const y=Math.min(Math.max(4,event.clientY),Math.max(4,innerHeight-134));
  torMenu.style.left=x+'px';torMenu.style.top=y+'px';
  torMenu.querySelector('button:not(:disabled)')?.focus();
});
document.addEventListener('pointerdown',event=>{
  if(!torMenu.hidden&&!torMenu.contains(event.target)&&event.target!==torButton)hideTorMenu();
},true);
document.addEventListener('keydown',event=>{
  if(event.key==='Escape'&&!torMenu.hidden){event.preventDefault();hideTorMenu();torButton.focus();}
});
byId('tor').addEventListener('click',async()=>{
  const button=byId('tor');
  if(button.disabled)return;
  button.disabled=true;
  button.classList.add('tor-connecting');
  button.setAttribute('aria-busy','true');
  const title=button.title;
  button.title='Connecting to Tor… No direct connection will be used.';
  toast('Connecting to Tor…');
  try{const result=await command('tor');if(result?.tor&&result.tabId===snapshot.activeId)focusNewTabAddress();}
  finally{button.title=title;button.disabled=false;button.classList.remove('tor-connecting');button.removeAttribute('aria-busy');}
});
byId('addressForm').addEventListener('submit', event => {
  event.preventDefault();
  const field=byId('address');
  const typed=field.value.trim();
  if(!typed)return;
  const active=snapshot.tabs.find(t=>t.id===snapshot.activeId);
  pendingNavigation={text:typed,id:active?.id??null,
    priorUrl:active?.url||'about:blank',started:Date.now()};
  // This is an optimistic address commit, not a website navigation. Native
  // decides the actual address. Never revert to the new tab's old homepage.
  field.value=typed;
  field.dataset.minternetTyped='false';
  void command('navigate',typed);
  field.blur();
});
byId('homeSearchForm')?.addEventListener('submit', event => {
  event.preventDefault();
  const q = byId('homeSearch')?.value||'';
  if (q.trim()) void command('navigate', q);
});
// Warm the native renderer while the user begins typing. Nothing is fetched
// until Enter; no speculative website requests, DNS prefetch, or privacy leak.
let warmTimer;
function prepareBlankTab() {
  if (!window.__TAURI__) return;
  // A focused but empty Dashboard must remain truly zero-renderer.
  // Prewarm only when the user has actually begun entering an address.
  if(!byId('address')?.value?.trim())return;
  clearTimeout(warmTimer);
  warmTimer = setTimeout(() => {
    const active = snapshot.tabs.find(t => t.id === snapshot.activeId);
    if (active?.url === 'about:blank') void api.command('prepare-tab').catch(() => {});
  }, 75);
}
byId('address').addEventListener('input',event=>{
  addressEditedSinceNew=true;
  event.currentTarget.dataset.minternetTyped='true';
  // Do not instantiate a background WebView2 controller while the user is
  // typing: controller creation can transfer OS keyboard focus mid-keystroke.
});
// A normal mouse click places the caret *after* the focus handler runs.
// Select a committed address on its first simple click instead of on focus
// alone; keep drafts, double-clicks and deliberate drag-selection editable.
let addressPress=null;
byId('address').addEventListener('pointerdown',event=>{
  if(event.button!==0||event.detail>1){addressPress=null;return;}
  const field=event.currentTarget;
  addressPress={x:event.clientX,y:event.clientY,select:field.dataset.minternetTyped!=='true'};
});
byId('address').addEventListener('pointercancel',()=>{addressPress=null;});
byId('address').addEventListener('click',event=>{
  const press=addressPress;addressPress=null;
  if(!press?.select||event.detail>1||Math.hypot(event.clientX-press.x,event.clientY-press.y)>4)return;
  if(event.currentTarget.dataset.minternetTyped!=='true')event.currentTarget.select();
});
byId('address').addEventListener('focus', event => {
  addressFocused = true;
  if(event.target.dataset.minternetTyped!=='true')event.target.select();
});
// Dashboard search must not steal native focus by prewarming a site controller.
byId('address').addEventListener('blur', () => {
  addressFocused = false;
  // A WebView2 focus handoff is not a navigation. Never discard the
  // unfinished address just because the page took keyboard focus.
  // render() will restore a URL when the user changes tabs or navigates.
  if (byId('address').dataset.minternetTyped === 'true') return;
  const active = snapshot.tabs.find(t => t.id === snapshot.activeId);
  byId('address').value = pendingNavigation?.text ||
    (active && active.url !== 'about:blank' ? active.url : '');
});
window.addEventListener('keydown', event => {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'l') {
    event.preventDefault(); byId('address').focus(); byId('address').select();
  }
});

/* Frameless chrome: normal drag starts only AFTER movement. Starting native
   dragging on pointerdown swallows Windows double-click events. */
if(window.__TAURI__){
  const topRow=document.querySelector('.tab-row');
  window.addEventListener('keydown',event=>{
    if((event.ctrlKey||event.metaKey)&&!event.shiftKey&&!event.altKey&&event.key.toLowerCase()==='n'){event.preventDefault();void command('new-browser-window');}
  });
  // Blank space inside .tabs counts as title-bar space; actual tabs/buttons do not.
  const interactive='button,.window-actions,.ungroup-drop-target,input,a,[role="tab"]';
  let pendingDrag=null;
  topRow?.addEventListener('pointerdown',event=>{
    if(event.button!==0 || event.detail>1 || event.target.closest(interactive))return;
    pendingDrag={id:event.pointerId,x:event.clientX,y:event.clientY};
    try{topRow.setPointerCapture(event.pointerId);}catch{}
  });
  document.addEventListener('pointermove',event=>{
    if(!pendingDrag||event.pointerId!==pendingDrag.id)return;
    if(Math.hypot(event.clientX-pendingDrag.x,event.clientY-pendingDrag.y)<4)return;
    pendingDrag=null;
    try{if(topRow.hasPointerCapture(event.pointerId))topRow.releasePointerCapture(event.pointerId);}catch{}
    event.preventDefault();
    void api.command('window-drag').catch(()=>{});
  },{capture:true,passive:false});
  for(const type of ['pointerup','pointercancel','lostpointercapture'])
    document.addEventListener(type,()=>{pendingDrag=null;},true);
  window.addEventListener('blur',()=>{pendingDrag=null;});
  topRow?.addEventListener('dblclick',event=>{
    if(event.button!==0||event.target.closest(interactive))return;
    event.preventDefault();
    pendingDrag=null;
    const strip=byId('tabs');
    const newTab=byId('newTab');
    const action=strip&&newTab&&window.MinternetTabBlankZones
      ?window.MinternetTabBlankZones.actionFromRects(
        event.clientX,
        strip.getBoundingClientRect(),
        newTab.getBoundingClientRect(),
        Array.from(strip.children,child=>child.getBoundingClientRect()))
      :null;
    // Split only the genuine blank gap before +: left creates a tab,
    // right maximizes/restores. All other empty title-bar space still
    // maximizes/restores; tab/group drag and buttons are unaffected.
    void api.command(action||'maximize').catch(()=>{});
  });
}

// Read live native WebView URLs so client-side SPA navigation is restored
// on the next launch, including /c/<chat-id> style conversation routes.
// Private and secret tabs are excluded by the native command.
if(window.__TAURI__){
  let sessionRefreshPending=false;
  setInterval(()=>{
    if(sessionRefreshPending || document.visibilityState==='hidden')return;
    sessionRefreshPending=true;
    void api.command('session-refresh-urls')
      .catch(()=>{}).finally(()=>{sessionRefreshPending=false;});
  },6000);
}

// Auto-unload requests run in native code, which independently verifies each
// page is safe to discard before freeing its webview memory.
const AUTO_UNLOAD_KEY='minternet.autoUnloadMinutes.v1';
function autoUnloadMinutes(){
  const raw=localStorage.getItem(AUTO_UNLOAD_KEY);
  // One-minute default caused frequent WebView2 controller destruction
  // and recreation as users switched between tabs. Choose a calmer default;
  // existing explicitly stored user settings are unchanged.
  const n=raw===null?10:Number(raw);
  return Number.isInteger(n)&&n>=0&&n<=120?n:10;
}
if(window.__TAURI__){
  let unloadPending=false;
  setInterval(()=>{
    const minutes=autoUnloadMinutes();
    if(minutes===0||unloadPending||document.visibilityState==='hidden')return;
    unloadPending=true;
    void api.command('auto-unload-check',minutes)
      .catch(()=>{}).finally(()=>{unloadPending=false;});
  },30000);
}

