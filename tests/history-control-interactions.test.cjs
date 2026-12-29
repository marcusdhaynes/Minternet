'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
class Element{
 constructor(tag){this.tagName=tag;this.children=[];this.parent=null;this.listeners={};this.dataset={};this.attributes={};this.style={};this.className='';this.value='';this.classList={add:n=>{this.className+=' '+n;},remove:n=>{this.className=this.className.split(' ').filter(x=>x!==n).join(' ');},toggle(){},contains:n=>this.className.split(' ').includes(n)};}
 addEventListener(n,f){(this.listeners[n]??=[]).push(f);}
 removeEventListener(){}
 setAttribute(k,v){this.attributes[k]=v;}
 removeAttribute(k){delete this.attributes[k];}
 append(...items){for(const i of items){i.parent=this;this.children.push(i);}}
 replaceChildren(){for(const i of this.children)i.parent=null;this.children=[];}
 remove(){if(this.parent){this.parent.children=this.parent.children.filter(i=>i!==this);this.parent=null;}}
 contains(el){for(let node=el;node;node=node.parent)if(node===this)return true;return false;}
 querySelector(sel){return this.querySelectorAll(sel)[0]||null;}
 querySelectorAll(sel){return this.children.flatMap(e=>[...(e.classList.contains(sel.slice(1))?[e]:[]),...e.querySelectorAll(sel)]);}
 getBoundingClientRect(){return {left:30,bottom:60,right:400,width:380}}
 blur(){}
 fire(n,extra={}){let event={target:this,button:0,clientX:0,clientY:0,preventDefault(){this.prevented=true},stopPropagation(){},...extra};for(const f of this.listeners[n]||[])f(event);return event}
}
const tick=async()=>{for(let i=0;i<10;i++)await Promise.resolve();};
function fixture(overlayCommand){
 let now=0,id=0,clock=new Map(),calls=[],stateCb;
 const winEvents={};const body=new Element('body'),nodes=Object.fromEntries(['back','forward','address','addressForm','historyManagerOpen'].map(id=>[id,new Element(id)]));
 const document={body,activeElement:nodes.address,getElementById:id=>nodes[id],createElement:tag=>new Element(tag),addEventListener(){},removeEventListener(){}};
 const window={addEventListener(n,f){(winEvents[n]??=[]).push(f)},minternetToast(){},__TAURI__:{},minternet:{onState:cb=>{stateCb=cb;cb({activeId:1})},command:async(n,v)=>{
   calls.push([n,v]);if(n==='navigation-history-list')return [];
   if(n==='history-search')return [{url:'https://example.test/',title:'Example'}];
   if(n==='undo')return {undone:true};
   if(n==='address-suggestions-overlay'&&overlayCommand)return overlayCommand(v);
   return {ok:true};
 }}};
 if(overlayCommand){const create=document.createElement;document.createElement=tag=>{const el=create(tag);el.getBoundingClientRect=()=>({left:30,bottom:350,right:400,width:380});return el;};}
 const context={window,document,URL,innerWidth:900,localStorage:{getItem:()=>null},setTimeout:(f,d)=>{clock.set(++id,{f,at:now+d});return id;},clearTimeout:i=>clock.delete(i),setInterval(){}};
 const advance=ms=>{
  const stop=now+ms;
  while(true){const next=[...clock].sort((a,b)=>a[1].at-b[1].at)[0];if(!next||next[1].at>stop)break;now=next[1].at;clock.delete(next[0]);next[1].f();}
  now=stop;
 };
 const run=f=>vm.runInNewContext(read(f),context);
 return {body,nodes,document,window,calls,advance,run,tab:id=>stateCb({activeId:id}),windowBlur:()=>winEvents.blur.forEach(f=>f())};
}
test('Back hold offers Undo first even with no previous page; click remains Back only when available',async()=>{
 const h=fixture();h.run('ui/chrome-tools.js');h.run('ui/navigation-history-ui.js');
 h.nodes.back.dataset.navigationAvailable='false';
 h.nodes.back.fire('pointerdown');h.advance(249);assert.equal(h.body.querySelector('.navigation-history-popup'),null);
 h.advance(1);await tick();h.nodes.back.fire('pointerup');h.nodes.back.fire('click');
 const menu=h.body.querySelector('.navigation-history-list');
 assert.equal(menu.children[0].textContent,'Undo last change');assert.equal(h.calls.some(x=>x[0]==='back'),false);
 menu.children[0].fire('click');await tick();assert.equal(h.calls.filter(x=>x[0]==='undo').length,1);
 h.nodes.back.fire('click');assert.equal(h.calls.filter(x=>x[0]==='back').length,0);
 h.nodes.back.dataset.navigationAvailable='true';h.nodes.back.fire('click');assert.equal(h.calls.filter(x=>x[0]==='back').length,1);
 assert.doesNotMatch(read('ui/index.html'),/id="undo"/);
});
test('address history remains while hovered despite blur, cancels old deadline on reentry, and fades only after five uninterrupted seconds outside',async()=>{
 const h=fixture();h.run('ui/history-ui.js');
 h.nodes.address.fire('focus');h.nodes.addressForm.fire('pointerenter');
 h.nodes.address.value='exam';h.nodes.address.fire('input');await tick();
 const popup=h.body.querySelector('.address-suggestions');assert.ok(popup);assert.equal(h.calls.at(-1)[0],'address-suggestions-overlay');
 h.nodes.addressForm.fire('pointerleave');popup.fire('pointerenter');
 h.document.activeElement=null;h.nodes.address.fire('blur');h.windowBlur();h.advance(20000);assert.ok(h.body.querySelector('.address-suggestions'));
 popup.fire('pointerleave');h.advance(4999);assert.equal(popup.classList.contains('history-fading'),false);
 popup.fire('pointerenter');h.advance(20000);assert.ok(h.body.querySelector('.address-suggestions'));
 popup.fire('pointerleave');h.advance(5000);assert.equal(popup.classList.contains('history-fading'),true);
 popup.fire('pointerenter');h.advance(500);assert.equal(popup.classList.contains('history-fading'),false);assert.ok(h.body.querySelector('.address-suggestions'));
 popup.fire('pointerleave');h.advance(5000+150);assert.equal(h.body.querySelector('.address-suggestions'),null);
 assert.deepEqual(h.calls.filter(x=>x[0]==='address-suggestions-overlay'),[['address-suggestions-overlay',64],['address-suggestions-overlay',0]]);
});
test('tab switch removes stale prior-tab history immediately, independent of delayed hover dismissal',async()=>{
 const h=fixture();h.run('ui/history-ui.js');
 h.nodes.address.fire('focus');h.nodes.addressForm.fire('pointerenter');h.nodes.address.value='exam';h.nodes.address.fire('input');await tick();
 assert.ok(h.body.querySelector('.address-suggestions'));h.tab(2);assert.equal(h.body.querySelector('.address-suggestions'),null);
});

test('delayed native open cannot overwrite a newer close or keep a stale site overlay',async()=>{
 let physicalHeight=0;const pending=[];
 const h=fixture(height=>new Promise(resolve=>pending.push(()=>{physicalHeight=height;resolve({ok:true});})));
 h.run('ui/history-ui.js');h.nodes.address.fire('focus');h.nodes.addressForm.fire('pointerenter');
 h.nodes.address.value='exam';h.nodes.address.fire('input');await tick();
 assert.equal(pending.length,1);assert.ok(h.body.querySelector('.address-suggestions'));
 h.tab(2);assert.equal(h.body.querySelector('.address-suggestions'),null);
 // Delay the original open beyond a newer close, as unsequenced async
 // native IPC may complete on different worker threads. The renderer
 // should serialize these transactions rather than applying stale heights.
 if(pending.length===2){pending.pop()();await tick();}
 pending.shift()();await tick();
 while(pending.length){pending.shift()();await tick();}
 assert.equal(physicalHeight,0,'late native open left chrome covering the site');
});
