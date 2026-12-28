'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.join(__dirname,'..'),read=p=>fs.readFileSync(path.join(root,p),'utf8');
const nonce='a'.repeat(64);
function harness({crossFrame=false}={}){
  const handlers={},messages=[],opens=[];
  let t=10,seed=0;
  class Element{
    constructor(tag,attrs={},label='',parent=null){this.tagName=tag.toUpperCase();this.attrs=attrs;this.textContent=label;this.parent=parent;this.parentElement=parent;this.innerText=label;
      this.href=attrs.href;this.target=attrs.target;this.value=attrs.value||'';}
    getAttribute(k){return this.attrs[k]??null}
    hasAttribute(k){return Object.hasOwn(this.attrs,k)}
    querySelector(){return null}
    matches(sel){
      if(sel==='video'||sel==='audio'||sel==='button')return this.tagName===sel.toUpperCase();
      if(sel==='a[href]'||sel==='area[href]')return this.tagName===sel.split('[')[0].toUpperCase()&&this.hasAttribute('href');
      if(sel==='[role="button"]'||sel==='[role="slider"]')return this.attrs.role===sel.split('"')[1];
      if(sel==='input[type="button"]'||sel==='input[type="submit"]'||sel==='input[type="range"]')return this.tagName==='INPUT'&&this.attrs.type===sel.split('"')[1];
      return false;
    }
    closest(selectors){if(selectors.split(',').some(s=>this.matches(s)))return this;return this.parent?.closest(selectors)||null;}
  }
  const document={hasFocus:()=>true,querySelector:()=>null,querySelectorAll:()=>[],addEventListener(){},removeEventListener(){}};
  const window={open(...args){opens.push(args);return null;},addEventListener(k,fn){handlers[k]=fn;},
    removeEventListener(){},chrome:{webview:{postMessage(data){assert.equal(typeof data,'string','Wry TryGetWebMessageAsString requires string messages');assert.ok(data.startsWith('minternet-popup-intent-v1:'));messages.push(JSON.parse(data.slice('minternet-popup-intent-v1:'.length)));}}}};
  window.top=crossFrame?{}:window;
  const sandbox={window,document,location:new URL('https://video.example/'),Element,
    URL,performance:{now:()=>t},crypto:{getRandomValues(a){a.fill(++seed);return a;}},
    getComputedStyle(el){return {opacity:el.attrs.opacity??'1'};},requestAnimationFrame(){},setTimeout(){},
    console,Reflect,Array,Uint8Array};
  vm.runInNewContext(read('ui/site-popup-blocker.js').replace('__MINTERNET_POPUP_NONCE__',nonce),sandbox);
  function click(element,overrides={}){
    const event={type:'click',button:0,isTrusted:true,target:element,composedPath:()=>[element],preventDefault(){this.prevented=true},stopImmediatePropagation(){this.stopped=true},...overrides};
    handlers[event.type](event);return event;
  }
  return {window,Element,messages,opens,click,advance(ms){t+=ms;}};
}
test('Strong intent never follows a timer, synthetic click, plain surface or video action',()=>{
  const h=harness();
  h.window.open('https://ad.example/');
  h.click(new h.Element('button',{},'Sign in'),{isTrusted:false});
  h.window.open('about:blank');
  h.click(new h.Element('video'));h.window.open('https://ad.example/');
  h.click(new h.Element('button',{},'Play video'));h.window.open('https://ad.example/');
  h.click(new h.Element('div'));h.window.open('https://ad.example/');
  assert.equal(h.messages.length,0);
  assert.equal(h.opens.length,5,'document never suppresses site event methods; native gate denies');
});
test('Strong intent pins actual deliberate link and cannot authorize unrelated destination or duplicate',()=>{
  const h=harness(),url='https://news.example/article';
  h.click(new h.Element('a',{href:url,target:'_blank'},'Read news'));
  assert.equal(h.messages.length,1);assert.equal(h.messages[0].t,url);assert.equal(h.messages[0].k,'link');
  assert.equal(h.messages[0].n,nonce);
  h.window.open('https://ad.example/');h.window.open(url);h.window.open(url);
  assert.equal(h.messages.length,1);
  h.click(new h.Element('a',{href:url},'Read news'));h.window.open('https://ad.example/');
  assert.equal(h.messages.length,1);
  h.window.open(url);assert.equal(h.messages.length,2);
  assert.notEqual(h.messages[0].p,h.messages[1].p);
});
test('Explicit sign-in/open-window controls work, but generic controls, download links and invisible anchors do not',()=>{
  const h=harness();
  h.click(new h.Element('button',{},'Sign in with Google'));h.window.open('about:blank');
  assert.equal(h.messages[0].k,'auth');assert.equal(h.messages[0].t,'about:blank');
  h.click(new h.Element('button',{},'Open report in new window'));h.window.open('https://reports.example/daily');
  assert.equal(h.messages[1].k,'open');
  h.click(new h.Element('button',{},'Sign in'));h.advance(4000);h.window.open('about:blank');
  h.click(new h.Element('a',{target:'_blank',href:'https://ad.example/',opacity:'0'}));
  h.click(new h.Element('a',{target:'_blank',href:'https://files.example/data',download:''},'Download'));
  h.click(new h.Element('button',{},'Continue'));h.window.open('https://ad.example/');
  assert.equal(h.messages.length,2);
});
test('Cross-frame portable fallback signal is always distinct from regular navigation',()=>{
  const h=harness({crossFrame:true});
  h.click(new h.Element('a',{target:'_blank',href:'https://destination.example/'},'Legitimate link'));
  assert.equal(h.messages.length,0);
  assert.equal(h.opens.length,1);
  const signal=new URL(h.opens[0][0]);
  assert.equal(signal.hostname,'minternet-popup-intent.invalid');
  assert.equal(signal.searchParams.get('t'),'https://destination.example/');
  assert.equal(signal.searchParams.get('n'),nonce);
});
test('Non-video pages never instantiate a MutationObserver or schedule scans',()=>{
  const h=harness();
  // Neither constructor nor a document root exists in this harness. Turning
  // on protection on a no-video page must still work without dynamic work.
  assert.doesNotThrow(()=>h.window.__minternetPopupOverlayGuard(true));
  assert.doesNotThrow(()=>h.window.__minternetPopupOverlayGuard(false));
  const script=read('ui/site-popup-blocker.js');
  assert.match(script,/if\(!activeVideos.length\)\{stopWatching\(\);return;\}/);
  assert.match(script,/new MutationObserver\(records=>\{if\(relevant\(records\)\)schedule\(\);\}\)/);
  assert.match(script,/setTimeout\(\(\)=>requestAnimationFrame\(scan\),250\)/);
});
test('Native popup policy precedes ordinary tab and OAuth popup routes; trusted settings and explicit test gate',()=>{
  const main=read('native/desktop/src-tauri/src/main.rs'),native=read('native/desktop/src-tauri/src/popup_blocker.rs');
  const route=main.slice(main.indexOf('.on_new_window(move |url, _features|'),main.indexOf('.on_page_load(move |view, event|',main.indexOf('.on_new_window(move |url, _features|')));
  assert.ok(route.indexOf('popup_blocker::allow')<route.indexOf('NewWindowResponse::Create'));
  assert.ok(route.indexOf('popup_blocker::allow')<route.indexOf('open_site_popup_tab'));
  assert.match(route,/popup_blocker::note_blocked\(&for_popup,private\|\|secret\)/);
  assert.match(main,/popup_blocker::attach\(&created,popup_gate\)/);
  assert.match(main,/popup_blocker::clear\(&popup_navigation_gate\)/);
  assert.match(main,/if webview.label\(\)!="chrome"\{return Err\("Popup settings/);
  assert.match(native,/args.IsUserInitiated\(&mut initiated\)/);
  assert.match(native,/g.record_native\(&target,initiated.as_bool\(\),Instant::now\(\)\)/);
  assert.match(native,/decode_web_message\(&body\)/);
  assert.match(native,/TryGetWebMessageAsString/);
  assert.match(read('ui/site-popup-blocker.js'),/post\('minternet-popup-intent-v1:'\+stringify\(\{minternetPopupIntent:1/);
  assert.match(native,/self.intent.take\(\)/);assert.match(native,/Mode::Strong=>intentional/);
  assert.match(native,/Mode::Standard=>native==Some\(true\)\|\|intentional/);
  assert.match(native,/popup-blocker\.v1\.json/);
  assert.match(read('ui/index.html'),/id="popupBlockerMode"/);
  assert.match(read('ui/settings-sections.js'),/move\(popups,'popupBlockerSettings'\)/);
  const workflow=read('.github/workflows/native-windows.yml');
  assert.match(workflow,/Wait-Proof "\$prefix-automatic\.ok"/);
  assert.match(workflow,/Wait-Proof "\$prefix-media\.ok"/);
  assert.match(workflow,/Wait-Proof "\$prefix-playback\.ok"/);
  assert.match(workflow,/Wait-Proof "\$prefix-link\.ok"/);
});

test('deceptive browser installer permission controls are stopped without modifying or dismissing the prompt',()=>{
  const h=harness();
  const modal=new h.Element('div',{},'Attention Please install Opera One to continue watching in safe mode. Use Only While Browsing Always Use');
  const affirmative=new h.Element('button',{},'Use Only While Browsing',modal);
  const other=new h.Element('button',{},'Always Use',modal);
  for(const type of ['pointerdown','mousedown','pointerup','mouseup','click']){
    const event=h.click(affirmative,{type});
    assert.equal(event.prevented,true);
    assert.equal(event.stopped,true);
  }
  assert.equal(h.opens.length,1);
  const signal=new URL(h.opens[0][0]);
  assert.equal(signal.pathname,'/browser-install-warning');
  assert.equal(signal.searchParams.get('n'),nonce);
  assert.deepEqual([...signal.searchParams.keys()],['n']);
  assert.equal(h.click(other).prevented,true);
  assert.equal(h.opens.length,1);
  assert.equal(h.click(new h.Element('button',{},'Cancel',modal)).prevented,undefined);
  assert.equal(modal.textContent.includes('Attention'),true);
  h.advance(6000);
  assert.equal(h.click(other).prevented,true);
  assert.equal(h.opens.length,2);
});
test('the scam guard leaves ordinary software downloads, permissions, payment and synthetic clicks alone',()=>{
  const h=harness();
  for(const text of [
    'Permission: allow this site to use camera. Use Only While Browsing Always Use',
    'Install Chrome. Use Only While Browsing Always Use',
    'Subscribe to continue watching. Use Only While Browsing Always Use',
    'Install Opera One to continue watching in safe mode. Cancel'
  ]){
    const control=new h.Element('button',{},'Always Use',new h.Element('div',{},text));
    assert.equal(h.click(control).prevented,undefined);
  }
  const modal=new h.Element('div',{},'Please install Opera One to continue watching in safe mode. Use Only While Browsing Always Use');
  assert.equal(h.click(new h.Element('button',{},'Always Use',modal),{isTrusted:false}).prevented,undefined);
  assert.equal(h.opens.length,0);
  assert.equal(h.messages.length,0);
});

test('invisible popup controls cannot obtain deliberate proof, while visible consent and navigation still work',()=>{
  const h=harness(),url='https://destination.example/';
  const hidden=new h.Element('div',{opacity:'0'});
  const fading=new h.Element('div',{opacity:'0.1'},'',new h.Element('div',{opacity:'0.2'}));
  for(const parent of [hidden,fading]){
    const link=new h.Element('a',{href:url,target:'_blank'},'Read article',parent);
    const event=h.click(link);
    assert.equal(event.prevented,undefined,'do not cancel or reroute the click');
    h.window.open(url);
    h.click(new h.Element('button',{},'Sign in',parent));
    h.window.open('about:blank');
  }
  assert.equal(h.messages.length,0);
  h.click(new h.Element('a',{href:url,target:'_blank'},'Read article'));
  h.click(new h.Element('button',{},'Sign in'));h.window.open('about:blank');
  assert.deepEqual(h.messages.map(m=>m.k),['link','auth']);
});
