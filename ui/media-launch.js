'use strict';
(()=> {
  const $=id=>document.getElementById(id);
  const button=$('mediaPlayerButton'),panel=$('mediaLaunchPanel');
  const local=$('mediaLaunchLocal'),stream=$('mediaLaunchStream');
  const streamChoices=$('mediaStreamChoices'),hint=$('mediaStreamHint'),tabs=$('mediaStreamTabs');
  if(!button||!panel)return;
  let busy=false,epoch=0;
  async function command(name,value=null){
    const invoke=window.__TAURI__?.core?.invoke;
    if(!invoke)throw Error('Native media player unavailable in this preview');
    return invoke('browser_action',{name,value});
  }
  function report(message){
    if(typeof window.minternetToast==='function')window.minternetToast(message);
    let alert=$('minternetMediaStatus');
    if(!alert){
      alert=document.createElement('div');alert.id='minternetMediaStatus';
      alert.setAttribute('role','alert');document.body.appendChild(alert);
    }
    alert.textContent=message;alert.hidden=false;
    setTimeout(()=>{alert.hidden=true;},8500);
  }
  function position(){
    if(panel.hidden)return;
    const r=button.getBoundingClientRect();
    panel.style.left=Math.max(4,Math.min(window.innerWidth-panel.offsetWidth-4,r.right-panel.offsetWidth))+'px';
    panel.style.top=r.bottom+4+'px';
  }
  async function overlay(open){
    if(window.minternet?.command)return window.minternet.command('media-launch-overlay',open);
    if(window.__TAURI__)return command('media-launch-overlay',open);
  }
  function close(){
    if(panel.hidden)return;
    epoch++;panel.hidden=true;button.setAttribute('aria-expanded','false');
    void overlay(false).catch(()=>{});
  }
  async function open(){
    const generation=++epoch;
    panel.hidden=false;streamChoices.hidden=true;
    button.setAttribute('aria-expanded','true');position();
    try{await overlay(true);}catch{}
    if(generation===epoch)position();
  }
  button.addEventListener('click',()=>{if(busy)return;if(panel.hidden)void open();else close();});
  local.addEventListener('click',async()=>{
    if(busy)return;
    close();busy=true;button.disabled=true;button.setAttribute('aria-busy','true');
    try{
      const result=await command('media-player-pick');
      if(!result?.ok&&!result?.cancelled)throw Error(result?.message||'Media selection could not start');
    }catch(error){report('Media player: '+String(error?.message||error));}
    finally{busy=false;button.disabled=false;button.removeAttribute('aria-busy');}
  });
  stream.addEventListener('click',async()=>{
    if(busy)return;
    const generation=++epoch;
    streamChoices.hidden=false;tabs.replaceChildren();hint.textContent='Finding playing videos…';
    stream.disabled=true;
    try{
      const result=await command('stream-media-list');
      if(generation!==epoch||panel.hidden)return;
      const candidates=Array.isArray(result?.tabs)?result.tabs:[];
      if(!candidates.length){
        const checks=result?.diagnostics||{};
        if(checks.waiting)hint.textContent='A visible video is buffering. Try Stream again after playback resumes.';
        else if(checks.restricted)hint.textContent='A playing video is restricted by its player or protection policy. Stream respects that restriction.';
        else if(checks.unavailable)hint.textContent='A playing video does not expose compatible live capture. If its own player offers Picture in Picture, use that option.';
        else if(checks.slow)hint.textContent='Some tabs did not respond in time. Keep the desired video playing and choose Stream again.';
        else if(checks.changed)hint.textContent='A video tab changed while being checked. Keep the video playing and choose Stream again.';
        else hint.textContent='No eligible playing video found in loaded ordinary tabs. Play a video and try again. Private, protected and unsupported players are excluded.';
        return;
      }
      hint.textContent='Choose a playing video. Audio remains on the source tab.';
      for(const tab of candidates){
        if(!Number.isSafeInteger(tab.id))continue;
        const row=document.createElement('button');row.type='button';row.textContent=(tab.title||'Playing video')+(tab.embedded?' (embedded video)':'');
        row.dataset.tabId=String(tab.id);
        row.addEventListener('click',async()=>{
          if(busy||panel.hidden)return;
          close();busy=true;button.disabled=true;
          try{const result=await command('stream-media-start',{id:tab.id});if(!result?.ok)throw Error(result?.message||'Stream could not start');}
          catch(error){report('Stream: '+String(error?.message||error));}
          finally{busy=false;button.disabled=false;}
        });
        tabs.appendChild(row);
      }
      position();
    }catch(error){if(generation===epoch)hint.textContent=String(error?.message||error);}
    finally{stream.disabled=false;}
  });
  document.addEventListener('pointerdown',e=>{
    if(!panel.hidden&&!panel.contains(e.target)&&!button.contains(e.target))close();
  },true);
  document.addEventListener('keydown',e=>{if(e.key==='Escape'&&!panel.hidden){close();button.focus();}});
  window.addEventListener('resize',position);
  window.addEventListener('blur',close);
})();
