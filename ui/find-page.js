'use strict';
// A compact per-window Find bar lives in trusted chrome, immediately after
// the Bookmark Bar. Native WebView2 keeps the website fully interactive below.
(() => {
  const $=id=>document.getElementById(id);
  const bar=$('findBar'),input=$('findQuery'),output=$('findResult');
  if(!bar||!input||!window.minternet)return;
  const call=(name,arg)=>window.minternet.command(name,arg);
  let visible=false,searchTimer=0,sequence=0,activeId=null;
  async function open(){
    visible=true;bar.hidden=false;document.documentElement.classList.add('find-open');
    // Focus synchronously; the native command also reclaims the chrome WebView.
    input.focus({preventScroll:true});input.select();
    try{await call('find-bar-set',true);}catch{}
    if(!visible)return;
    if(document.activeElement!==input){input.focus({preventScroll:true});input.select();}
    if(input.value)search(false,false);
  }
  async function close(){
    if(!visible)return;
    visible=false;bar.hidden=true;document.documentElement.classList.remove('find-open');
    clearTimeout(searchTimer);output.textContent='';
    void call('find-page',{query:'',request:++sequence}).catch(()=>{});
    try{await call('find-bar-set',false);}catch{}
  }
  function search(backward=false,advance=true){
    const request=++sequence;
    const query=input.value.trim();
    if(!query)output.textContent='';else output.textContent='Searching…';
    void call('find-page',{query,backward,advance,request}).then(result=>{
      if(request===sequence&&result?.message)output.textContent='Find unavailable';
    }).catch(()=>{if(request===sequence)output.textContent='Find unavailable';});
  }
  input.addEventListener('input',()=>{
    clearTimeout(searchTimer);
    ++sequence;
    if(!input.value.trim()){search(false,false);return;}
    searchTimer=setTimeout(()=>search(false,false),85);
  });
  for(const [id,backward] of [['findNext',false],['findPrevious',true]])
    $(id)?.addEventListener('click',()=>search(backward));
  $('findClose')?.addEventListener('click',()=>void close());
  input.addEventListener('keydown',event=>{
    if(event.key==='Enter'){event.preventDefault();search(event.shiftKey);}
    if(event.key==='Escape'){event.preventDefault();void close();}
  });
  window.addEventListener('keydown',event=>{
    if((event.ctrlKey||event.metaKey)&&event.key.toLowerCase()==='f'&&!event.altKey){
      event.preventDefault();void open();
    }else if(event.key==='Escape'&&visible){
      event.preventDefault();void close();
    }else if(event.key==='F3'&&visible){
      event.preventDefault();search(event.shiftKey);
    }
  },true);
  if(window.__TAURI__?.event?.listen){
    void window.__TAURI__.event.listen('minternet:find-open',()=>void open());
    void window.__TAURI__.event.listen('minternet:find-result',event=>{
      const result=event.payload;
      if(visible&&result?.request===sequence&&result?.query===input.value.trim()){
        output.textContent=result.count?(result.limited?'Match':result.index+' / '+result.count+(result.capped?'+':'')):'No matches';
      }
    });
  }
  window.minternet.onState?.(state=>{
    if(state?.activeId!==activeId){activeId=state?.activeId;if(visible){clearTimeout(searchTimer);search(false,false);}}
  });
  window.minternetFind={open,close};
})();
