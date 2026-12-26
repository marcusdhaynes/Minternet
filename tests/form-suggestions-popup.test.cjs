'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');
const source=fs.readFileSync(path.join(__dirname,'../ui/form-suggestions.js'),'utf8');

async function simulate({unlocked=true,logins=[{origin:'https://site.example',username:'alice',autofill:true},
    {origin:'https://site.example',username:'bob',autofill:true}],ctxY=30,origin='https://site.example'}={}){
  const calls=[],items=[],events={},editRequests=[];
  let currentOrigin=origin,currentTab=1;
  class Element{
    constructor(tag){this.tagName=tag.toUpperCase();this.hidden=false;this.style={};this.children=[];this.listeners={};this.offsetHeight=120;}
    setAttribute(){}
    addEventListener(name,cb){this.listeners[name]=cb;}
    append(...children){this.children.push(...children);}
    replaceChildren(...children){this.children=[...children];}
  }
  const viewport={innerWidth:640,innerHeight:52,__TAURI__:{},minternetToast(){}};
  const command=async(name,value)=>{
    calls.push({name,value,height:viewport.innerHeight});
    if(name==='browser-form-context')return {
      kind:'login',origin:currentOrigin,tabId:currentTab,top:52,x:33,y:ctxY,
      width:472,height:38,loginRect:{x:33,y:ctxY-38,width:472,height:38},saveReady:false,key:'login'
    };
    if(name==='vault-status')return {exists:true,unlocked};
    if(name==='vault-list')return logins;
    if(name==='vault-associate-login'||name==='vault-enable-login'||name==='vault-login-now')return {ok:true,filled:true};
    if(name==='chrome-overlay'){
      viewport.innerHeight=value?760:52;
      return {ok:true};
    }
    return null;
  };
  viewport.minternet={command};
  viewport.minternetLogins={openFor:async request=>editRequests.push(request)};
  viewport.addEventListener=(event,cb)=>{events[event]=cb};
  const document={
    body:{append(...children){items.push(...children);}},
    visibilityState:'visible',
    createElement(tag){return new Element(tag);},
    querySelector(){return null;},
    getElementById(){return null;}
  };
  let tick=null;
  vm.runInNewContext(source,{
    window:viewport,document,
    setInterval(cb){tick=cb;},
    requestAnimationFrame(cb){cb();},
    Promise,Math,Number
  });
  assert.ok(tick);
  tick();
  for(let i=0;i<8;i++)await new Promise(resolve=>setImmediate(resolve));
  const panel=items.find(item=>item.tagName==='SECTION');
  assert.ok(panel,'Missing popup');
  const inline=()=>calls.findLast(item=>item.name==='login-inline-controls'&&item.value)?.value;
  const act=async(name,token=inline()?.token)=>viewport.minternetFormSuggestions.inlineAction(name,token);
  return {viewport,document,events,panel,calls,inline,act,editRequests,
    changeSite:(newOrigin,newTab)=>{currentOrigin=newOrigin;currentTab=newTab}};
}

test('two compact buttons never open the full chrome overlay automatically',async()=>{
  const {panel,calls,inline}=await simulate();
  assert.equal(panel.hidden,true);
  assert.deepEqual(JSON.parse(JSON.stringify(inline().rect)),{x:33,y:-8,width:472,height:38});
  assert.equal(inline().tabId,1);
  assert.ok(!calls.some(c=>c.name==='chrome-overlay'));
});
test('ambiguous saved logins require an explicit Login icon click before opening a bounded chooser',async()=>{
  const {panel,calls,act}=await simulate({ctxY:690});
  assert.equal(panel.hidden,true);
  await act('login');
  assert.equal(panel.hidden,false);
  assert.equal(panel.style.width,'280px');
  const top=Number.parseFloat(panel.style.top);
  assert.ok(top>=52&&top+panel.offsetHeight<=760);
  const overlay=calls.find(item=>item.name==='chrome-overlay'&&item.value===true);
  assert.equal(overlay.height,52);
  const item=panel.children.find(i=>i.textContent==='Log in · bob');
  await item.listeners.click({preventDefault(){}});
  assert.ok(calls.some(c=>c.name==='vault-login-now'&&c.value.username==='bob'));
});
test('one disabled login is never enabled silently; Login button directly submits once without changing preference',async()=>{
  const {panel,calls,act}=await simulate({logins:[{origin:'https://site.example',username:'alice',autofill:false}]});
  assert.equal(panel.hidden,true);
  assert.ok(!calls.some(c=>c.name==='vault-login-now'||c.name==='vault-enable-login'));
  await act('login');
  assert.equal(calls.filter(c=>c.name==='vault-login-now').length,1);
  assert.ok(!calls.some(c=>c.name==='vault-enable-login'));
  assert.equal(panel.hidden,true);
});
test('edit opens the exact saved entry and preserves its disabled preference',async()=>{
  const {act,editRequests,calls}=await simulate({logins:[{origin:'https://site.example',username:'alice',autofill:false}]});
  await act('edit');
  assert.equal(editRequests.length,1);
  assert.equal(editRequests[0].username,'alice');
  assert.equal(editRequests[0].autofill,false);
  assert.ok(!calls.some(c=>c.name==='vault-login-now'||c.name==='vault-enable-login'));
});
test('unique enabled or preferred login stays automatic and never opens a chooser',async()=>{
  for(const logins of [[{origin:'https://site.example',username:'alice',autofill:true},{origin:'https://site.example',username:'bob',autofill:false}],[{origin:'https://site.example',username:'alice',autofill:true,preferred:true},{origin:'https://site.example',username:'bob',autofill:true}]]){
    const {panel,calls,act}=await simulate({logins});
    assert.equal(panel.hidden,true);
    assert.ok(!calls.some(c=>c.name==='chrome-overlay'||c.name==='vault-login-now'));
    await act('login');assert.ok(calls.some(c=>c.name==='vault-login-now'&&c.value.username==='alice'));
  }
});
test('locked vault requires unlock only after an explicit click',async()=>{
  const {panel,calls,act,editRequests}=await simulate({unlocked:false});
  assert.equal(panel.hidden,true);
  assert.ok(!calls.some(c=>c.name==='chrome-overlay'));
  await act('login');assert.equal(editRequests[0].origin,'https://site.example');
});
test('no controls for unmatched origin',async()=>{
  const {panel,calls,inline}=await simulate({logins:[]});
  assert.equal(panel.hidden,true);assert.equal(inline(),undefined);
  assert.equal(calls.filter(item=>item.name==='chrome-overlay').length,0);
});
test('WGU portal association is possible only after deliberate account selection',async()=>{
  const {panel,calls,act}=await simulate({origin:'https://access.wgu.edu',logins:[{origin:'https://my.wgu.edu',username:'student',autofill:false}]});
  assert.equal(panel.hidden,true);assert.ok(!calls.some(c=>c.name==='vault-associate-login'));
  await act('login');
  const link=panel.children.find(item=>item.textContent==='Link & enable WGU portal login · student');assert.ok(link);
  await link.listeners.click({preventDefault(){}});
  assert.ok(calls.some(c=>c.name==='vault-associate-login'&&c.value.origin==='https://my.wgu.edu'));
});
test('WGU association suggestions cannot transfer to a lookalike origin',async()=>{
  const {panel,inline}=await simulate({origin:'https://access.wgu.edu.evil.example',logins:[{origin:'https://my.wgu.edu',username:'student',autofill:true}]});
  assert.equal(panel.hidden,true);assert.equal(inline(),undefined);
});
test('stale inline gesture is rejected after tab or origin changes',async()=>{
  const {act,calls,changeSite}=await simulate({logins:[{origin:'https://site.example',username:'alice',autofill:true}]});
  await act('login','wrong-token');assert.ok(!calls.some(c=>c.name==='vault-login-now'));
  changeSite('https://site.example',2);await act('login');assert.ok(!calls.some(c=>c.name==='vault-login-now'));
});
test('no saved login WGU diagnostic remains available via the explicit Login icon',async()=>{
  const {panel,act}=await simulate({origin:'https://access.wgu.edu',logins:[]});
  assert.equal(panel.hidden,true);await act('login');assert.ok(panel.children.some(item=>item.textContent?.startsWith('No saved Minternet login for WGU')));
});
test('packaged icon controls have no access to credentials or native command capability',()=>{
  const html=fs.readFileSync(path.join(__dirname,'../ui/login-inline.html'),'utf8');
  const js=fs.readFileSync(path.join(__dirname,'../ui/login-inline.js'),'utf8');
  const native=fs.readFileSync(path.join(__dirname,'../native/desktop/src-tauri/src/login_inline.rs'),'utf8');
  assert.equal((html.match(/<button /g)||[]).length,2);
  assert.match(html,/aria-label="Log in"/);assert.match(html,/aria-label="Edit login/);
  assert.match(js,/if\(!event.isTrusted\)return/);assert.doesNotMatch(js,/invoke|password|__TAURI__/);
  assert.match(native,/id!=lease.id\|\|url!=lease.url/);
  assert.match(native,/\.on_navigation\(/);
});
