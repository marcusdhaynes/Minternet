/* Native-only password autofill. Rust selects one allowed encrypted credential
   on an authorized HTTPS origin. Submit eligible sign-in forms once. */
(function(){
  'use strict';
  const credential=__MINTERNET_LOGIN_PAYLOAD__;
  if(location.protocol!=='https:'||location.origin!==credential.origin||window!==window.top)return;
  // An authorized periodic native refresh must not tear down a live lease
  // (including its delayed submission). Explicit user actions replace it.
  if(credential.backgroundRetry===true&&window.__minternetLoginJob){
    credential.password='';credential.username='';return;
  }
  const status={usernameFilled:false,passwordFilled:false,
    submitted:window.__minternetLoginAttempted===true,waiting:true};
  window.__minternetLoginStatus=status;
  const marked=window.__minternetFilledLoginInputs||new WeakSet();
  const touched=window.__minternetUserChangedLoginInputs||new WeakSet();
  const listening=window.__minternetLoginInputListeners||new WeakSet();
  const lastFilled=window.__minternetLastLoginFillTime||new WeakMap();
  window.__minternetFilledLoginInputs=marked;window.__minternetUserChangedLoginInputs=touched;
  window.__minternetLoginInputListeners=listening;window.__minternetLastLoginFillTime=lastFilled;
  try{window.__minternetLoginJob?.stop?.();}catch{}
  const register=/(?:sign.?up|register|create.?account|join|forgot.?password|reset.?password|change.?password)/i;
  const signin=/(?:log.?in|sign.?in|sign.?on|pingfed|saml|sso|auth|account|session|identify)/i;
  const ownerUrl=doc=>doc===document?location.href:doc?.defaultView?.location?.href;
  const exactDoc=doc=>{
    if(doc===document)return location.protocol==='https:'&&location.origin===credential.origin;
    try{return !!doc&&doc.defaultView?.location?.origin===credential.origin&&
      doc.defaultView?.location?.protocol==='https:';}catch{return false;}
  };
  const routeText=doc=>{
    try{return doc===document?location.pathname+' '+(location.hash||''):
      (doc.defaultView.location.pathname||'')+' '+(doc.defaultView.location.hash||'');}catch{return '';}
  };
  const safeRoute=doc=>exactDoc(doc)&&!register.test(routeText(doc));
  const visibleNode=el=>{
    if(!el||el.isConnected===false||el.hidden||!el.getClientRects?.().length)return false;
    try{
      const win=el.ownerDocument?.defaultView||window;
      for(let node=el;node;node=node.parentElement||node.getRootNode?.().host){
        const style=win.getComputedStyle?.(node);
        if(node.hidden||node.inert||node.getAttribute?.('aria-hidden')==='true'||
          style?.display==='none'||style?.visibility==='hidden'||style?.visibility==='collapse'||
          style?.opacity==='0')return false;
      }
    }catch{return false;}
    return true;
  };
  const visible=el=>el?.tagName==='INPUT'&&!el.disabled&&!el.readOnly&&visibleNode(el)&&
    !['hidden','file'].includes(el.type)&&safeRoute(el.ownerDocument);
  const token=el=>(el.getAttribute('autocomplete')||'').toLowerCase().split(/\s+/);
  const hint=el=>[el.name,el.id,el.placeholder,el.getAttribute('aria-label'),el.labels?.[0]?.textContent,
    el.closest('label')?.textContent,el.getAttribute('title'),el.getAttribute('data-testid')].join(' ').toLowerCase();
  const rootOf=el=>el.getRootNode?.()||el.ownerDocument;
  const sameScope=(a,b)=>a.ownerDocument===b.ownerDocument&&
    (a.form||rootOf(a))===(b.form||rootOf(b));
  const validAction=(form,doc)=>{
    if(!form)return true;
    try{
      const raw=form.getAttribute('action');
      const url=new URL(raw||ownerUrl(doc),doc.baseURI||ownerUrl(doc));
      if(url.protocol!=='https:'||url.origin!==credential.origin||
        register.test([raw,form.id,form.className].join(' ')))return false;
      // A cross-origin submission override is not an eligible login form,
      // even though autofill itself never clicks or submits anything.
      for(const button of form.querySelectorAll?.('[formaction]')||[]){
        const dest=new URL(button.getAttribute('formaction')||ownerUrl(doc),doc.baseURI||ownerUrl(doc));
        if(dest.protocol!=='https:'||dest.origin!==credential.origin||register.test(dest.pathname+' '+dest.hash))return false;
      }
      return true;
    }catch{return false;}
  };
  const safeInput=el=>visible(el)&&validAction(el.form,el.ownerDocument);
  const invalidAccount=el=>token(el).includes('one-time-code')||
    /otp|one.?time|verification|mfa|auth.?code|search|security.?code|captcha/i.test(hint(el));
  const userCandidate=el=>token(el).includes('username')||token(el).includes('email')||
    el.type==='email'||(el.type==='text'&&/user|email|e.?mail|login|account|identifier|net.?id|student.?id|sign.?on/i.test(hint(el)));
  const accountInput=el=>['text','email','tel'].includes(el.type)&&!invalidAccount(el);
  let done=false,observer=null,delayed=0,expiry=0,last=0,submitTimer=0;
  const frameNodes=new Set(),watchedRoots=new Set();
  const watchOptions={childList:true,subtree:true,attributes:true,
    attributeFilter:['type','autocomplete','style','class','disabled','readonly','name','placeholder','aria-label','hidden','action','formaction']};
  function roots(){
    const result=[document],seen=new Set(result),queue=[document];let budget=0;
    while(queue.length&&budget<12000&&result.length<48){
      const root=queue.shift();
      let nodes;try{nodes=root.querySelectorAll('*');}catch{continue;}
      for(const node of nodes){
        if(++budget>12000)break;
        if(node.shadowRoot&&!seen.has(node.shadowRoot)&&visibleNode(node)){
          seen.add(node.shadowRoot);queue.push(node.shadowRoot);result.push(node.shadowRoot);
        }
        if(node.tagName==='IFRAME'&&visibleNode(node)){
          if(!frameNodes.has(node)){frameNodes.add(node);try{node.addEventListener('load',attempt);}catch{}}
          try{
            const frame=node.contentDocument;
            if(exactDoc(frame)&&!seen.has(frame)){seen.add(frame);queue.push(frame);result.push(frame);}
          }catch{}
        }
      }
    }
    if(observer)for(const root of result){
      const target=root.documentElement||root;
      if(!watchedRoots.has(target)){watchedRoots.add(target);try{observer.observe(target,watchOptions);}catch{}}
    }
    return result;
  }
  function fields(){
    const list=[];
    for(const root of roots())try{list.push(...root.querySelectorAll('input'));}catch{}
    return [...new Set(list)].filter(safeInput);
  }
  function track(el){
    if(listening.has(el))return;
    listening.add(el);
    const userChanged=event=>{if(event.isTrusted)touched.add(el);};
    el.addEventListener?.('input',userChanged);
    el.addEventListener?.('change',userChanged);
  }
  function put(el,value){
    if(!el||!safeInput(el)||el.value||touched.has(el)||typeof value!=='string'||!value)return false;
    const now=Date.now();if(lastFilled.has(el)&&now-lastFilled.get(el)<900)return false;
    const win=el.ownerDocument?.defaultView||window;
    const setter=Object.getOwnPropertyDescriptor(win.HTMLInputElement?.prototype||HTMLInputElement.prototype,'value')?.set;
    if(setter)setter.call(el,value);else el.value=value;
    const EventType=win.Event||Event;
    marked.add(el);lastFilled.set(el,now);
    el.dispatchEvent(new EventType('input',{bubbles:true,composed:true}));
    // Site may remount or retarget the form on input. Do not emit a change on an unrelated origin.
    if(safeInput(el))el.dispatchEvent(new EventType('change',{bubbles:true,composed:true}));
    return true;
  }
  function accountFor(inputs,password){
    const local=inputs.filter(el=>el!==password&&sameScope(el,password)&&accountInput(el));
    const named=local.filter(userCandidate);
    if(named.length===1)return named[0];
    if(named.length>1)return null;
    if(local.length===1)return local[0];
    // Some SSO pages have a sole username outside their form. Never pair
    // across frames or unrelated explicit forms.
    if(password.form&&local.length===0){
      const others=inputs.filter(el=>el.ownerDocument===password.ownerDocument&&!el.form&&accountInput(el));
      if(others.length===1&&inputs.filter(el=>el.ownerDocument===password.ownerDocument&&el.type==='password').length===1)return others[0];
    }
    return null;
  }
  function focused(){
    let f=document.activeElement;
    for(let depth=0;f&&depth<8;depth++){
      try{
        const next=f.shadowRoot?.activeElement||(f.tagName==='IFRAME'&&exactDoc(f.contentDocument)?f.contentDocument.activeElement:null);
        if(!next)break;f=next;
      }catch{break;}
    }
    return f;
  }
  function select(candidates){
    if(candidates.length===1)return candidates[0];
    const f=focused();
    if(!f||!visible(f))return null;
    const scope=candidates.filter(el=>sameScope(el,f));
    return scope.length===1?scope[0]:null;
  }
  const challengePattern=/(?:captcha|recaptcha|hcaptcha|turnstile|one.?time|verification.?code|security.?code|authenticator|two.?factor|multi.?factor|\bmfa\b|\botp\b)/i;
  function challengePresent(doc){
    if(challengePattern.test(routeText(doc)))return true;
    for(const root of roots()){
      for(const node of root.querySelectorAll('input,iframe,[data-sitekey],[id*="captcha" i],[class*="captcha" i]')){
        if(!visibleNode(node))continue;
        if(node.tagName==='INPUT'&&(token(node).includes('one-time-code')||challengePattern.test(hint(node))))return true;
        if(node.hasAttribute?.('data-sitekey')||challengePattern.test([
          node.id,node.className,node.getAttribute?.('src'),node.getAttribute?.('title')].join(' ')))return true;
      }
    }
    return false;
  }
  const signOnLabel=button=>[button.textContent,button.value,button.getAttribute?.('aria-label'),button.id,button.name].join(' ');
  function safeSubmitMethod(form,button){
    // A native submit control can disclose credentials in the URL if the
    // HTML form's effective method defaults to GET or is overridden to GET.
    // A true type=button has no native form submission behavior; its own
    // vetted exact-origin sign-in handler is the intended entry point.
    if(button.type==='button')return true;
    if(button.type!=='submit')return false;
    const override=button.getAttribute?.('formmethod');
    const method=override===null||override===undefined?form.getAttribute('method'):override;
    return typeof method==='string'&&method.toLowerCase()==='post';
  }
  function submitButton(form){
    const controls=[...form.querySelectorAll('button,input[type="submit"],input[type="button"]')]
      .filter(b=>b.form===form&&!b.disabled&&visibleNode(b)&&!['reset','checkbox'].includes(b.type));
    // Only an unambiguous, explicit sign-in control. This includes SSO
    // JavaScript buttons; invoking their click preserves site's own handlers.
    const positive=controls.filter(b=>/log.?in|sign.?in|sign.?on/i.test(signOnLabel(b))&&
      !/sign.?up|register|forgot|reset|cancel|other.?account/i.test(signOnLabel(b)));
    return positive.length===1&&safeSubmitMethod(form,positive[0])?positive[0]:null;
  }
  function attemptSubmit(account,password,form){
    if(!credential.autoSubmit||status.submitted||submitTimer||
       !form||!account||account.form!==form||password.form!==form||
       !validAction(form,password.ownerDocument)||!submitButton(form))return;
    // Native retries can run on every navigation and when an SPA remounts.
    // A short origin-scoped cooldown avoids repeated authentication attempts.
    let store;
    try{store=password.ownerDocument.defaultView?.sessionStorage||window.sessionStorage;
      if(!store||Date.now()-Number(store.getItem('minternet-login-attempt-v1')||0)<60000&&
          store.getItem('minternet-login-attempt-v1'))return;
    }catch{return;} // Fail closed if we cannot keep the redirect guard.
    submitTimer=setTimeout(()=>{
      submitTimer=0;
      if(done||status.submitted||window.__minternetLoginAttempted===true||
        document.visibilityState==='hidden'||!safeRoute(document)||!safeRoute(password.ownerDocument)||
        !safeInput(account)||!safeInput(password)||!marked.has(password)||
        account.form!==form||password.form!==form||touched.has(account)||touched.has(password)||
        account.value!==credential.username||password.value!==credential.password||
        !validAction(form,password.ownerDocument)||challengePresent(password.ownerDocument)||
        typeof form.checkValidity!=='function'||!form.checkValidity())return;
      const button=submitButton(form);
      if(!button||typeof button.click!=='function')return;
      try{store.setItem('minternet-login-attempt-v1',String(Date.now()));}catch{return;}
      window.__minternetLoginAttempted=true;status.submitted=true;
      stop();
      button.click();
    },180);
  }
  function tryFill(){
    if(done)return;
    if(location.origin!==credential.origin||document.visibilityState==='hidden'||!safeRoute(document)){stop();return;}
    // Rich-text editors (including the ChatGPT composer) are never login
    // fields. A watch running during typing would otherwise scan the whole
    // document, including every changed editor node, and force layout reads.
    // End the lease, not the editor interaction; the native retry can
    // rediscover an actual login once the user leaves the editor.
    const active=focused();
    if(active?.isContentEditable||active?.tagName==='TEXTAREA'){stop();return;}
    const inputs=fields();for(const el of inputs)track(el);
    const passwords=inputs.filter(el=>el.type==='password');
    const candidates=passwords.filter(el=>
      !token(el).some(x=>x==='new-password'||x==='one-time-code')&&
      !passwords.some(other=>other!==el&&sameScope(other,el))&&
      !register.test(hint(el)));
    const password=select(candidates);
    if(password){
      const account=accountFor(inputs,password);
      // If there are competing username candidates in the form, do not fill
      // a password against an account the browser cannot identify.
      const competing=inputs.filter(el=>accountInput(el)&&sameScope(el,password));
      if(!account&&(competing.length>0||!token(password).includes('current-password')&&!signin.test(routeText(password.ownerDocument))))return;
      if(password.value&&!marked.has(password)||account?.value&&account.value!==credential.username||
        touched.has(password)||account&&touched.has(account))return;
      if(account)put(account,credential.username);
      if(!safeInput(password)||account&&account.isConnected===false)return;
      if(account&&account.value!==credential.username)return;
      put(password,credential.password);
      status.usernameFilled=Boolean(account&&account.value===credential.username);
      status.passwordFilled=password.value===credential.password;
      status.waiting=!(status.usernameFilled&&status.passwordFilled);
      if(status.usernameFilled&&status.passwordFilled)attemptSubmit(account,password,password.form);
      return;
    }
    // A username-first sign-in step may arrive later; never fill a neutral
    // newsletter/contact field or an ambiguous login/registration form.
    if(passwords.length)return;
    const candidatesUser=inputs.filter(el=>accountInput(el)&&
      (token(el).includes('username')||(userCandidate(el)&&signin.test(
        routeText(el.ownerDocument)+' '+[el.form?.getAttribute('action'),el.form?.id,el.form?.className].join(' ')))));
    const scoped=candidatesUser.length?candidatesUser:inputs.filter(el=>accountInput(el)&&
      signin.test(routeText(el.ownerDocument))&&inputs.filter(other=>sameScope(other,el)&&accountInput(other)).length===1);
    const account=select(scoped);
    if(account&&!touched.has(account)&&(!account.value||account.value===credential.username)){
      put(account,credential.username);status.usernameFilled=account.value===credential.username;
    }
  }
  function attempt(){
    if(done)return;const now=Date.now();
    if(now-last<70){if(!delayed)delayed=setTimeout(()=>{delayed=0;attempt();},75);return;}
    last=now;tryFill();
  }
  function stop(){
    done=true;observer?.disconnect();
    for(const frame of frameNodes)try{frame.removeEventListener('load',attempt);}catch{}
    frameNodes.clear();watchedRoots.clear();
    document.removeEventListener('focusin',attempt,true);
    window.removeEventListener('pageshow',attempt);window.removeEventListener('popstate',attempt);
    window.removeEventListener('hashchange',attempt);window.removeEventListener('pagehide',stop);
    if(delayed)clearTimeout(delayed);if(expiry)clearTimeout(expiry);if(submitTimer)clearTimeout(submitTimer);
    credential.password='';credential.username='';
    if(window.__minternetLoginJob?.stop===stop)window.__minternetLoginJob=null;
  }
  window.__minternetLoginJob={stop};
  attempt();
  if(done||!document.documentElement)return;
  observer=new MutationObserver(attempt);roots();
  document.addEventListener('focusin',attempt,true);
  window.addEventListener('pageshow',attempt);window.addEventListener('popstate',attempt);
  window.addEventListener('hashchange',attempt);window.addEventListener('pagehide',stop);
  // Native retry re-authorizes with the vault each pass; never retain a
  // password in page memory for a 90-second observer after the vault locks.
  expiry=setTimeout(stop,2500);
})()
