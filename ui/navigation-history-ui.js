'use strict';
// Native per-tab navigation history; only ten rows are mounted at a time.
// Scroll to reveal the next ten, never more than fifty per direction.
(() => {
  const api=window.minternet;
  const back=document.getElementById('back'),forward=document.getElementById('forward');
  if(!api||!back||!forward)return;
  let panel=null,entries=[],shown=0,direction='',request=0,viewingRecovery=false;
  function close(){
    request++;viewingRecovery=false;
    panel?.remove();panel=null;
    document.removeEventListener('pointerdown',outside,true);
    document.removeEventListener('keydown',escape,true);
    if(window.__TAURI__)void api.command('chrome-overlay',false).catch(()=>{});
  }
  function outside(event){
    if(panel&&!panel.contains(event.target)&&!back.contains(event.target)&&!forward.contains(event.target))close();
  }
  function escape(event){if(event.key==='Escape'){event.preventDefault();close();}}
  function titleFor(item){
    if(item.title&&item.title!==item.url)return item.title;
    try{return new URL(item.url).hostname;}catch{return item.url;}
  }
  function nextTen(){
    if(!panel||viewingRecovery)return;
    const list=panel.querySelector('.navigation-history-list');
    for(const item of entries.slice(shown,shown+10)){
      const option=document.createElement('button');
      option.type='button';option.className='navigation-history-entry';
      const label=document.createElement('strong');label.textContent=titleFor(item);
      const detail=document.createElement('small');detail.textContent=item.url;
      option.append(label,detail);
      option.title=item.url;
      option.addEventListener('click',()=>{
        close();void api.command('navigation-history-jump',item.index).catch(()=>{});
      });
      list.append(option);
    }
    shown=Math.min(entries.length,shown+10);
  }
  function recoveryButton(text,handler){
    const button=document.createElement('button');button.type='button';
    button.className='navigation-history-entry';button.textContent=text;
    button.addEventListener('click',handler);return button;
  }
  function recoveryNote(text){
    const note=document.createElement('small');note.className='navigation-history-entry';
    note.textContent=text;return note;
  }
  async function showRecoveryChoices(title,list,token){
    if(!panel||token!==request)return;
    viewingRecovery=true;title.textContent='Recover previous sessions';
    const returnToBack=()=>{close();void open('back');};
    list.replaceChildren(recoveryButton('← Back',returnToBack),recoveryNote('Loading saved sessions…'));
    const result=await api.command('session-recovery-list').catch(()=>null);
    if(!panel||token!==request)return;
    list.replaceChildren(recoveryButton('← Back',returnToBack));
    if(result?.available===false){list.append(recoveryNote('Open the primary browser window to recover sessions.'));return;}
    if(result?.message){list.append(recoveryNote(result.message));return;}
    const sessions=Array.isArray(result?.sessions)?result.sessions.slice(0,10):[];
    if(!sessions.length){list.append(recoveryNote('No previous ordinary sessions are saved yet.'));return;}
    const reasonLabel={'closed':'Closed session','backup':'Previous backup','update':'Before update','recovered-window':'Previous window','before-restore':'Before recovery','previous':'Previous session'};
    for(const item of sessions){
      if(typeof item?.id!=='string'||!/^[a-f0-9]{64}$/.test(item.id)||!Number.isSafeInteger(item.at))continue;
      const date=new Date(item.at);
      const label=Number.isNaN(date.getTime())?'Previous session':date.toLocaleString();
      const details=(Number(item.tabs)||0)+' tabs · '+(Number(item.groups)||0)+' groups';
      const select=recoveryButton(label,()=>{
        if(!panel||token!==request)return;
        title.textContent='Recover selected session';
        const confirm=recoveryButton('Recover missing tabs',async()=>{
          if(!panel||token!==request)return;
          confirm.disabled=true;
          const groups=window.minternetGroups;
          if(groups?.beginDurableUndo&&!await groups.beginDurableUndo()){
            confirm.disabled=false;window.minternetToast?.('Tab groups are still saving. Please retry.');return;
          }
          try{
            const restored=await api.command('session-recovery-restore',{id:item.id,confirmed:true});
            if(restored?.recoveryReady)window.__minternetSessionRecoveryBlocked=false;
            if(restored?.restored>0&&restored.groupSession){
              if(!await groups?.restoreUndoGroupV3?.(restored.groupSession))window.minternetToast?.('Recovered tabs opened; group display is refreshing.');
            }
            close();
            window.minternetToast?.(restored?.message||(restored?.ok?'Recovered '+(restored.restored||0)+' tabs without closing existing tabs.':'Recovery could not finish.'));
          }catch(error){close();window.minternetToast?.('Recovery could not finish: '+String(error?.message||error));}
          finally{groups?.endDurableUndo?.();}
        });
        list.replaceChildren(recoveryNote(label+' · '+details),
          recoveryNote('Keeps your current tabs and groups. Missing tabs and older page copies open alongside them.'),
          confirm,recoveryButton('Cancel',()=>void showRecoveryChoices(title,list,token)));
      });
      const detail=recoveryNote(details+' · '+(reasonLabel[item.reason]||'Previous session'));
      select.append(detail);list.append(select);
    }
  }
  async function open(side){
    if(panel&&direction===side){close();return;}
    close();direction=side;
    const token=++request;
    const trigger=side==='back'?back:forward;
    let data,undoStatus=null;
    try{data=await api.command('navigation-history-list',side);}catch{data=[];}
    if(side==='back'&&window.__TAURI__)try{undoStatus=await api.command('undo-status');}catch{}
    if(token!==request)return;
    entries=Array.isArray(data)?data.slice(0,50):[];shown=0;
    if(!entries.length&&side!=='back')return;
    panel=document.createElement('section');panel.className='navigation-history-popup system-popup-root minternet-context-menu';
    panel.setAttribute('role','dialog');panel.setAttribute('aria-label',(side==='back'?'Back':'Forward')+' History');
    const title=document.createElement('strong');title.className='navigation-history-title';
    title.textContent=side==='back'?'Previous Pages':'Forward Pages';
    const list=document.createElement('div');list.className='navigation-history-list';
    list.addEventListener('scroll',()=>{
      if(list.scrollTop+list.clientHeight>=list.scrollHeight-48)nextTen();
    });
    panel.append(title,list);
    if(side==='back'){
      const undo=document.createElement('button');
      undo.type='button';undo.className='navigation-history-entry navigation-history-undo';
      undo.textContent='Undo last change';undo.setAttribute('aria-label','Undo last change');
      if(undoStatus&&typeof undoStatus.next==='string'){
        undo.title=undoStatus.next+' · '+Math.min(100,Math.max(0,Number(undoStatus.count)||0))+' available changes';
      }
      undo.addEventListener('click',()=>{close();void Promise.resolve(window.minternetUndoLast?.()).catch(()=>{});});
      // Undo is the first actionable option, even when no Back history exists.
      list.append(undo);
      if(window.__TAURI__)list.append(recoveryButton('Recover previous sessions',()=>void showRecoveryChoices(title,list,token)));
      const archived=Array.isArray(undoStatus?.archivedWindows)?undoStatus.archivedWindows:[];
      if(archived.length){
        const row=document.createElement('small');row.className='navigation-history-entry';
        row.textContent='Separate recovered window logs: '+archived.length;
        row.title='Independent histories are archived, not mixed with this window’s Undo.';
        list.append(row);
        for(const item of archived.flatMap(x=>Array.isArray(x.actions)?x.actions:[]).slice(0,3)){
          if(typeof item?.action!=='string')continue;
          const note=document.createElement('small');note.className='navigation-history-entry';
          note.textContent='Archived: '+item.action;list.append(note);
        }
      }
      for(const event of (Array.isArray(undoStatus?.log)?undoStatus.log.slice(-5).reverse():[])){
        if(typeof event?.action!=='string'||!Number.isFinite(event.undoneAt))continue;
        const row=document.createElement('small');row.className='navigation-history-entry';
        row.textContent='Undid: '+event.action+' · '+new Date(event.undoneAt*1000).toLocaleString();
        list.append(row);
      }
    }
    document.body.append(panel);
    const rect=trigger.getBoundingClientRect();
    panel.style.left=Math.max(4,Math.min(rect.left,innerWidth-304))+'px';
    panel.style.top=(rect.bottom+4)+'px';
    nextTen();
    document.addEventListener('pointerdown',outside,true);
    document.addEventListener('keydown',escape,true);
    if(window.__TAURI__)void api.command('chrome-overlay',true).catch(()=>{});
  }
  // Short click behaves like a conventional browser navigation button.
  // Holding a button opens its scrollable history instead.
  const DELAY_KEY='minternet.navigationHoldSeconds.v1';
  const setting=document.getElementById('navigationHistoryHoldDelay');
  let holdSeconds=0.25;
  try{
    const saved=Number(localStorage.getItem(DELAY_KEY));
    if(Number.isFinite(saved)&&saved>=0.1&&saved<=2)holdSeconds=saved;
  }catch{}
  if(setting){
    setting.value=String(holdSeconds);
    const save=()=>{
      const value=Number(setting.value);
      if(!Number.isFinite(value)||value<0.1||value>2)return;
      holdSeconds=Math.round(value*100)/100;
      try{localStorage.setItem(DELAY_KEY,String(holdSeconds));}catch{}
    };
    setting.addEventListener('change',save);
  }
  function bindNavigation(button,side){
    let timer=null,held=false,suppressNextClick=false,startX=0,startY=0;
    const cancel=()=>{if(timer!==null)clearTimeout(timer);timer=null;};
    button.addEventListener('pointerdown',event=>{
      if(event.button!==0 || button.disabled)return;
      cancel();held=false;suppressNextClick=false;
      startX=event.clientX;startY=event.clientY;
      timer=setTimeout(()=>{
        timer=null;
        if(button.disabled)return;
        held=true;
        suppressNextClick=true;
        void open(side);
      },Math.round(holdSeconds*1000));
    });
    button.addEventListener('pointermove',event=>{
      if(timer!==null&&(Math.abs(event.clientX-startX)>10||
                          Math.abs(event.clientY-startY)>10))cancel();
    });
    button.addEventListener('pointerup',cancel);
    button.addEventListener('pointercancel',()=>{cancel();held=false;suppressNextClick=false;});
    button.addEventListener('pointerleave',cancel);
    button.addEventListener('click',event=>{
      if(held||suppressNextClick){
        held=false;suppressNextClick=false;
        event.preventDefault();return;
      }
      cancel();
      close();
      if(side==='back'&&button.dataset.navigationAvailable==='false')return;
      void api.command(side).catch(()=>{});
    });
    // Native browser convention: right-click shows the same history list.
    button.addEventListener('contextmenu',event=>{
      event.preventDefault();
      cancel();held=false;suppressNextClick=true;
      if(!button.disabled)void open(side);
    });
  }
  bindNavigation(back,'back');
  bindNavigation(forward,'forward');
  window.addEventListener('blur',()=>{if(panel)close();});
  window.minternetNavigationHistory={close};
})();
