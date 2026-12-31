'use strict';
// Shared frontend: replaces the Electron preload only inside the Tauri native app.
if (window.__TAURI__ && !window.minternet) {
  const api=window.__TAURI__;
  // Register the native popup event ONCE, not once per onState subscriber.
  // Several browser subsystems subscribe to state; each was opening a tab
  // independently for the same Ctrl-click or window.open event.
  let popupListenerStarted=false;
  // Keep visible ordinary actions and metadata checkpoints in their actual
  // user order. Read-only/media operations stay independent and responsive.
  const orderedActions=new Set(['undo-ui-checkpoint','group-session-checkpoint',
    'undo-status','undo','session-recovery-restore','quit','update-install','new','new-private','new-url',
    'new-private-url','new-background-url','new-private-background-url','pin',
    'unpin','toggle-pin','duplicate','close','close-many','navigate','home',
    'privacy','back','forward','split-add','split-remove','split-clear']);
  let orderedTail=Promise.resolve(),orderedPending=0;
  async function invokeOrdered(name,value){
    const result=await api.core.invoke('browser_action',{name,value});
    if(name!=='undo-ui-checkpoint'||result?.pending!==true)return result;
    // The native record was created once but its disk write was contended.
    // Retry only the same session save; never push a duplicate Undo record.
    for(let attempt=0;attempt<10;attempt++){
      await new Promise(resolve=>setTimeout(resolve,80));
      try{
        const flushed=await api.core.invoke('browser_action',{name:'undo-flush-checkpoint',value:null});
        if(flushed?.ok===true)return flushed;
      }catch{}
    }
    window.minternetToast?.('Undo history save is pending. The open session is still available.');
    return {message:'Undo checkpoint could not yet be durably saved'};
  }
  function queueNativeAction(name,value){
    const task=()=>invokeOrdered(name,value);
    const result=orderedPending?orderedTail.then(task):task();
    orderedPending++;
    orderedTail=Promise.resolve(result).catch(()=>{}).finally(()=>{orderedPending--;});
    return result;
  }
  function ensurePopupListener(){
    if(popupListenerStarted)return;
    popupListenerStarted=true;
    api.event.listen('minternet:open-tab',event=>{
      const detail=event.payload;
      const url=typeof detail==='string'?detail:detail?.url;
      const privateTab=typeof detail==='object' && detail?.private===true;
      if(typeof url==='string'&&/^https?:\/\//i.test(url)){
        const name=privateTab?'new-private-background-url':'new-background-url';
        const value={url,openerTabId:Number.isSafeInteger(detail?.openerTabId)?detail.openerTabId:null};
        void (window.minternet?.command(name,value)||queueNativeAction(name,value)).catch(()=>{});
      }
    }).catch(()=>{popupListenerStarted=false;});
  }
  ensurePopupListener();
  let genericOverlayOpen=false,addressSuggestionsOpen=false,downloadsOverlayOpen=false,mediaOverlayOpen=false;
  window.minternet={
    command:async (name,value)=>{
      try {
        if(orderedActions.has(name)&&name!=='group-session-checkpoint'&&window.minternetGroups?.flushGroupCheckpoint){
          // While a local group journal is pending because disk/IPC is
          // contended, ordinary browser actions (especially intentional tab
          // close) must never be blocked. The journal is retained and stable
          // IDs are reconciled against live tabs. Quit/update/Undo are strict
          // and wait for the actual acknowledged group generation first.
          const strict=name==='quit'||name==='update-install'||name==='undo'||name==='undo-status'||name==='session-recovery-restore';
          const saved=await window.minternetGroups.flushGroupCheckpoint(strict?2000:350);
          if(!saved&&strict)return {message:'Tab groups could not be saved yet. Please retry to preserve your session.'};
        }
        // Search choice is transported with each navigation, avoiding a race
        // between restoring preferences and the first typed query.
        const payload=name==='navigate'&&typeof value==='string'
          ? {address:value,searchEngine:window.minternetSearch?.getEngine?.()||'google'}
          : value===undefined?null:value;
        // A native transparent chrome WebView remains over the live page while
        // menus are open. Never blur, hide, or replace the underlying webpage.
        if(name==='chrome-overlay'||name==='address-suggestions-overlay'||name==='downloads-overlay'||name==='media-launch-overlay'){
          if(name==='downloads-overlay')downloadsOverlayOpen=Boolean(payload);
          else if(name==='media-launch-overlay')mediaOverlayOpen=Boolean(payload);
          else if(name==='address-suggestions-overlay')addressSuggestionsOpen=Number(payload)>0;
          else genericOverlayOpen=Boolean(payload);
          document.documentElement.classList.toggle('minternet-overlay-active',
            genericOverlayOpen||addressSuggestionsOpen||downloadsOverlayOpen||mediaOverlayOpen);
        }
        // Address completion independently owns a height-bounded chrome lease.
        // Generic popup dismissal must not collapse that visible history.
        if(orderedActions.has(name))return await queueNativeAction(name,payload);
        return await api.core.invoke('browser_action',{name,value:payload});
      }
      catch(err){ return {message:String(err)}; }
    },
    onState:cb=>{
      let alive=true,unlisten=()=>{},lastRevision=-1;
      const deliver=state=>{
        if(!alive||!state)return;
        // State snapshots and events can arrive out of order across IPC.
        // Ignore an older snapshot rather than pruning restored group members.
        const revision=state.snapshotRevision;
        if(Number.isSafeInteger(revision)){
          if(revision<=lastRevision)return;
          lastRevision=revision;
        }
        cb(state);
      };
      // Subscribe before fetching the initial snapshot, avoiding a mutation
      // between an earlier snapshot and a not-yet-installed listener.
      api.event.listen('minternet:state',event=>deliver(event.payload))
        .then(unsub=>{if(!alive){unsub();return;}unlisten=unsub;return api.core.invoke('browser_snapshot');})
        .then(deliver).catch(()=>{
          if(alive)api.core.invoke('browser_snapshot').then(deliver).catch(()=>{});
        });
      return ()=>{alive=false;unlisten();};
    },
    onFocusAddress:()=>()=>{}
  };
}
