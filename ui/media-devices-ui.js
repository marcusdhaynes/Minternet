'use strict';
// Trusted chrome media flyout. Page scripts cannot invoke browser_action.
// Device names are obtained from the active site's enumerateDevices(), not
// from guessing Windows registry hardware IDs.
(()=>{
  const api=window.minternet;
  const trigger=document.getElementById('mediaDevicesButton');
  if(!api||!trigger)return;
  let panel=null,activeId=null,lastState=null,refreshing=false,activeStatus=false;
  const requests=[];let prompt=null,promptId=null,promptBusy=false;
  const command=(name,value)=>api.command(name,value);
  function indicator(data){
    const live=Boolean(data?.status?.microphone||data?.status?.camera);
    const rules=data?.settings||{};
    const remembered=[rules.microphone,rules.camera].some(v=>v==='allow'||v==='block'||v==='session'||v==='once');
    activeStatus=live||remembered;
    trigger.dataset.capture=live?'live':remembered?'saved':'idle';
    trigger.title=live?'Microphone / Webcam in use — manage access':remembered?'Saved site media permissions — manage access':'Media Devices and Site Permissions';
    trigger.setAttribute('aria-label',trigger.title);
    trigger.hidden=!activeStatus&&!panel;
  }
  const fieldIds=['speakerDevice','microphoneDevice','cameraDevice'];
  const deviceKinds={speakerDevice:'audiooutput',microphoneDevice:'audioinput',cameraDevice:'videoinput'};
  const labels={speakerDevice:'Speaker',microphoneDevice:'Microphone',cameraDevice:'Webcam'};
  const $=id=>panel?.querySelector('#'+id);
  function close(){
    if(!panel)return;
    panel.remove();panel=null;
    trigger.setAttribute('aria-expanded','false');
    document.removeEventListener('pointerdown',outside,true);
    document.removeEventListener('keydown',keyboard,true);
    if(window.__TAURI__)void command('chrome-overlay',false);
    trigger.hidden=!activeStatus;
  }
  function outside(event){
    if(panel&&!panel.contains(event.target)&&!trigger.contains(event.target))close();
  }
  function keyboard(event){
    if(event.key==='Escape'){event.preventDefault();close();trigger.focus();}
  }
  function position(){
    if(!panel)return;
    const rect=trigger.getBoundingClientRect();
    const width=panel.offsetWidth||298;
    panel.style.left=Math.max(4,Math.min(innerWidth-width-4,rect.left))+'px';
    panel.style.top=Math.min(innerHeight-(panel.offsetHeight||310)-4,rect.bottom+5)+'px';
  }
  const make=(tag,className,text)=>{
    const el=document.createElement(tag);
    if(className)el.className=className;
    if(text!==undefined)el.textContent=text;
    return el;
  };
  function savedAccess(data){
    const box=$('mediaSavedSites');if(!box)return;
    box.replaceChildren();
    const sites=data?.sites||[];
    if(!sites.length){box.append(make('small','media-devices-privacy','No saved site permissions'));return;}
    for(const site of sites){
      const row=make('div','media-saved-row');
      const details=make('div','');
      details.append(make('strong','',site.origin),make('small','', 'Mic: '+site.microphone+' · Camera: '+site.camera));
      const revoke=make('button','media-devices-revoke','Revoke');revoke.type='button';
      revoke.addEventListener('click',async()=>{
        try{const result=await command('site-media-revoke-saved',{origin:site.origin});if(result?.message)throw Error(result.message);savedAccess(result);void refresh();}catch(e){setMessage(String(e.message||e));}
      });
      row.append(details,revoke);box.append(row);
    }
  }
  async function showPrompt(){
    if(prompt||promptBusy||!requests.length)return;
    promptBusy=true;
    const request=requests[0];promptId=request.id;
    if(panel)close();
    try{
      await command('chrome-overlay',true);
      if(!requests.some(r=>r.id===request.id)){await command('chrome-overlay',false);promptId=null;return;}
      const host=make('section','system-popup-root minternet-context-menu media-devices-popup media-permission-prompt');
      host.setAttribute('role','dialog');host.setAttribute('aria-label','Site media permission');
      const head=make('div','media-devices-head');
      const title=make('strong','','Site Permission');
      const x=make('button','media-devices-close','×');x.type='button';x.setAttribute('aria-label','Dismiss');head.append(title,x);
      const origin=make('div','media-devices-origin',request.origin);
      const detail=make('div','media-permission-detail',request.kind==='microphone'?'Use your microphone':'Use your webcam');
      const info=make('small','media-devices-privacy',request.private?'Remembered for this private tab only.':'Your choice is remembered for this site.');
      const actions=make('div','media-permission-actions');
      const block=make('button','media-permission-block','Block'),allow=make('button','media-permission-allow','Allow');
      block.type=allow.type='button';
      const answer=async choice=>{
        block.disabled=allow.disabled=x.disabled=true;
        try{const r=await command('site-media-prompt-answer',{id:request.id,choice});if(r?.message)throw Error(r.message);}
        catch(e){block.disabled=allow.disabled=x.disabled=false;window.minternetToast?.(String(e.message||e));}
      };
      x.addEventListener('click',()=>void answer('dismiss'));
      block.addEventListener('click',()=>void answer('block'));
      allow.addEventListener('click',()=>void answer('allow'));
      host.addEventListener('keydown',e=>{if(e.key==='Escape'){e.stopPropagation();e.preventDefault();void answer('dismiss');}});
      actions.append(block,allow);host.append(head,origin,detail,info,actions);
      prompt=host;document.body.append(host);
      const r=trigger.getBoundingClientRect();host.style.left=Math.max(4,Math.min(innerWidth-host.offsetWidth-4,r.right-host.offsetWidth))+'px';host.style.top=(r.bottom+5)+'px';
      block.focus();
    }catch(e){void command('site-media-prompt-answer',{id:request.id,choice:'dismiss'}).catch(()=>{});}
    finally{promptBusy=false;if(!prompt&&requests.length)void showPrompt();}
  }
  function closePrompt(id){
    const i=requests.findIndex(r=>r.id===id);if(i>=0)requests.splice(i,1);
    if(promptId!==id)return;
    prompt?.remove();prompt=null;promptId=null;
    if(requests.length)void showPrompt();else void command('chrome-overlay',false).catch(()=>{});
  }
  function ruleOptions(select){
    for(const [value,label] of [
      ['ask','Ask Every Time'],['once','Allow Once'],
      ['session','Allow for This Session'],['allow','Always Allow'],
      ['block','Block']
    ]){
      const o=make('option','',label);o.value=value;select.append(o);
    }
  }
  function deviceOptions(select,field,settings,devices){
    select.replaceChildren();
    // Disabled MUST always be first, even if the selected device is default.
    for(const [value,label] of [['disabled','Disabled'],['default','System Default']]){
      const opt=make('option','',label);opt.value=value;select.append(opt);
    }
    const names=new Set(['default','disabled']);
    for(const device of devices||[]){
      if(device.kind!==deviceKinds[field]||!device.id||names.has(device.id))continue;
      names.add(device.id);
      const o=make('option','',device.label||labels[field]+' '+names.size);
      o.value=device.id;select.append(o);
    }
    const selected=settings[field]||'default';
    if(!names.has(selected)){
      const unavailable=make('option','','Previous device (not connected)');
      unavailable.value=selected;select.append(unavailable);
    }
    select.value=selected;
  }
  function activeLine(status){
    const active=[];
    if(status?.microphone)active.push('Microphone');
    if(status?.camera)active.push('Webcam');
    if(status?.speaker)active.push('Speaker');
    return active.length?'In Use: '+active.join(' · '):
      status?.requested?'Media Permission Requested':'No Active Capture';
  }
  function setMessage(message){
    const el=$('mediaDeviceMessage');
    if(el)el.textContent=String(message||'');
  }
  function render(data){
    lastState=data||lastState;
    indicator(lastState);
    if(!panel||!lastState)return;
    const {origin='',settings={},status={},private:incognito=false}=lastState;
    $('mediaDeviceOrigin').textContent=origin||'No Secure Site Selected';
    $('mediaDeviceUsage').textContent=activeLine(status);
    $('mediaDevicePrivacy').textContent=incognito?
      'Private Tab · Permissions Are Temporary':
      'Permissions Are Saved Per Website';
    for(const field of fieldIds){
      const select=$(field);
      if(select)deviceOptions(select,field,settings,status.devices||[]);
    }
    for(const field of ['microphone','camera']){
      const select=$(field+'Permission');
      if(select)select.value=settings[field]||'ask';
    }
    position();
  }
  async function refresh(){
    if(refreshing)return;
    refreshing=true;
    try{
      const data=await command('site-media-get');
      if(data?.message)setMessage(data.message);
      else if(data?.origin)render(data);
      const saved=await command('site-media-saved');
      if(!saved?.message)savedAccess(saved);
    }catch(e){
      setMessage(String(e.message||e));
      try{savedAccess(await command('site-media-saved'));}catch{}
    }
    finally{refreshing=false;}
  }
  async function save(field,value){
    setMessage('Applying…');
    try{
      const result=await command('site-media-set',{field,value});
      if(result?.message)throw Error(result.message);
      render(result);
      setMessage(field.endsWith('Device')?
        'Device updated. Reload the calling site if it does not switch automatically.':
        'Permission updated. Retry the microphone or webcam request.');
    }catch(e){setMessage('Could not update: '+String(e.message||e));await refresh();}
  }
  async function revoke(){
    try{
      const data=await command('site-media-revoke');
      if(data?.message)throw Error(data.message);
      render(data);
      setMessage('Microphone and webcam capture stopped. Site permissions reset to Ask Every Time.');
    }catch(e){setMessage(String(e.message||e));}
  }
  function build(){
    const host=make('section','system-popup-root minternet-context-menu media-devices-popup');
    host.id='mediaDevicesPopup';host.setAttribute('role','dialog');
    host.setAttribute('aria-label','Media Devices And Site Permissions');
    const header=make('div','media-devices-head');
    const title=make('strong','','Media Devices');
    const x=make('button','media-devices-close','×');x.type='button';x.setAttribute('aria-label','Close Media Devices');
    x.addEventListener('click',close);header.append(title,x);
    const origin=make('div','media-devices-origin');origin.id='mediaDeviceOrigin';
    const usage=make('div','media-devices-usage');usage.id='mediaDeviceUsage';
    const rows=make('div','media-devices-rows');
    for(const field of fieldIds){
      const line=make('label','media-devices-row');
      const caption=make('span','',labels[field]);
      const select=make('select','');select.id=field;
      select.setAttribute('aria-label','Active '+labels[field]);
      select.addEventListener('change',()=>void save(field,select.value));
      line.append(caption,select);rows.append(line);
    }
    const divider=make('div','media-devices-divider');
    const subtitle=make('strong','media-devices-subtitle','Site Permissions');
    const permissions=make('div','media-devices-permissions');
    for(const [field,label] of [['microphone','Microphone'],['camera','Webcam']]){
      const line=make('label','media-devices-row');
      line.append(make('span','',label));
      const select=make('select','');select.id=field+'Permission';
      select.setAttribute('aria-label',label+' Permission Rule');
      ruleOptions(select);
      select.addEventListener('change',()=>void save(field,select.value));
      line.append(select);permissions.append(line);
    }
    const footer=make('div','media-devices-bottom');
    const revokeButton=make('button','media-devices-revoke','Revoke Site Access');
    revokeButton.type='button';revokeButton.addEventListener('click',()=>void revoke());
    footer.append(revokeButton);
    const privacy=make('small','media-devices-privacy');privacy.id='mediaDevicePrivacy';
    const message=make('small','media-devices-message');message.id='mediaDeviceMessage';
    message.setAttribute('role','status');message.setAttribute('aria-live','polite');
    const saved=make('details','media-saved-details');
    const savedTitle=make('summary','','Saved Site Permissions');const savedList=make('div','');savedList.id='mediaSavedSites';
    saved.append(savedTitle,savedList);
    host.append(header,origin,usage,rows,divider,subtitle,permissions,footer,privacy,saved,message);
    return host;
  }
  async function open(){
    if(prompt||promptBusy)return;
    if(panel){close();return;}
    if(window.__TAURI__)await command('chrome-overlay',true);
    panel=build();document.body.append(panel);
    trigger.hidden=false;trigger.setAttribute('aria-expanded','true');
    position();
    document.addEventListener('pointerdown',outside,true);
    document.addEventListener('keydown',keyboard,true);
    await refresh();
  }
  trigger.addEventListener('click',()=>void open());
  window.addEventListener('blur',()=>{if(panel)close();});
  window.minternetMediaDevices={open,close};
  window.addEventListener('resize',position);
  function onState(state){
    if(!state)return;
    const id=state.activeId;
    if(id!==activeId){
      activeId=id;lastState=null;
      if(panel)void refresh();
      else void command('site-media-get').then(result=>{
        if(activeId!==id||result?.tabId!==id)return;
        lastState=result;indicator(result);
      }).catch(()=>{});
    }
    const tab=(state.tabs||[]).find(t=>t.id===id);
    const observed=lastState?.tabId===id?lastState.status:{};
    // Playback output and unapproved, pending or denied requests never
    // indicate camera/microphone access; only verified live capture does.
    indicator(lastState);
  }
  api.onState?.(onState);
  if(window.__TAURI__?.event?.listen){
    window.__TAURI__.event.listen('minternet:media-prompt',event=>{
      const r=event.payload;if(!r?.id||requests.some(x=>x.id===r.id))return;
      requests.push(r);void showPrompt();
    }).catch(()=>{});
    window.__TAURI__.event.listen('minternet:media-prompt-closed',event=>closePrompt(event.payload?.id)).catch(()=>{});
    window.__TAURI__.event.listen('minternet:media-prompt-error',event=>window.minternetToast?.(String(event.payload))).catch(()=>{});
    window.__TAURI__.event.listen('minternet:media-devices',async event=>{
      if(event.payload?.tabId!==activeId)return;
      const requestedTab=activeId;
      const result=await command('site-media-get');
      if(result?.message||activeId!==requestedTab||result?.tabId!==requestedTab)return;
      if(result?.origin){
        lastState=result;
        indicator(result);
        if(panel)render(result);
      }
    }).catch(()=>{});
  }
})();