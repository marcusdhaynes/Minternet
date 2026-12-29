'use strict';
// Local history never records private tabs. URL completion combines the native
// non-private visit index with all saved bookmarks; no network suggestions.
(() => {
  const $=id=>document.getElementById(id);
  const address=$('address'),form=$('addressForm'),historyButton=$('historyManagerOpen');
  if(!address||!form||!historyButton||!window.minternet)return;
  const api=window.minternet;
  const command=(name,value)=>api.command(name,value);
  let dropdown=null,manager=null,entries=[],selected=-1,revision=0,hidden=false;
  // Focus alone never opens the history dropdown, including when a URL is prefilled.
  let typedThisFocus=false;
  let historyShown=0,historyRevision=0;
  let dismissTimer=null,fadeTimer=null,pointerInForm=false,pointerInDropdown=false,activeTabId,nativeHeight=0,nativeHeightPending=false;
  const OUTSIDE_DELAY=5000,FADE_DURATION=150;
  const safe=url=>{try{const parsed=new URL(url);return parsed.protocol==='https:'&&!parsed.username&&!parsed.password;}catch{return false;}};
  const privateActive=()=>{
    const data=window.minternetGroups?.getLatest();
    return Boolean(data?.tabs?.find(t=>t.id===data.activeId)?.private);
  };
  const compact=url=>{try{return new URL(url).hostname.replace(/^www\./,'');}catch{return url;}};
  const bookmarks=()=>{
    const state=window.minternetBookmarks?.getState();
    const result=[];
    const visit=nodes=>{
      for(const node of nodes||[]){
        if(node.kind==='folder')visit(node.children);
        else if(safe(node.url))result.push({url:node.url,title:node.name||compact(node.url),bookmark:true});
      }
    };
    visit(state?.items);
    return result;
  };
  function cancelDismiss(){
    if(dismissTimer!==null)clearTimeout(dismissTimer);dismissTimer=null;
    if(fadeTimer!==null)clearTimeout(fadeTimer);fadeTimer=null;
    dropdown?.classList.remove('history-fading');
  }
  function deferDismiss(){
    if(!dropdown||pointerInForm||pointerInDropdown){cancelDismiss();return;}
    if(dismissTimer!==null||fadeTimer!==null)return;
    dismissTimer=setTimeout(()=>{
      dismissTimer=null;
      if(!dropdown||pointerInForm||pointerInDropdown)return;
      dropdown.classList.add('history-fading');
      fadeTimer=setTimeout(()=>{fadeTimer=null;if(!pointerInForm&&!pointerInDropdown){hidden=true;hideSuggestions();}},FADE_DURATION);
    },OUTSIDE_DELAY);
  }
  function hideSuggestions(){
    const hadDropdown=Boolean(dropdown);
    cancelDismiss();revision++;selected=-1;entries=[];
    dropdown?.remove();dropdown=null;pointerInDropdown=false;
    address.setAttribute('aria-expanded','false');
    address.removeAttribute('aria-activedescendant');
    if(hadDropdown&&window.__TAURI__)requestNativeHeight(0);
  }
  function suggestionHost(){
    if(dropdown)return dropdown;
    const host=document.createElement('div');
    host.id='addressSuggestions';
    host.className='system-popup-root minternet-context-menu address-suggestions';
    host.setAttribute('role','listbox');
    host.setAttribute('aria-label','Address suggestions');
    host.addEventListener('pointerenter',()=>{pointerInDropdown=true;cancelDismiss();});
    host.addEventListener('pointerleave',()=>{pointerInDropdown=false;deferDismiss();});
    document.body.append(host);dropdown=host;
    address.setAttribute('aria-expanded','true');
    return host;
  }
  // A rapid tab switch, typing, or native resize can change the requested
  // overlay height while the previous asynchronous IPC is still pending.
  // Never let a late OPEN overwrite a newer CLOSE at the native compositor.
  // Send only one transaction at a time, coalescing to the latest height.
  function requestNativeHeight(height){
    if(height===nativeHeight)return;
    nativeHeight=height;
    if(!nativeHeightPending)void commitNativeHeight();
  }
  async function commitNativeHeight(){
    nativeHeightPending=true;
    const height=nativeHeight,host=dropdown;
    try{
      const result=await command('address-suggestions-overlay',height);
      if(height>0&&dropdown===host&&host&&height===nativeHeight&&Number.isFinite(result?.viewportHeight)){
        const box=form.getBoundingClientRect();
        const limit=Math.max(1,Math.min(335,Math.floor(result.viewportHeight*.56),Math.floor(result.viewportHeight-box.bottom-7)))+'px';
        if(host.style.maxHeight!==limit){host.style.maxHeight=limit;positionSuggestions();}
      }
    }catch{}finally{
      nativeHeightPending=false;
      if(height!==nativeHeight)void commitNativeHeight();
    }
  }
  function positionSuggestions(){
    if(!dropdown)return;
    const box=form.getBoundingClientRect();
    dropdown.style.top=(box.bottom+3)+'px';
    dropdown.style.left=Math.max(4,box.left)+'px';
    dropdown.style.width=Math.max(240,Math.min(box.width,innerWidth-box.left-8))+'px';
    if(window.__TAURI__&&!dropdown.style.maxHeight)dropdown.style.maxHeight='335px';
    // An address dropdown only needs its own top band of the native chrome.
    // Extending the transparent chrome over the whole page prevents clicks
    // on unrelated website/video controls until the history lifetime expires.
    if(window.__TAURI__){
      const height=Math.ceil((dropdown.getBoundingClientRect().bottom||box.bottom+338)+4);
      requestNativeHeight(height);
    }
  }
  function highlight(){
    if(!dropdown)return;
    [...dropdown.querySelectorAll('.history-suggestion')].forEach((el,i)=>{
      el.classList.toggle('chosen',i===selected);
      if(i===selected)address.setAttribute('aria-activedescendant',el.id);
    });
    if(selected<0)address.removeAttribute('aria-activedescendant');
  }
  function choose(url){
    if(!safe(url))return;
    hideSuggestions();
    address.value=url;
    address.blur();
    void command('navigate',url);
  }
  function show(items){
    entries=items.slice(0,9);selected=-1;
    if(!entries.length){hideSuggestions();return;}
    const host=suggestionHost();
    host.replaceChildren();
    for(const [i,entry] of entries.entries()){
      const row=document.createElement('div');row.className='history-suggestion';
      row.id='address-suggestion-'+i;row.setAttribute('role','option');
      row.title=entry.url;
      const icon=document.createElement('span');icon.className='history-suggestion-symbol';
      icon.textContent=entry.bookmark?'☆':'◷';
      const text=document.createElement('span');text.className='history-suggestion-text';
      const title=document.createElement('strong');title.textContent=entry.title||compact(entry.url);
      const subtitle=document.createElement('small');subtitle.textContent=entry.url;
      text.append(title,subtitle);
      const open=document.createElement('button');
      open.type='button';open.className='history-suggestion-open';
      open.append(icon,text);
      open.addEventListener('pointerdown',event=>event.preventDefault());
      open.addEventListener('click',()=>choose(entry.url));
      row.append(open);
      if(!entry.bookmark&&!privateActive()){
        const remove=document.createElement('button');
        remove.type='button';remove.className='history-suggestion-remove';
        remove.textContent='×';remove.title='Delete this history entry';
        remove.setAttribute('aria-label','Delete '+(entry.title||entry.url)+' from history');
        remove.addEventListener('pointerdown',event=>event.preventDefault());
        remove.addEventListener('click',async event=>{
          event.stopPropagation();
          const result=await command('history-remove',entry.url);
          if(result?.ok){
            entries=entries.filter(item=>item.url!==entry.url);
            if(document.activeElement===address)void updateSuggestions();
            else if(dropdown)show(entries);
          }
        });
        row.append(remove);
      }
      host.append(row);
    }
    positionSuggestions();deferDismiss();
  }
  async function updateSuggestions(){
    const token=++revision,query=address.value.trim().toLowerCase();
    if(!typedThisFocus||!query){hideSuggestions();return;}
    if(document.activeElement!==address||manager||hidden)return;
    const recent=privateActive()?[]:await command('history-search',query);
    if(token!==revision||document.activeElement!==address||manager||hidden)return;
    const filteredBookmarks=bookmarks().filter(entry=>!query||
      entry.url.toLowerCase().includes(query)||entry.title.toLowerCase().includes(query));
    const seen=new Set(),merged=[];
    // History comes first, already sorted newest visit to oldest.
    for(const entry of [...(Array.isArray(recent)?recent:[]),...filteredBookmarks]){
      if(!safe(entry.url)||seen.has(entry.url))continue;
      seen.add(entry.url);merged.push(entry);
      if(merged.length>=9)break;
    }
    show(merged);
  }
  address.addEventListener('focus',()=>{
    // The native chrome child can lose and regain focus while an existing
    // hover result is visible: never destroy it just for refocusing.
    hidden=false;if(dropdown){typedThisFocus=true;return;}
    typedThisFocus=false;
  });
  address.addEventListener('input',()=>{
    hidden=false;typedThisFocus=Boolean(address.value.trim());cancelDismiss();
    void updateSuggestions();
  });
  address.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&dropdown){event.preventDefault();hidden=true;hideSuggestions();}
    else if(event.key==='ArrowDown'||event.key==='ArrowUp'){
      if(!entries.length)return;
      event.preventDefault();
      selected=event.key==='ArrowDown'?(selected+1)%entries.length:
        selected<0?entries.length-1:(selected-1+entries.length)%entries.length;
      highlight();cancelDismiss();deferDismiss();
    }else if(event.key==='Enter'&&selected>=0&&entries[selected]){
      event.preventDefault();event.stopPropagation();
      choose(entries[selected].url);
    }
  });
  form.addEventListener('pointerenter',()=>{pointerInForm=true;cancelDismiss();});
  form.addEventListener('pointerleave',()=>{pointerInForm=false;deferDismiss();});
  // Reconcile hover on every actual pointer movement, including when a
  // result row was replaced asynchronously under a stationary pointer.
  document.addEventListener('pointermove',event=>{
    pointerInForm=form.contains(event.target);
    pointerInDropdown=Boolean(dropdown?.contains(event.target));
    if(pointerInForm||pointerInDropdown)cancelDismiss();else deferDismiss();
  },true);
  document.documentElement?.addEventListener('pointerleave',()=>{pointerInForm=false;pointerInDropdown=false;deferDismiss();});
  address.addEventListener('blur',()=>{
    // Focus loss alone must not dismiss a hovered history result.
    if(document.activeElement!==address)typedThisFocus=false;
    if(dismissTimer===null&&fadeTimer===null)deferDismiss();
  });
  // Close immediately on a real tab switch (especially Private/Tor) or
  // explicit navigation, rather than showing previous-tab history.
  api.onState?.(state=>{
    const id=state?.activeId;
    if(activeTabId!==undefined&&id!==activeTabId){typedThisFocus=false;hidden=true;hideSuggestions();}
    activeTabId=id;
  });
  form.addEventListener('submit',hideSuggestions);
  window.addEventListener('resize',positionSuggestions);
  function closeHistory(){
    if(!manager)return;
    manager.remove();manager=null;
    historyButton.setAttribute('aria-expanded','false');
    document.removeEventListener('pointerdown',outside,true);
    document.removeEventListener('keydown',escape,true);
    // History is embedded in Settings, which owns the native overlay lifetime.
  }
  function outside(event){
    if(manager&&!manager.contains(event.target)&&!historyButton.contains(event.target))closeHistory();
  }
  function escape(event){if(event.key==='Escape'){event.preventDefault();event.stopPropagation();closeHistory();}}
  function row(entry){
    const r=document.createElement('div');r.className='history-entry';
    const open=document.createElement('button');open.type='button';open.className='history-entry-open';
    const name=document.createElement('strong');name.textContent=entry.title||compact(entry.url);
    const url=document.createElement('small');url.textContent=entry.url;
    open.append(name,url);open.title=entry.url;
    open.addEventListener('click',event=>{
      if(event.ctrlKey||event.metaKey||event.button===1)void command('new-background-url',entry.url);
      else choose(entry.url);
      closeHistory();
    });
    open.addEventListener('auxclick',event=>{if(event.button===1){event.preventDefault();void command('new-background-url',entry.url);}});
    const remove=document.createElement('button');remove.className='history-remove';remove.type='button';
    remove.textContent='×';remove.title='Remove from history';remove.setAttribute('aria-label','Remove '+entry.title);
    remove.addEventListener('click',async()=>{
      const result=await command('history-remove',entry.url);
      if(result?.ok)await renderHistory();
    });
    r.append(open,remove);return r;
  }
  async function renderHistory(more=false){
    if(!manager)return;
    const token=++historyRevision,host=manager;
    const list=manager.querySelector('.history-entries');
    const load=manager.querySelector('.history-more');
    if(!more){historyShown=0;list.replaceChildren();}
    if(privateActive()){
      list.textContent='Browsing history is not saved or suggested in private tabs.';
      load.hidden=true;
      return;
    }
    const query=manager.querySelector('.history-filter')?.value.trim()||'';
    const recent=await command('history-list',{query,offset:historyShown,limit:75});
    if(!manager||manager!==host||token!==historyRevision)return;
    if(!Array.isArray(recent)||(!recent.length&&!historyShown)){
      list.textContent='No matching browsing history.';
      load.hidden=true;return;
    }
    for(const entry of recent){
      if(safe(entry.url))list.append(row(entry));
    }
    historyShown+=recent.length;
    load.hidden=recent.length<75;
  }
  async function openHistory(){
    if(manager){closeHistory();return;}
    hideSuggestions();
    window.minternetBookmarks?.openSettings?.();
    window.minternetPayment?.close?.();
    const panel=document.createElement('section');
    panel.className='system-popup-root minternet-context-menu history-popup history-settings-embedded';
    panel.setAttribute('role','dialog');panel.setAttribute('aria-label','Browsing History');
    const head=document.createElement('div');head.className='history-head';
    const title=document.createElement('strong');title.textContent='Browsing History';
    const close=document.createElement('button');close.type='button';close.textContent='×';
    close.title='Close History';close.setAttribute('aria-label','Close History');
    close.addEventListener('click',closeHistory);
    const clear=document.createElement('button');clear.type='button';clear.textContent='Clear';
    clear.title='Delete all saved browsing history';
    clear.addEventListener('click',async()=>{
      if(!window.confirm('Clear all saved browsing history? Bookmarks will be kept.'))return;
      const result=await command('history-clear');
      if(result?.ok)await renderHistory();
    });
    const filter=document.createElement('input');
    filter.type='search';filter.className='history-filter';
    filter.autocomplete='off';filter.placeholder='Search browsing history';
    filter.setAttribute('aria-label','Search browsing history');
    filter.addEventListener('input',()=>void renderHistory());
    const list=document.createElement('div');list.className='history-entries';
    const load=document.createElement('button');load.type='button';
    load.className='history-more';load.textContent='Show More';load.hidden=true;
    load.addEventListener('click',()=>void renderHistory(true));
    head.append(title,clear,close);panel.append(head,filter,list,load);
    historyButton.insertAdjacentElement('afterend',panel);manager=panel;
    historyButton.setAttribute('aria-expanded','true');
    document.addEventListener('pointerdown',outside,true);
    document.addEventListener('keydown',escape,true);
    await renderHistory();
  }
  window.addEventListener?.('blur',()=>{
    if(manager)closeHistory();
    // WebView2 may transfer OS focus while the physical cursor still hovers
    // above chrome. Blur is not a pointer-leave event. Keep the genuine hover
    // state unless the DOM explicitly says the pointer is elsewhere.
    // The pointer enter/leave and move events are the sole source of hover
    // truth, even if :hover itself becomes stale on an OS focus handoff.
    deferDismiss();
  });
  historyButton.addEventListener('click',()=>void openHistory());
  window.addEventListener('keydown',event=>{
    if((event.ctrlKey||event.metaKey)&&event.key.toLowerCase()==='h'){
      event.preventDefault();void openHistory();
    }
  });
  if(window.__TAURI__?.event?.listen)
    window.__TAURI__.event.listen('minternet:history-changed',()=>{
      if(manager)void renderHistory();
      if(document.activeElement===address&&!pointerInDropdown)void updateSuggestions();
    }).catch(()=>{});
  window.minternetHistory={open:openHistory,close:closeHistory};
})();
