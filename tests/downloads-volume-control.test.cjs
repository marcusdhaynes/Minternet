'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
class Element{
  constructor(tag='div'){this.tagName=tag.toUpperCase();this.listeners={};this.children=[];this.parentNode=null;this.dataset={};this.style={};this.className='';this.attributes={};this.classList={toggle(){}};}
  setAttribute(k,v){this.attributes[k]=v;}
  addEventListener(k,fn){(this.listeners[k]??=[]).push(fn);}
  removeEventListener(){}
  append(...nodes){for(const n of nodes){n.parentNode=this;this.children.push(n);}}
  remove(){if(this.parentNode){this.parentNode.children=this.parentNode.children.filter(n=>n!==this);this.parentNode=null;}}
  replaceChildren(...nodes){for(const n of this.children)n.parentNode=null;this.children=[];this.append(...nodes);}
  contains(n){for(;n;n=n.parentNode)if(n===this)return true;return false;}
  closest(tag){for(let n=this;n;n=n.parentNode)if(n.tagName.toLowerCase()===tag)return n;return null;}
  querySelector(selector){const cls=selector.slice(1);return this.children.find(n=>n.className.split(' ').includes(cls))||this.children.map(n=>n.querySelector(selector)).find(Boolean)||null;}
  setPointerCapture(id){this.capture=id;}
  releasePointerCapture(id){assert.equal(this.capture,id);this.capture=null;}
  getBoundingClientRect(){return {right:600,left:100,top:0,bottom:25,width:400,height:350};}
  focus(){}
  fire(kind,extra={}){const event={target:this,button:0,pointerId:9,buttons:1,clientX:18,clientY:18,preventDefault(){this.prevented=true;},...extra};for(const fn of this.listeners[kind]||[])fn(event);return event;}
}
const tick=async()=>{for(let i=0;i<20;i++)await Promise.resolve();};
function downloadsHarness(){
  const button=new Element('button'),badge=new Element('span'),body=new Element('body'),events={},calls=[],timers=new Map();let timer=0,dragDone;
  const window={minternetToast(){},__TAURI__:{event:{listen:async(name,cb)=>{events[name]=cb;}}},addEventListener(){},minternet:{command:async(name,id)=>{
    calls.push([name,id]);if(name==='downloads-list')return [{id:17,name:'synthetic.txt',status:'completed',unread:true},{id:18,name:'partial.txt',status:'downloading'}];
    if(name==='downloads-drag')return new Promise(resolve=>{dragDone=resolve;});
    return {ok:true};
  }}};
  const document={body,createElement:t=>new Element(t),getElementById:id=>id==='downloadsButton'?button:badge,addEventListener(){},removeEventListener(){}};
  vm.runInNewContext(read('ui/downloads-ui.js'),{window,document,innerWidth:1000,innerHeight:700,setInterval(){},setTimeout:fn=>{timers.set(++timer,fn);return timer;},clearTimeout:id=>timers.delete(id),Math,Number,String,Array});
  const flushTimers=()=>{for(const [id,fn] of [...timers]){timers.delete(id);fn();}};
  return {button,body,calls,events,flushTimers,resolveDrag:()=>dragDone?.({ok:true})};
}
test('actual download chrome preserves completed row until click and routes native ID once',async()=>{
  const h=downloadsHarness();await tick();h.button.fire('click');await tick();
  const popup=h.body.querySelector('.downloads-popup'),list=popup.querySelector('.downloads-entries'),row=list.children[0],name=row.querySelector('.downloads-entry-details').children[0];
  row.fire('pointerdown',{target:name});
  assert.equal(row.capture,9);
  h.events['minternet:downloads']({payload:[{id:17,name:'synthetic.txt',status:'completed'},{id:18,name:'partial.txt',status:'downloading'}]});
  await tick();
  assert.equal(list.children[0],row,'polling replaced active row');
  row.fire('pointerup',{target:name});
  assert.equal(list.children[0],row,'pointerup removed target before click');
  row.fire('click',{target:name});
  await tick();
  assert.deepEqual(h.calls.filter(x=>x[0]==='downloads-open'),[['downloads-open',17]]);
  h.flushTimers();
  const refreshed=list.children[0],pending=list.children[1];
  refreshed.querySelector('.downloads-entry-details').children[0].fire('keydown',{key:'Enter'});
  pending.fire('click');
  await tick();
  assert.deepEqual(h.calls.filter(x=>x[0]==='downloads-open'),[['downloads-open',17],['downloads-open',17]]);
});
test('drag threshold sends completed native file ID, closes covering overlay and cannot open after drag',async()=>{
  const h=downloadsHarness();await tick();h.button.fire('click');await tick();
  const row=h.body.querySelector('.downloads-entries').children[0],name=row.querySelector('.downloads-entry-details').children[0];
  row.fire('pointerdown',{target:name});
  row.fire('pointermove',{clientX:21,clientY:18});
  assert.equal(h.calls.filter(x=>x[0]==='downloads-drag').length,0);
  row.fire('pointermove',{clientX:500,clientY:400});
  row.fire('pointerup');
  row.fire('click',{target:name});
  await tick();
  assert.equal(row.capture,null);
  assert.deepEqual(h.calls.filter(x=>x[0]==='downloads-drag'),[['downloads-drag',17]]);
  assert.equal(h.calls.filter(x=>x[0]==='downloads-open').length,0);
  assert.equal(h.body.querySelector('.downloads-popup'),null);
  h.resolveDrag();await tick();h.flushTimers();
});
test('ineligible cross-origin audio is attenuated without graph, remembers the site volume and restores at unity',()=>{
  const handlers={},media={volume:.8,readyState:1,crossOrigin:null,mediaKeys:null,currentSrc:'https://other.test/audio.ogg'};
  let calls=0;
  const window={AudioContext:function(){return {state:'running',createMediaElementSource(){calls++;throw Error('must not route unsafe CORS media');}};}};
  const document={documentElement:{},querySelectorAll:()=>[media],addEventListener:(k,fn)=>{handlers[k]=fn;}};
  vm.runInNewContext(read('ui/audio-gain.js'),{window,document,location:{href:'https://example.test/',origin:'https://example.test'},MutationObserver:function(){this.observe=()=>{};},requestAnimationFrame:fn=>fn(),URL,Number,Math,Promise});
  const gain=window.__minternetAudioGain;
  gain.setLevel(.5);assert.equal(media.volume,.4);
  media.volume=.6;handlers.volumechange({target:media});assert.equal(media.volume,.3);
  gain.setLevel(0);assert.equal(media.volume,0);
  gain.setLevel(1);assert.equal(media.volume,.6);
  gain.setLevel(6);assert.equal(media.volume,.6);
  assert.equal(calls,0);
});
test('trusted in-page gesture retries a pre-gesture pending AudioContext resume',()=>{
  const handlers={},media={currentSrc:'https://example.test/a.wav',volume:1,readyState:1,crossOrigin:null,mediaKeys:null};
  let resumes=0;
  const ctx={state:'suspended',resume(){resumes++;return new Promise(()=>{});}};
  const window={AudioContext:function(){return ctx;}};
  const document={documentElement:{},querySelectorAll:()=>[media],addEventListener:(k,fn)=>{handlers[k]=fn;}};
  vm.runInNewContext(read('ui/audio-gain.js'),{window,document,location:{href:'https://example.test/',origin:'https://example.test'},MutationObserver:function(){this.observe=()=>{};},requestAnimationFrame:fn=>fn(),URL,Number,Math,Promise});
  window.__minternetAudioGain.setLevel(2);
  assert.equal(resumes,1);
  handlers.pointerdown({type:'pointerdown',isTrusted:true});
  assert.equal(resumes,2);
});
