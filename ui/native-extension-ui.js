'use strict';
// Generic chrome for explicitly installed native extension companions.
// Names, scope, actions and state come from the installed package and broker.
(()=>{
 const api=window.minternet,toolbar=document.getElementById('nativeExtensionButtons');
 if(!api||!toolbar)return;
 const icons={
  host:'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="4" width="19" height="13" rx="2.5"/><path d="M8 21h8m-4-4v4M8 10l3-3m-3 3 3 3m5-3-3-3m3 3-3 3"/></svg>',
  connect:'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M12 3v9M7 5.5a8 8 0 1 0 10 0"/></svg>',
  pause:'<svg viewBox="0 0 24 24" fill="currentColor"><rect x="7" y="5" width="3.5" height="14" rx="1.2"/><rect x="13.5" y="5" width="3.5" height="14" rx="1.2"/></svg>',
  disconnect:'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M10 7V4H5v16h5v-3M9 12h12m-4-4 4 4-4 4"/></svg>',
  open:'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M13 5h6v6M19 5l-9 9M19 13v6H5V5h6"/></svg>'
 };
 const hosts=new Map();let current=null;
 const key=e=>e.source+':'+e.id;
 const kind=s=>s.hosting?'sharing':s.linkPending||s.enabled&&!s.ready?'waiting':s.ready?'ready':s.signedIn?'paused':'offline';
 const label=s=>({sharing:'Sharing',waiting:'Connecting',ready:'Online',paused:'Paused',offline:'Not connected'})[kind(s)];
 function button(op,text,svg){const b=document.createElement('button');b.type='button';b.dataset.op=op;b.title=text;b.setAttribute('aria-label',text);b.innerHTML=svg;return b;}
 function close(){
  if(!current)return;current.popup.hidden=true;current.icon.setAttribute('aria-expanded','false');current=null;
  if(window.__TAURI__)void api.command('chrome-overlay',false).catch(()=>{});
 }
 function position(){
  if(!current)return;const r=current.icon.getBoundingClientRect();const p=current.popup;
  p.style.left=Math.max(4,Math.min(innerWidth-p.offsetWidth-4,r.right-p.offsetWidth))+'px';p.style.top=(r.bottom+3)+'px';
 }
 function paint(h){
  const s=h.state||{};
  h.icon.dataset.state=kind(s);h.icon.title=h.entry.name+' · '+(h.entry.nativeWorkspace?(s.enabled?'Workspace open':'Workspace closed'):label(s));h.icon.setAttribute('aria-label',h.icon.title);
  for(const view of h.views){
   if(!view.root.isConnected){h.views.delete(view);continue;}
   const connect=view.root.querySelector('[data-op="connect"]'),needsConsent=s.approved!==true;
   connect.disabled=h.busy||!h.entry.enabled||!h.packageSha||s.enabled===true||s.linkPending===true;
   connect.title=h.entry.nativeWorkspace?(needsConsent?'Allow and open separate Chromium workspace':'Open separate workspace'):(needsConsent?'Connect and allow native access':'Connect');
   connect.setAttribute('aria-label',connect.title);
   view.root.querySelector('[data-op="pause"]').disabled=h.busy||!s.enabled;
   view.root.querySelector('[data-op="disconnect"]').disabled=h.busy||(h.entry.nativeWorkspace?!s.enabled:!s.signedIn&&!s.linkPending);
   view.root.querySelector('[data-op="open"]').disabled=!h.scope||h.entry.nativeWorkspace===true;
   view.info.textContent=h.error||(needsConsent&&h.packageSha?'Connect allows this installed extension to run desktop code with your Windows account permissions. Disable or remove it to stop native access.':label(s)+(s.email?' · '+s.email:''));
   if(h.entry.nativeWorkspace&&!h.error){view.info.textContent=needsConsent?'Allow this installed launcher to run desktop code with your Windows account permissions in a separate Chromium workspace. It does not access your existing Minternet tabs or logins. Install the matching verified component separately.':(s.enabled?'Separate Chromium workspace is open. Vendor sign-in is managed in that window.':'Open the separate Chromium workspace. Your existing tabs and logins remain separate.');}
   view.info.hidden=view.compact&&!h.error&&!(needsConsent&&h.packageSha)&&!h.entry.nativeWorkspace;
  }
  position();
 }
 async function action(h,op){
  if(h.busy||!h.entry.enabled)return;
  h.busy=true;if(op!=='status')h.error='';paint(h);
  try{
   const r=await api.command('extension-companion-action',{source:h.entry.source,id:h.entry.id,op,...(op==='connect'?{confirmedSha:h.packageSha}:{})});
   if(r?.message)throw Error(r.message);
   h.state=r?.state||{};h.scope=r?.scope||'';h.packageSha=/^[a-f0-9]{64}$/.test(r?.packageSha||'')?r.packageSha:null;h.error='';
  }catch(e){h.error=String(e?.message||e);if(op!=='status')window.minternetToast?.(h.error);}
  finally{h.busy=false;paint(h);}
 }
 function controls(h,parent,compact){
  const root=document.createElement('div'),row=document.createElement('div'),info=document.createElement('div');
  row.className='native-extension-actions';info.className='native-extension-info';info.setAttribute('role','status');
  for(const op of ['connect','pause','disconnect','open']){
   const b=button(op,op[0].toUpperCase()+op.slice(1),icons[op]);
   b.addEventListener('click',e=>{if(!e.isTrusted)return;if(op==='open'){if(h.scope){close();void api.command('new-url',h.scope).catch(e=>window.minternetToast?.(String(e?.message||e)));}}else void action(h,op);});
   if(op==='open'&&h.entry.nativeWorkspace)b.hidden=true;
   row.append(b);
  }
  root.append(row,info);parent.append(root);h.views.add({root,info,compact});paint(h);
 }
 function add(entry){
  const id=key(entry);let h=hosts.get(id);
  if(h){h.entry=entry;paint(h);return h;}
  const icon=button('host',entry.name,icons.host);icon.className='icon-btn native-extension-button';icon.setAttribute('aria-haspopup','dialog');icon.setAttribute('aria-expanded','false');
  const popup=document.createElement('section');popup.className='native-extension-popup';popup.hidden=true;popup.setAttribute('role','dialog');popup.setAttribute('aria-label',entry.name);
  toolbar.append(icon);document.body.append(popup);
  h={entry,icon,popup,views:new Set(),state:{},scope:'',packageSha:null,busy:false,error:''};hosts.set(id,h);
  controls(h,popup,true);
  icon.addEventListener('click',()=>{if(current===h){close();return;}close();current=h;popup.hidden=false;icon.setAttribute('aria-expanded','true');if(window.__TAURI__)void api.command('chrome-overlay',true).catch(()=>{});position();void action(h,'status');});
  void action(h,'status');return h;
 }
 function sync(entries){
  const list=entries.filter(e=>e?.nativeCompanion&&e.enabled);
  const ids=new Set(list.map(key));
  for(const [id,h] of hosts){if(!ids.has(id)){if(current===h)close();h.icon.remove();h.popup.remove();for(const view of h.views)view.root.remove();hosts.delete(id);}}
  for(const e of list)add(e);
 }
 function mount(parent,entry){
  if(!entry.enabled){const p=document.createElement('small');p.textContent='Enable the extension to use its native companion.';parent.append(p);return;}
  controls(add(entry),parent,false);
 }
 window.minternetNativeExtensions={sync,mount};
 document.addEventListener('pointerdown',e=>{if(current&&!current.popup.contains(e.target)&&!current.icon.contains(e.target))close();},true);
 document.addEventListener('keydown',e=>{if(e.key==='Escape'&&current){const icon=current.icon;close();icon.focus();}},true);
 window.addEventListener('resize',position);window.addEventListener('blur',close);
 api.command('extensions-list').then(r=>sync(Array.isArray(r?.extensions)?r.extensions:[])).catch(()=>{});
 setInterval(()=>{for(const h of hosts.values())void action(h,'status');},3000);
})();
