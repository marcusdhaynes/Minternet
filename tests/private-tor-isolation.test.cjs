'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const path=require('node:path');
const app=fs.readFileSync(path.join(__dirname,'../ui/app.js'),'utf8');
const rust=fs.readFileSync(path.join(__dirname,'../native/desktop/src-tauri/src/main.rs'),'utf8');
const render=app.slice(app.indexOf('function renderSiteIcon('),app.indexOf('// Split pane icons'));
function iconFixture(){
  const nativeTabIcons=new Map(),faviconCache=new Map(),calls=[];
  const context={URL,nativeTabIcons,faviconCache,document:{createElement:()=>({})},
    siteIconKey:url=>new URL(url).origin,paintIcon:(slot,src)=>calls.push(['paint',src]),
    iconFallback:host=>({host}),discoverSiteIcon:(...args)=>calls.push(['discover',...args]),
    rememberFavicon:(...args)=>calls.push(['persist',...args])};
  vm.createContext(context);vm.runInContext(render,context);
  const makeSlot=()=>({dataset:{},classList:{add(){},remove(){}},children:[],textContent:'',
    replaceChildren(){this.children=[];},append(el){this.children.push(el);},
    setAttribute(){},removeAttribute(name){if(name==='data-site-key')delete this.dataset.siteKey;}});
  return {context,nativeTabIcons,faviconCache,calls,makeSlot};
}
test('private and Tor icons never discover, reuse or persist an ordinary network cache entry',()=>{
 const f=iconFixture(),slot=f.makeSlot(),url='https://private.example/path',key=new URL(url).origin;
 f.faviconCache.set(key,{src:'https://ordinary-cdn.example/icon.png'});
 f.context.renderSiteIcon({id:2,url,private:true},slot);
 assert.deepEqual(f.calls,[]);assert.equal(slot.children[0].host,'private.example');
 assert.equal(slot.dataset.siteKey,undefined);
 f.nativeTabIcons.set(2,{key,src:'data:image/png;base64,AA=='});
 f.context.renderSiteIcon({id:2,url,private:true},slot);
 assert.deepEqual(f.calls,[['paint','data:image/png;base64,AA==']]);
 f.calls.length=0;
 f.context.renderSiteIcon({id:3,url,private:true,tor:true},slot);
 assert.equal(slot.textContent,'🧅');assert.deepEqual(f.calls,[]);assert.equal(slot.dataset.siteKey,undefined);
 f.context.renderSiteIcon({id:4,url,private:false},slot);
 assert.deepEqual(f.calls[0],['paint','https://ordinary-cdn.example/icon.png']);
});
test('closed opener is rejected and private link creation inherits its native mode',()=>{
 assert.match(rust,/return Err\("Opening tab was closed"\.into\(\)\)/);
 assert.match(rust,/b\.add_after\(private \|\| opener_private \|\| tor,opener,true\)/);
 assert.match(rust,/Tab closed before WebView creation/);
 assert.match(rust,/Tab closed during WebView creation/);
});
test('Tor exit check carries exact tab identity and validates it after connection repair',()=>{
 const body=rust.slice(rust.indexOf('if name=="tor-check"'),rust.indexOf('if name=="tor-reconnect"'));
 assert.match(body,/confirm_tor_tab_exists\(&app,id\)\?;\s*restore_tor_proxy\(&app,id,false\)\.await\?;\s*confirm_tor_tab_exists\(&app,id\)\?/);
 assert.match(body,/navigate_tab\(&app,id,Some/);
 assert.doesNotMatch(body,/browser\.active\(/);
 assert.match(app,/command\(item.action,item.requiresTor\?active.id:undefined\)/);
});
test('private and Tor tabs are not automatically unloaded or retained in undo snapshots',()=>{
 assert.match(rust,/browser\.tabs\.iter\(\)\.filter\(\|tab\|!undo_ephemeral\(tab\)\)\.map/);
 assert.match(rust,/restore_ephemeral_tabs\(&mut entry.tabs,&browser.tabs\)/);
 assert.match(rust,/if undo_ephemeral\(tab\) \|\| tab.id==active/);
 assert.match(rust,/if eligible && !undo_ephemeral\(tab\)/);
});
