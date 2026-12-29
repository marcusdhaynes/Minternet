// Native Minternet popup intent evidence. This document has no privileged
// command bridge. Only a real deliberate click can produce a one-use exact
// destination proof for its own WebView. Never cancel/replace site clicks or
// return a fabricated WindowProxy: WebView2 remains responsible for windows.
(() => {
  'use strict';
  if(!/^https?:$/.test(location.protocol))return;
  const nonce='__MINTERNET_POPUP_NONCE__';
  if(!/^[0-9a-f]{64}$/.test(nonce))return;
  const apply=Reflect.apply, rawOpen=window.open, URLConstructor=URL;
  const encode=encodeURIComponent, stringify=JSON.stringify, now=performance.now.bind(performance);
  const smoke='__MINTERNET_POPUP_SMOKE_TRACE__'==='enabled'&&location.origin==='https://example.com'&&!location.search;
  const random=crypto.getRandomValues.bind(crypto);
  const post=window===window.top&&window.chrome?.webview?.postMessage
    ?window.chrome.webview.postMessage.bind(window.chrome.webview):null;
  let gesture=null;
  // Only the explicitly enabled disposable Windows fixture produces these
  // small stage labels; no source text, target URLs or nonce is exposed.
  function smokeStage(stage){
    if(smoke&&post){try{post('minternet-popup-trace-v1:'+stringify({minternetPopupTrace:1,stage}));}catch{}}
  }
  function canonical(address){
    try{
      if(address==null||address==='')return 'about:blank';
      const u=new URLConstructor(String(address),location.href);
      if(u.href==='about:blank')return u.href;
      if(!/^https?:$/.test(u.protocol)||u.username||u.password||u.hostname==='minternet-popup-intent.invalid')return null;
      return u.href.length<=16384?u.href:null;
    }catch{return null;}
  }
  function proof(){
    const bytes=random(new Uint8Array(16));
    return Array.from(bytes,b=>('0'+b.toString(16)).slice(-2)).join('');
  }
  function labelOf(control){
    return [control.getAttribute('aria-label'),control.getAttribute('title'),
      control.tagName==='INPUT'?control.value:'',control.textContent]
      .filter(Boolean).join(' ').replace(/\s+/g,' ').trim().slice(0,200);
  }
  function realGesture(event){
    if(!event.isTrusted||!
       (event.type==='click'&&event.button===0||event.type==='auxclick'&&event.button===1))return false;
    // A capture event can be genuine while a site is unfocused in a retained
    // background WebView. Such a view should not open new foreground content.
    return typeof document.hasFocus!=='function'||document.hasFocus();
  }
  const authLabel=/(?:\b(?:sign[\s-]?in|log[\s-]?in|authenticate|authoriz[ez]|verify account|connect account|single sign[\s-]?on|sso)\b|\bcontinue\s+with\b)/i;
  const authPath=/(?:^|[\/_-])(?:login|signin|sign-in|auth|oauth|sso|authorize|account|identity)(?:[\/_-]|$)/i;
  const openLabel=/\b(?:open|launch|view|show)\b.{0,80}\b(?:new (?:tab|window)|pop[ -]?up)\b/i;
  const mediaLabel=/\b(?:play|pause|mute|unmute|volume|seek|fast forward|rewind|full[ -]?screen|pip|quality|caption|subtitle)\b/i;
  function authTarget(url){
    if(url==='about:blank')return true;
    try{
      const u=new URLConstructor(url);
      if(u.protocol!=='https:')return false;
      // Native auth_popup still validates the destination; these hints only
      // classify the user's intended action and never create a host exception.
      return authPath.test(u.pathname)||['accounts.google.com','login.microsoftonline.com',
        'login.live.com','appleid.apple.com','accounts.youtube.com','login.yahoo.com','auth0.com','id.kraken.com'].includes(u.hostname)||
        /\.(?:auth0|okta|onelogin)\.com$/i.test(u.hostname)||
        ['client_id','redirect_uri','response_type','code_challenge','SAMLRequest','samlrequest'].some(k=>u.searchParams.has(k))||
        authPath.test(location.pathname);
    }catch{return false;}
  }
  function sendIntent(target,kind,record){
    if(!target||!record||record.used)return;
    record.used=true;
    if(post){
      // Wry registers its own WebMessageReceived handler before Minternet.
      // Its TryGetWebMessageAsString call rejects a posted object. Use a
      // JSON string on the shared event transport (as the other native
      // messaging bridges do), then parse it once in the dedicated receiver.
      // The dedicated non-JSON wire prefix cannot be a Tauri IPC command;
      // the one-use secret stays lexical.
      try{post('minternet-popup-intent-v1:'+stringify({minternetPopupIntent:1,n:nonce,t:target,k:kind,p:record.proof}));smokeStage('sent-string');return;}
      catch{smokeStage('string-send-error');}
    }
    // Portable fallback and cross-origin iframes: a reserved, non-loading
    // browser signal. The host always denies that pseudo-window and validates
    // the secret and exact destination before permitting another request.
    try{apply(rawOpen,window,['https://minternet-popup-intent.invalid/permit?n='+nonce+
       '&t='+encode(target)+'&k='+kind+'&p='+record.proof,'_blank']);}catch{}
  }
  function blankTarget(link){
    if(link.target)return link.target.toLowerCase()==='_blank'||!['_self','_top','_parent'].includes(link.target.toLowerCase());
    const base=document.querySelector('base[target]');
    return !!base&&base.target.toLowerCase()==='_blank';
  }
  function transparentAnchor(link){
    // Empty invisible links are not an explicit visible navigation target.
    const name=labelOf(link);
    if(name||link.querySelector('img,svg,picture,button,input,[role="button"]'))return false;
    try{return Number(getComputedStyle(link).opacity)<=0.04;}catch{return false;}
  }
  // A trusted pointer event does not establish informed popup intent when
  // an invisible ancestor hides the control. Do not modify the page or
  // redirect the click to the underlying element; only withhold proof.
  function visibleIntent(control){
    try{
      let opacity=1;
      for(let el=control;el instanceof Element;el=el.parentElement){
        const style=getComputedStyle(el);
        if(style.display==='none'||(el===control&&['hidden','collapse'].includes(style.visibility)))return false;
        const value=Number(style.opacity);
        if(Number.isFinite(value))opacity*=value;
        if(opacity<=0.04)return false;
      }
      return true;
    }catch{return false;}
  }
  // Browser-install scams often imitate an operating-system permission
  // dialog, offering "use only while browsing" / "always use" instead of
  // showing a genuine browser download. Only intercept the affirmative
  // controls when the nearby visible text also coercively requests a browser
  // install/update. Never hide the dialog, alter its state, click a dismiss
  // button, bypass a site requirement or resume media. Users can leave safely.
  // This operates on trusted input only and does not scan pages in the background.
  let lastInstallWarning=-Infinity;
  function deceptiveInstallerControl(element){
    let control=element;
    const choice=/^(?:use only while browsing|always use)$/i;
    for(let i=0;control instanceof Element&&i<4;i++,control=control.parentElement){
      if(!choice.test(labelOf(control)))continue;
      // Exclude form fields and real permission widgets.
      if(control.closest('form,input,select,textarea'))return false;
      for(let scope=control.parentElement,depth=0;scope instanceof Element&&depth<6;scope=scope.parentElement,depth++){
        if(scope.tagName==='BODY'||scope.tagName==='HTML')break;
        const content=(scope.innerText||'').replace(/\s+/g,' ').trim();
        if(!content||content.length>420)continue;
        const install=/\b(?:install|update|download)\b.{0,65}\b(?:browser|opera(?: one)?|chrome|firefox|edge|brave|safari)\b/i.test(content);
        const coercion=/\b(?:to continue|before you can continue|in order to continue|to keep watching)\b.{0,70}\b(?:watching|browsing|viewing|safe mode|watch|browse|view)\b/i.test(content);
        if(install&&coercion&&/\buse only while browsing\b/i.test(content)&&/\balways use\b/i.test(content))return true;
      }
      break;
    }
    return false;
  }
  function guardInstaller(event){
    if(!event.isTrusted||event.button!==0||!['pointerdown','mousedown','pointerup','mouseup','click'].includes(event.type))return false;
    if(typeof document.hasFocus==='function'&&!document.hasFocus())return false;
    const target=event.composedPath?.().find(el=>el instanceof Element)||event.target;
    if(!deceptiveInstallerControl(target))return false;
    event.preventDefault();
    event.stopImmediatePropagation();
    if(now()-lastInstallWarning>5000){
      lastInstallWarning=now();
      // Fixed, nonce-bound browser signal: no webpage text, URLs, filenames,
      // privileged command arguments or access to browser state.
      try{apply(rawOpen,window,['https://minternet-popup-intent.invalid/browser-install-warning?n='+nonce,'_blank']);}catch{}
    }
    return true;
  }
  for(const type of ['pointerdown','mousedown','pointerup','mouseup'])window.addEventListener(type,guardInstaller,true);
  function capture(event){
    gesture=null;
    if(guardInstaller(event))return;
    if(!realGesture(event)){
      if(event.isTrusted)smokeStage('trusted-capture-not-focused');
      return;
    }
    smokeStage('trusted-capture');
    const path=typeof event.composedPath==='function'?event.composedPath():[event.target];
    const target=path.find(el=>el instanceof Element);
    if(!target)return;
    if(target.closest('video,audio,[role="slider"],input[type="range"]'))return;
    const link=target.closest('a[href],area[href]');
    if(link){
      if(link.hasAttribute('download')||transparentAnchor(link)||!visibleIntent(link))return;
      const address=canonical(link.href);
      if(!address||address==='about:blank')return;
      gesture={kind:'link',url:address,at:now(),proof:proof(),used:false};
      smokeStage('link-classified');
      if(blankTarget(link)||event.ctrlKey||event.metaKey||event.shiftKey||event.button===1){
        sendIntent(address,'link',gesture);
      }
      return;
    }
    const control=target.closest('button,input[type="button"],input[type="submit"],[role="button"]');
    if(!control||!visibleIntent(control))return;
    const label=labelOf(control);
    if(mediaLabel.test(label))return;
    const auth=authLabel.test(label)||(authPath.test(location.pathname)&&/^(?:continue|next|submit|verify)$/i.test(label));
    if(auth||openLabel.test(label)){
      gesture={kind:auth?'auth':'open',at:now(),proof:proof(),used:false};
      smokeStage(auth?'auth-classified':'open-classified');
    }
  }
  window.addEventListener('click',capture,true);
  window.addEventListener('auxclick',capture,true);
  if(typeof rawOpen==='function'){
    window.open=function(address,target,features){
      // For existing same-frame named targets no new window is requested;
      // leave the browser's usual handling alone. Otherwise the exact href
      // is compared against the one real click captured before page handlers.
      const name=String(target??'').toLowerCase();
      const requested=canonical(address);
      if(requested==='about:blank')smokeStage(gesture?'wrapper-auth-with-gesture':'wrapper-auth-no-gesture');
      if(!['_self','_parent','_top'].includes(name)&&requested&&gesture&&!gesture.used){
        const age=now()-gesture.at;
        if(age>=0&&age<=(gesture.kind==='auth'?3500:1200)){
          if(gesture.kind==='link'&&requested===gesture.url)sendIntent(requested,'link',gesture);
          else if(gesture.kind==='auth'&&authTarget(requested))sendIntent(requested,'auth',gesture);
          else if(gesture.kind==='open'&&requested!=='about:blank'&&!authTarget(requested)){
            sendIntent(requested,'open',gesture);
          }
        }
      }
      return apply(rawOpen,this,arguments);
    };
  }

  // Optional cosmetic guard, separate from the native popup decision. Do not
  // suppress any DOM input event. Only an actually invisible, empty new-window
  // anchor that sits on top of most of an already-playable HTML video is
  // treated as a click trap. Never remove elements, prompts, controls, text,
  // ads, login/payment screens, or media access checks. Restore its exact
  // inline pointer behavior when the precise condition no longer holds.
  if(window!==window.top)return;
  const changed=new Map(),encrypted=new WeakSet();
  let enabled=false, observer=null, pending=false, activeVideos=[];
  function restore(link){
    const previous=changed.get(link);
    if(!previous)return;
    changed.delete(link);
    if(link.style.getPropertyValue('pointer-events')==='none'&&link.style.getPropertyPriority('pointer-events')==='important'){
      if(previous.value)link.style.setProperty('pointer-events',previous.value,previous.priority);
      else link.style.removeProperty('pointer-events');
    }
  }
  function trap(link,videos){
    if(!link.isConnected||String(link.target).toLowerCase()!=='_blank'||
       link.hasAttribute('download')||!transparentAnchor(link)||link.hasAttribute('role')||
       link.hasAttribute('aria-controls'))return false;
    let url;
    try{url=new URLConstructor(link.href,location.href);}catch{return false;}
    if(!/^https?:$/.test(url.protocol)||url.origin===location.origin)return false;
    let rect,style;
    try{rect=link.getBoundingClientRect();style=getComputedStyle(link);}catch{return false;}
    if(!['absolute','fixed'].includes(style.position)||rect.width<120||rect.height<90)return false;
    for(const video of videos){
      if(video.mediaKeys||encrypted.has(video)||video.readyState<2||video.videoWidth<1||video.videoHeight<1)continue;
      const r=video.getBoundingClientRect();
      if(r.width<120||r.height<90||rect.width>r.width*1.25||rect.height>r.height*1.25)continue;
      const area=Math.max(0,Math.min(r.right,rect.right)-Math.max(r.left,rect.left))*
                 Math.max(0,Math.min(r.bottom,rect.bottom)-Math.max(r.top,rect.top));
      if(area<r.width*r.height*.80)continue;
      if(changed.has(link))return true;
      const x=(Math.max(r.left,rect.left)+Math.min(r.right,rect.right))/2;
      const y=(Math.max(r.top,rect.top)+Math.min(r.bottom,rect.bottom))/2;
      if(x<0||y<0||x>=document.documentElement.clientWidth||y>=document.documentElement.clientHeight)continue;
      const stack=document.elementsFromPoint(x,y);
      const anchorIndex=stack.indexOf(link),videoIndex=stack.indexOf(video);
      if(anchorIndex>=0&&videoIndex>anchorIndex)return true;
    }
    return false;
  }
  function readyVideos(){
    return Array.from(document.querySelectorAll('video')).slice(0,24)
      .filter(video=>video.isConnected&&!video.mediaKeys&&!encrypted.has(video)&&video.readyState>=2&&video.videoWidth>0&&video.videoHeight>0);
  }
  function stopWatching(){
    observer?.disconnect();observer=null;
    window.removeEventListener('resize',schedule,true);
    window.removeEventListener('scroll',schedule,true);
    activeVideos=[];
    for(const link of changed.keys())restore(link);
  }
  function relevant(records){
    // No document-wide selector scan for ordinary text/chat/editor updates.
    // Only candidate new-window links, a real video, its ancestors or removal
    // can affect this narrow cosmetic guard.
    const candidate=node=>node instanceof Element&&
      (node.matches('video,a[target="_blank" i]')||
       changed.has(node)||!!node.querySelector('video,a[target="_blank" i]'));
    for(const m of records){
      if(m.type==='attributes'){
        const el=m.target;
        if(el instanceof Element&&(el.matches('video,a[target="_blank" i]')||
           changed.has(el)||activeVideos.some(v=>el.contains(v))))return true;
      }else if(m.type==='characterData'){
        const anchor=m.target.parentElement?.closest('a[href]');
        if(anchor&&changed.has(anchor))return true;
      }else if((m.target instanceof Element&&changed.has(m.target))||
         Array.from(m.addedNodes).some(candidate)||Array.from(m.removedNodes).some(candidate)){
        return true;
      }
    }
    return false;
  }
  function scan(){
    pending=false;
    if(!enabled)return;
    activeVideos=readyVideos();
    if(!activeVideos.length){stopWatching();return;}
    for(const link of changed.keys()){if(!trap(link,activeVideos))restore(link);}
    for(const link of Array.from(document.querySelectorAll('a[target="_blank" i][href]')).slice(0,120)){
      if(changed.has(link)||!trap(link,activeVideos))continue;
      changed.set(link,{value:link.style.getPropertyValue('pointer-events'),priority:link.style.getPropertyPriority('pointer-events')});
      link.style.setProperty('pointer-events','none','important');
    }
  }
  function schedule(){
    if(!enabled||pending||!activeVideos.length)return;
    pending=true;setTimeout(()=>requestAnimationFrame(scan),250);
  }
  function watchReadyVideo(){
    if(!enabled)return;
    activeVideos=readyVideos();
    if(!activeVideos.length){stopWatching();return;}
    if(!observer&&document.documentElement){
      observer=new MutationObserver(records=>{if(relevant(records))schedule();});
      observer.observe(document.documentElement,{subtree:true,childList:true,characterData:true,attributes:true,
        attributeFilter:['target','href','style','class','title','aria-label','aria-controls','role']});
      window.addEventListener('resize',schedule,true);
      // Revalidate geometry on scroll; never leave a previously guarded
      // transparent link suppressed when it no longer overlaps real media.
      window.addEventListener('scroll',schedule,true);
    }
    schedule();
  }
  function videoState(event){
    if(event.target?.tagName!=='VIDEO')return;
    if(event.type==='encrypted')encrypted.add(event.target);
    watchReadyVideo();
  }
  Object.defineProperty(window,'__minternetPopupOverlayGuard',{configurable:false,writable:false,value:on=>{
    const wanted=on===true;
    if(wanted===enabled)return;
    enabled=wanted;
    for(const event of ['loadeddata','play','emptied','encrypted']){
      if(enabled)document.addEventListener(event,videoState,true);
      else document.removeEventListener(event,videoState,true);
    }
    if(!enabled){stopWatching();return;}
    // One initial query. On ordinary pages with no ready video, we install
    // no MutationObserver, animation frame, timer, or recurring DOM scan.
    // The native video state events above wake the guard only when needed.
    watchReadyVideo();
  }});
})();
