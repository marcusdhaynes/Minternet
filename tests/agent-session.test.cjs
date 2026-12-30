'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {AgentSession,parseOperation}=require('../src/core/agent-session.cjs');
const normal=()=>({id:'ordinary-tab',controller:'native-controller',generation:1,origin:'https://fixture.example',mode:'normal',locked:false,loading:false});
function fixture(){
 let t=normal(),now=0,log=[];
 const a=new AgentSession({currentTarget:async()=>({...t}),execute:async(target,op)=>{
  log.push({target,op});
  return op.op==='inspect'?{elements:[{id:1,safe:true},{id:2,safe:false}]}:{ok:true};
 }},()=>now);
 return {a,log,get target(){return t},change(v){t={...t,...v}},time(v){now=v}};
}
test('read defaults to scoped inspection only',async()=>{
 const f=fixture(),id=f.a.grant(f.target);
 assert.equal((await f.a.execute(id,{op:'inspect'})).elements.length,2);
 await assert.rejects(f.a.execute(id,{op:'scroll',deltaY:100}),/not granted/);
 await assert.rejects(f.a.execute(id,{op:'click',element:1}),/approval/);
});
test('trusted exact one-time action approval',async()=>{
 const f=fixture(),id=f.a.grant(f.target,'interact');
 await f.a.execute(id,{op:'inspect'});
 const op={op:'type',element:1,text:'synthetic test'};
 const approval=f.a.approve(id,f.target,op);
 assert.deepEqual(await f.a.execute(id,op,approval),{ok:true});
 await assert.rejects(f.a.execute(id,op,approval),/approval/);
});
test('approval cannot be reused for changed operation',async()=>{
 const f=fixture(),id=f.a.grant(f.target,'interact');
 await f.a.execute(id,{op:'inspect'});
 const approval=f.a.approve(id,f.target,{op:'click',element:1});
 await assert.rejects(f.a.execute(id,{op:'type',element:1,text:'changed'},approval),/approval/);
 assert.equal(f.log.length,1);
});
test('sensitive or unseen node cannot be approved',async()=>{
 const f=fixture(),id=f.a.grant(f.target,'interact');
 await f.a.execute(id,{op:'inspect'});
 assert.throws(()=>f.a.approve(id,f.target,{op:'click',element:2}),/not eligible/);
 assert.throws(()=>f.a.approve(id,f.target,{op:'click',element:99}),/not eligible/);
});
for(const change of [{mode:'private'},{mode:'tor'},{mode:'secret'},{id:'another-tab'},{generation:2},{controller:'new-controller'},{origin:'https://different.example'},{loading:true}]){
 test('revokes on '+JSON.stringify(change),async()=>{
  const f=fixture(),id=f.a.grant(f.target,'interact');f.change(change);
  await assert.rejects(f.a.execute(id,{op:'inspect'}),/sharing ended/);
  assert.equal(f.log.length,0);
 });
}
test('expiration and owner revocation',async()=>{
 const f=fixture();let id=f.a.grant(f.target);f.time(300000);
 await assert.rejects(f.a.execute(id,{op:'inspect'}),/sharing ended/);
 id=f.a.grant(f.target);f.a.revoke();
 await assert.rejects(f.a.execute(id,{op:'inspect'}),/No active/);
});
test('approval expires within 15 seconds',async()=>{
 const f=fixture(),id=f.a.grant(f.target,'interact');
 await f.a.execute(id,{op:'inspect'});const op={op:'click',element:1},approval=f.a.approve(id,f.target,op);
 f.time(15000);await assert.rejects(f.a.execute(id,op,approval),/approval/);
});
test('untrusted requests cannot supply eval, CDP methods, or foreign tab IDs',()=>{
 for(const input of [{op:'Runtime.evaluate',expression:'1'},{op:'inspect',tabId:'other'},{op:'click',element:1,script:'evil'}, {op:'__proto__'}, {op:'type',element:1,text:'a\u0000b'},{op:'scroll',deltaY:50000}])assert.throws(()=>parseOperation(input));
});
test('internal and private pages cannot be granted',()=>{
 const f=fixture();for(const x of [{mode:'private'},{mode:'tor'},{mode:'secret'},{origin:'https://tauri.localhost'},{origin:'https://a.onion'},{origin:'file:///'},{locked:true}])assert.throws(()=>f.a.grant({...f.target,...x}));
});
