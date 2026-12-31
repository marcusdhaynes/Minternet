'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const vm=require('node:vm');
const fs=require('node:fs');
const path=require('node:path');
const bridge=fs.readFileSync(path.join(__dirname,'../ui/native-bridge.js'),'utf8');

test('one native new-tab event creates exactly one tab despite many state subscribers',async()=>{
  const handlers=new Map();
  const invocations=[];
  const tauri={
    event:{listen:async (key,callback)=>{
      handlers.set(key,[...(handlers.get(key)||[]),callback]);
      return ()=>{};
    }},
    core:{invoke:async(name,args)=>{
      invocations.push({name,args});
      return name==='browser_snapshot'?{tabs:[],activeId:null}:{ok:true};
    }}
  };
  const window={__TAURI__:tauri};
  vm.runInNewContext(bridge,{window,document:{documentElement:{classList:{toggle(){}}}}});
  window.minternet.onState(()=>{});
  window.minternet.onState(()=>{});
  window.minternet.onState(()=>{});
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(handlers.get('minternet:open-tab').length,1);
  handlers.get('minternet:open-tab')[0]({payload:'https://example.com/login'});
  await Promise.resolve();
  assert.equal(invocations.filter(x=>x.args?.name==='new-background-url').length,1);
});

test('links opened from a private tab stay private in the background',async()=>{
  let listener;const commands=[];
  const window={__TAURI__:{
    event:{listen:async(name,callback)=>{if(name==='minternet:open-tab')listener=callback;return ()=>{};}},
    core:{invoke:async(name,args)=>{
      if(name==='browser_action')commands.push(args);
      return {tabs:[],activeId:null};
    }}
  }};
  vm.runInNewContext(bridge,{window,document:{documentElement:{classList:{toggle(){}}}}});
  await Promise.resolve();await Promise.resolve();
  listener({payload:{url:'https://example.com/',private:true}});
  await Promise.resolve();
  assert.equal(commands[0].name,'new-private-background-url');
  listener({payload:{url:'https://example.org/',private:false}});
  await new Promise(setImmediate);
  assert.equal(commands[1].name,'new-background-url');
});

test('ordinary UI undo and group changes are acknowledged before later tab changes and Undo status',async()=>{
  const order=[];let releaseFirst;
  const first=new Promise(resolve=>{releaseFirst=resolve;});
  const window={__TAURI__:{event:{listen:async()=>()=>{}},core:{invoke:async(_name,args)=>{
    order.push(args.name);
    if(args.name==='undo-ui-checkpoint')await first;
    return {ok:true};
  }}}};
  vm.runInNewContext(bridge,{window,document:{documentElement:{classList:{toggle(){}}}}});
  const undo=window.minternet.command('undo-ui-checkpoint',{kind:'bookmarks'});
  const group=window.minternet.command('group-session-checkpoint',{version:3});
  const close=window.minternet.command('close',1);
  const status=window.minternet.command('undo-status');
  await Promise.resolve();
  assert.deepEqual(order,['undo-ui-checkpoint']);
  releaseFirst();
  await Promise.all([undo,group,close,status]);
  assert.deepEqual(order,['undo-ui-checkpoint','group-session-checkpoint','close','undo-status']);
});

test('unacknowledged group journal never prevents deliberate ordinary close; quit, update and Undo stay strict',async()=>{
  const invoked=[],timeouts=[];
  const window={minternetGroups:{flushGroupCheckpoint:async timeout=>{timeouts.push(timeout);return false;}},
    __TAURI__:{event:{listen:async()=>()=>{}},core:{invoke:async(_name,args)=>{invoked.push(args.name);return {ok:true};}}}};
  vm.runInNewContext(bridge,{window,document:{documentElement:{classList:{toggle(){}}}}});
  assert.equal((await window.minternet.command('close',7)).ok,true);
  assert.equal((await window.minternet.command('navigate','https://example.invalid/')).ok,true);
  for(const name of ['quit','update-install','undo','undo-status'])assert.match((await window.minternet.command(name)).message,/Tab groups could not be saved/);
  assert.deepEqual(invoked,['close','navigate']);
  assert.deepEqual(timeouts,[350,350,2000,2000,2000,2000]);
});
