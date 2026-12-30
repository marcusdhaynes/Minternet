'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const m=require('../ui/tab-group-model.js');
test('create, rename, color, membership, visibility, collapse',()=>{
  const s=m.blank(),g=m.create(s,{name:'Research',color:'teal'});
  assert.ok(g.id);
  assert.equal(m.assign(s,2,g.id),true);
  assert.equal(m.findTab(s,2).name,'Research');
  assert.equal(m.update(s,g.id,{visible:false}),true);
  assert.equal(m.isVisibleTab(s,2),false);
  assert.equal(m.visibleFallback(s,[{id:1},{id:2}],2),1);
  m.update(s,g.id,{visible:true,collapsed:true,name:'Work'});
  assert.equal(m.isVisibleTab(s,2),false);
  assert.equal(m.get(s,g.id).name,'Work');
});
test('save definitions without stale native tab IDs',()=>{
  const s=m.blank(),g=m.create(s,{name:'🛡 Privacy',color:'slate'});
  m.assign(s,1,g.id);
  const stored=m.serialize(s),restored=m.hydrate(stored);
  assert.equal(restored.groups.length,1);
  assert.equal(m.findTab(restored,1),undefined);
  assert.deepEqual(Object.keys(restored.assignments),[]);
  assert.equal(restored.groups[0].name,'🛡 Privacy');
});
test('delete group unassigns tabs but does not close native tabs',()=>{
  const s=m.blank(),g=m.create(s,{name:'Work'});
  m.assign(s,1,g.id);m.assign(s,2,g.id);
  assert.equal(m.remove(s,g.id),true);
  assert.equal(m.findTab(s,1),undefined);
  assert.equal(m.findTab(s,2),undefined);
  assert.equal(m.isVisibleTab(s,1),true);
});
test('prune disappeared tabs and reject malformed data',()=>{
 const s=m.hydrate({groups:[{id:'groupA',name:'hello',color:'unknown',visible:false},{id:'groupA',name:'duplicate'}]});
 assert.equal(s.groups.length,1);
 assert.equal(s.groups[0].color,'violet');
 assert.equal(m.assign(s,4,'missing'),false);
 assert.equal(m.assign(s,4,'groupA'),true);
 m.prune(s,[1,3]);
 assert.equal(m.findTab(s,4),undefined);
 assert.equal(m.hydrate('nonsense').groups.length,0);
});
test('invisible group does not remove ungrouped tabs',()=>{
 const s=m.blank(),g=m.create(s,{name:'A',color:'pink'});
 m.assign(s,2,g.id);m.update(s,g.id,{visible:false});
 assert.equal(m.visibleFallback(s,[{id:1},{id:2},{id:3}],2),1);
 assert.equal(m.isVisibleTab(s,3),true);
});

test('drag reorder adjacent tabs and across group boundaries without closing tabs',()=>{
 const s=m.blank(),grp=m.create(s,{name:'Work'});
 m.prune(s,[1,2,3,4]);
 m.assign(s,2,grp.id);m.assign(s,3,grp.id);
 assert.equal(m.moveRelative(s,4,2,false),true);
 m.assign(s,4,grp.id);
 assert.deepEqual(m.tabsIn(s,grp.id,[{id:1},{id:2},{id:3},{id:4}]).map(t=>t.id),[4,2,3]);
 assert.equal(m.moveRelative(s,2,1,true),true);
 m.assign(s,2,null);
 assert.deepEqual(m.sortedTabs(s,[{id:1},{id:2},{id:3},{id:4}]).map(t=>t.id),[1,2,4,3]);
 assert.equal(m.findTab(s,2),undefined);
 assert.equal(m.moveRelative(s,2,2),false);
});

test('pinned tab is preferred over hidden group and no fallback is a valid tabless state',()=>{
 const s=m.blank(),g=m.create(s,{name:'Archive'});
 m.assign(s,1,g.id);m.assign(s,2,g.id);
 m.update(s,g.id,{visible:false});
 assert.equal(m.visibleFallback(s,[{id:1},{id:2}],1),null);
 assert.equal(m.visibleFallback(s,[{id:1},{id:2},{id:3,pinned:true}],1),3);
});

test('Ctrl-clicked background tab inserts immediately right of opener, not the end',()=>{
 const s=m.blank();
 s.order=[3,1,5,2];
 assert.equal(m.insertAfter(s,7,1),true);
 assert.deepEqual(s.order,[3,1,7,5,2]);
 assert.equal(m.insertAfter(s,8,7),true);
 assert.deepEqual(s.order,[3,1,7,8,5,2]);
 assert.equal(m.insertAfter(s,9,12345),false);
});

test('group chips use one compact centered width on every viewport',()=>{
 const css=require('node:fs').readFileSync(require('node:path').join(__dirname,'../ui/styles.css'),'utf8');
 assert.match(css,/\.group-chip\s*\{[^}]*--group-chip-width:56px/);
 assert.match(css,/\.tabs \.group-chip\s*\{[^}]*--group-chip-width:56px;[^}]*flex:0 0 var\(--group-chip-width\);[^}]*min-width:var\(--group-chip-width\);[^}]*max-width:var\(--group-chip-width\);[^}]*justify-content:center;/);
 assert.match(css,/\.group-chip-label\s*\{[^}]*text-align:center;/);
 assert.match(css,/@media\(max-width:600px\)\{[^\n]*\.group-chip\{--group-chip-width:56px\}/);
 assert.doesNotMatch(css,/--group-chip-width:(?:94\.4|60)px/);
});

test('native resize keeps existing pages alive and coalesces redundant WebView updates',()=>{
 const native=require('node:fs').readFileSync(
   require('node:path').join(__dirname,'../native/desktop/src-tauri/src/main.rs'),'utf8');
 // Transient minimize/restore sizes must not be cached as a real viewport.
 assert.match(native,/if physical\.width < 64 \|\| physical\.height < 64/);
 assert.match(native,/invalidate_layout\(app\);\s*return;/);
 // Rapid resize events are coalesced, not one synchronous WebView2 resize per event.
 assert.match(native,/if self\.pending\{return false;\}/);
 assert.match(native,/Duration::from_millis\(16\)/);
 assert.match(native,/run_on_main_thread\(move\s*\|\|/);
 // Returning to the app forces repaint even if the window size is unchanged.
 assert.match(native,/tauri::WindowEvent::Focused\(true\)/);
 assert.match(native,/invalidate_layout\(&task\);\s*refresh_layout\(&task\);/);
});

test('dropping a tab into a collapsed group preserves the user-selected collapse state',()=>{
 const ui=require('node:fs').readFileSync(require('node:path').join(__dirname,'../ui/tab-group-ui.js'),'utf8');
 const assignBlock=ui.slice(ui.indexOf('function assign(tabId,groupId)'),ui.indexOf('function ungroup(tabId)'));
 assert.match(assignBlock,/model\.assignMany\(state,ids,groupId\)/);
 assert.doesNotMatch(assignBlock,/\.collapsed\s*=\s*false|\.visible\s*=\s*true/);
 assert.match(ui,/function dropIntoGroup\(event,gid\)/);
 assert.match(ui,/return assign\(id,gid\);/);
 assert.match(ui,/return assign\(id,targetGroup\?\.id\|\|null\);/);
 const opener=ui.slice(ui.indexOf('// Ctrl-click background pages'),ui.indexOf('model.prune(state,data.tabs.map'));
 assert.doesNotMatch(opener,/\.collapsed\s*=\s*false/);
 const s=m.blank(),g=m.create(s,{name:'Collapsed'});
 m.update(s,g.id,{visible:true,collapsed:true});
 m.assign(s,4,g.id);m.assign(s,5,g.id);
 assert.equal(m.get(s,g.id).collapsed,true);
 assert.equal(m.isVisibleTab(s,5),false);
});

test('a 2–4 pane supertab moves atomically into, between and out of groups',()=>{
 const state=m.blank(),alpha=m.create(state,{name:'One'}),beta=m.create(state,{name:'Two'});
 m.prune(state,[1,2,3,4,5,6,7]);
 const panes=[2,3,4];
 assert.equal(m.assignMany(state,panes,alpha.id),true);
 assert.deepEqual(panes.map(id=>m.findTab(state,id)?.id),[alpha.id,alpha.id,alpha.id]);
 assert.equal(m.moveBlockRelative(state,panes,7,true),true);
 assert.deepEqual(state.order,[1,5,6,7,2,3,4]);
 assert.equal(m.assignMany(state,panes,beta.id),true);
 assert.deepEqual(panes.map(id=>m.findTab(state,id)?.id),[beta.id,beta.id,beta.id]);
 assert.equal(m.moveBlockRelative(state,panes,1,false),true);
 assert.deepEqual(state.order,[2,3,4,1,5,6,7]);
 assert.equal(m.assignMany(state,panes,null),true);
 assert.deepEqual(panes.map(id=>m.findTab(state,id)),[undefined,undefined,undefined]);
});
test('invalid multi-pane assignments and reorders do not partially change state',()=>{
 const state=m.blank(),g=m.create(state,{name:'Safe'});
 m.prune(state,[1,2,3,4]);
 const before=JSON.stringify(state.order);
 assert.equal(m.assignMany(state,[1,2,2],g.id),false);
 assert.equal(m.assignMany(state,[1,2],'missing'),false);
 assert.equal(m.findTab(state,1),undefined);
 assert.equal(m.moveBlockRelative(state,[1,999],3),false);
 assert.equal(m.moveBlockRelative(state,[1,2],2),false);
 assert.equal(JSON.stringify(state.order),before);
});

test('tab insertion uses the same before/after decision for hover and release, including gaps',()=>{
 const fs=require('node:fs'),path=require('node:path');
 const ui=fs.readFileSync(path.join(__dirname,'../ui/tab-group-ui.js'),'utf8');
 const css=fs.readFileSync(path.join(__dirname,'../ui/styles.css'),'utf8');
 const tab=(id,left,right)=>({dataset:{tabId:String(id)},matches:()=>true,
   getBoundingClientRect:()=>({left,right,width:right-left,top:2,bottom:22})});
 const a=tab(1,0,40),b=tab(2,42,82);
 const strip={children:[a,b],getBoundingClientRect:()=>({top:0,bottom:22})};
 const hit=t=>({closest:s=>s==='#tabs'?strip:t});
 const source=ui.slice(ui.indexOf('  function insertionTarget('),ui.indexOf('  function showInsertionMarker('));
 const resolve=new Function('tabStrip',source+'return insertionTarget;')(strip);
 assert.deepEqual([resolve(hit(a),1,10).id,resolve(hit(a),1,10).after],[1,false]);
 assert.equal(resolve(hit(a),20,10).after,true);
 assert.deepEqual([resolve(hit(null),40,10).id,resolve(hit(null),40,10).after],[1,true]);
 assert.deepEqual([resolve(hit(null),41,10).id,resolve(hit(null),41,10).after],[2,false]);
 assert.equal(resolve(hit(null),90,10),null);
 assert.equal(resolve(hit(null),41,30),null);
 strip.children=[a,{matches:()=>false},b];
 assert.equal(resolve(hit(null),41,10),null);
 assert.match(ui,/const target=insertionTarget\(hit,x,y\)/);
 assert.match(ui,/const target=insertionTarget\(hit,event.clientX,event.clientY\)/);
 assert.match(ui,/dropNextTo\(event,target.id,target.after\)/);
 assert.match(ui,/insertionMarker\?\.remove\(\)/);
 assert.match(css,/\.tab-insertion-marker\s*\{[^}]*position:fixed;[^}]*pointer-events:none/);
});

test('stable group membership and visual order survive recreated native IDs, hidden and unloaded tabs',()=>{const s=m.blank(),g=m.create(s,{name:'Hidden',color:'teal'}),h=m.create(s,{name:'Open',color:'red'});m.update(s,g.id,{collapsed:true});const key=i=>i.toString(16).padStart(32,'0');const tabs=[{id:1,syncId:key(1),pinned:true},{id:2,syncId:key(2),suspended:true},{id:3,syncId:key(3)},{id:4,syncId:key(4),tor:true},{id:5,syncId:key(5),private:true},{id:6,syncId:key(6),secretTab:true}];m.assign(s,2,g.id);m.assign(s,3,h.id);m.assign(s,4,g.id);m.assign(s,5,h.id);m.assign(s,6,h.id);s.order=[3,4,2,1,5,6];const data=m.persistentSnapshot(s,tabs);assert.deepEqual(data.tabState.map(t=>t.syncId),[key(3),key(2),key(1)]);const next=m.hydrate(data),fresh=[{id:7,syncId:key(1),pinned:true},{id:8,syncId:key(2),suspended:true},{id:9,syncId:key(3)},{id:10,syncId:key(7)}];m.restorePersistent(next,fresh);assert.deepEqual(next.order,[9,8,7,10]);assert.equal(m.findTab(next,8).id,g.id);assert.equal(m.isVisibleTab(next,8),false);assert.equal(m.findTab(next,9).id,h.id);assert.equal(m.findTab(next,7),undefined);assert.equal(m.findTab(next,10),undefined);const closed=m.persistentSnapshot(next,fresh.filter(t=>t.id!==8));assert.ok(!closed.tabState.some(t=>t.syncId===key(2)));});
test('legacy positional groups never guess after excluded tab or count mismatch',()=>{const state=m.hydrate({groups:[{id:'old',name:'Old'}],slots:['old','old']});m.restorePersistent(state,[{id:19,syncId:'1'.repeat(32)}]);assert.equal(m.findTab(state,19),undefined);});


test('interrupted group commit reconciles newer primary membership with recovered secondary groups',()=>{
  const key=n=>n.toString(16).padStart(32,'0');
  const group=(id,collapsed=false)=>({id,name:id,color:'teal',visible:true,collapsed});
  const old={version:3,groups:[group('old'),group('other',true)],tabState:[{syncId:key(1),groupId:'old'},{syncId:key(2),groupId:'old'},{syncId:key(3),groupId:'other'}]};
  const pending={version:3,groups:[group('new',true)],tabState:[{syncId:key(1),groupId:'new'},{syncId:key(2),groupId:null}]};
  const state=m.hydrate(m.reconcilePending(old,pending));
  const fresh=[{id:21,syncId:key(1)},{id:22,syncId:key(2)},{id:23,syncId:key(3)}];
  m.restorePersistent(state,fresh);
  assert.equal(m.findTab(state,21).id,'new');
  assert.equal(m.isVisibleTab(state,21),false);
  assert.equal(m.findTab(state,22),undefined);
  assert.equal(m.findTab(state,23).id,'other');
  assert.equal(m.isVisibleTab(state,23),false);
  assert.equal(m.get(state,'old'),undefined);
});
test('legacy v2 positional migration preserves ordinary tabs, pins and collapsed/expanded groups',()=>{
  const state=m.hydrate({version:2,groups:[{id:'a',name:'A',collapsed:true},{id:'b',name:'B'}],slots:[null,'a','b','a'],visualOrder:[0,3,1,2]});
  const fresh=[{id:101,syncId:'1'.repeat(32),pinned:true},{id:102,syncId:'2'.repeat(32)},{id:103,syncId:'3'.repeat(32)},{id:104,syncId:'4'.repeat(32)}];
  assert.equal(m.restorePersistent(state,fresh),true);
  assert.deepEqual(state.order,[101,104,102,103]);
  assert.equal(m.findTab(state,101),undefined);
  assert.equal(m.findTab(state,102).id,'a');
  assert.equal(m.findTab(state,103).id,'b');
  assert.equal(m.isVisibleTab(state,104),false);
  assert.equal(m.persistentSnapshot(state,fresh).version,3);
});
test('native bridge rejects late older startup snapshots and subscribes before snapshot retrieval',async()=>{
 const vm=require('node:vm'),fs=require('node:fs'),path=require('node:path');
 let listener,resolveInitial;
 const initial=new Promise(resolve=>{resolveInitial=resolve;});
 const invoked=[];
 const window={__TAURI__:{event:{listen:async(name,cb)=>{if(name==='minternet:state')listener=cb;return ()=>{};}},core:{invoke:(name)=>{invoked.push(name);return initial;}}}};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../ui/native-bridge.js'),'utf8'),{window});
 const snapshots=[];
 window.minternet.onState(state=>snapshots.push(state.snapshotRevision));
 assert.equal(invoked.length,0);
 await Promise.resolve();
 listener({payload:{snapshotRevision:5,tabs:[1,2,3]}});
 resolveInitial({snapshotRevision:4,tabs:[1]});
 await Promise.resolve();await Promise.resolve();await Promise.resolve();
 listener({payload:{snapshotRevision:6,tabs:[1,2]}});
 listener({payload:{snapshotRevision:5,tabs:[1,2,3]}});
 assert.deepEqual(snapshots,[5,6]);
});

test('group UI replays an already delivered native snapshot after its deferred module registers',()=>{
 const fs=require('node:fs'),path=require('node:path');
 const ui=fs.readFileSync(path.join(__dirname,'../ui/tab-group-ui.js'),'utf8');
 assert.ok(ui.lastIndexOf('window.minternetRenderTabs?.();')>ui.lastIndexOf('window.minternetGroups={'));
 assert.match(ui,/restored suspended\/blank session may/);
});
