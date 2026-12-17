'use strict';
// Only trusted chrome receives the installed-extension list and tab state.
// No arbitrary extension JS or URL is evaluated by this toolbar.
function mountMarmaladeToolbar(){const api=window.minternet,slot=document.getElementById('marmaladeExtensionButtons');if(!api||!slot||window.minternetMarmaladeToolbar)return;
const home='https://marmaladeum.com/',button=document.createElement('button');button.type='button';button.className='icon-btn marmalade-extension-button';button.title='Marmaladeum';button.setAttribute('aria-label','Marmaladeum');button.setAttribute('aria-haspopup','dialog');button.setAttribute('aria-expanded','false');const icon=document.createElement('img');icon.src='./marmalade-toolbar.svg';icon.alt='';button.append(icon);slot.append(button);
const panel=document.createElement('section');panel.className='marmalade-extension-popup';panel.hidden=true;panel.setAttribute('role','dialog');panel.setAttribute('aria-label','Marmaladeum');document.body.append(panel);
let state={tabs:[]},enabled=false;
const item=(title,fn)=>{const b=document.createElement('button');b.type='button';b.textContent=title;b.addEventListener('click',e=>{if(e.isTrusted&&enabled)void fn();});panel.append(b);return b;};
function close(){if(panel.hidden)return;panel.hidden=true;button.setAttribute('aria-expanded','false');if(window.__TAURI__)void api.command('chrome-overlay',false).catch(()=>{});}
function position(){if(panel.hidden)return;const r=button.getBoundingClientRect();panel.style.left=Math.max(4,Math.min(innerWidth-panel.offsetWidth-4,r.right-panel.offsetWidth))+'px';panel.style.top=r.bottom+4+'px';}
async function navigate(url){close();try{const r=await api.command('new-url',url);if(r?.message)throw Error(r.message);}catch(e){window.minternetToast?.(String(e?.message||e));}}
function regular(t){return t&&!t.private&&!t.tor&&!t.secretTab&&!t.secretPending;}
function publicSource(t){if(!regular(t))return '';try{const u=new URL(t.url);if(u.protocol!=='https:'||u.username||u.password||u.href.length>4096||['marmaladeum.com','www.marmaladeum.com'].includes(u.hostname)||[...u.searchParams.keys()].some(k=>/token|signature|credential|password|auth|key/i.test(k)))return '';return u.href;}catch{return '';}}
item('Open Marmaladeum',()=>navigate(home));item('Media Library',()=>navigate(home+'#marmalade-library'));
const watch=item('Watch Together',async()=>{if(!publicSource(state.tabs.find(t=>t.id===state.activeId)))return;close();try{const r=await api.command('marmalade-watch');if(r?.message)throw Error(r.message);}catch(e){window.minternetToast?.(String(e?.message||e));}});
function paint(){watch.disabled=!publicSource(state.tabs.find(t=>t.id===state.activeId));}
button.addEventListener('click',e=>{if(!e.isTrusted||!enabled)return;if(!panel.hidden){close();return;}panel.hidden=false;button.setAttribute('aria-expanded','true');paint();if(window.__TAURI__)void api.command('chrome-overlay',true).catch(()=>{});position();});
function sync(entries){enabled=entries.some(e=>e?.enabled&&e.marmaladeToolbar===true);slot.hidden=!enabled;if(!enabled)close();}
function setTabs(data){state=data||{tabs:[]};paint();}
window.minternetMarmaladeToolbar={sync,setTabs};
document.addEventListener('pointerdown',e=>{if(!panel.hidden&&!panel.contains(e.target)&&!button.contains(e.target))close();},true);document.addEventListener('keydown',e=>{if(e.key==='Escape'&&!panel.hidden){close();button.focus();}},true);window.addEventListener('resize',position);window.addEventListener('blur',close);
api.command('extensions-list').then(r=>sync(Array.isArray(r?.extensions)?r.extensions:[])).catch(()=>{});
}
// Also tolerate non-deferred loading, including old cached shell HTML.
if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',mountMarmaladeToolbar,{once:true});else mountMarmaladeToolbar();
