'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {ConnectorContract}=require('../src/core/agent-connector-contract.cjs');
const parse=r=>JSON.parse(r.content[0].text);
function fixture(){
 let now=0,actions=[],pending=[],canceled=[],revoked=false;
 const c=new ConnectorContract({execute:async op=>{actions.push(op);return op.op==='inspect'?{elements:[{id:1,role:'button',name:'Test',value:'synthetic-secret'}],raw:'synthetic private payload'}:{ok:true};},requestOwnerApproval:async(id,op)=>{pending.push({id,op});return true;},cancelOwnerRequest(id){canceled.push(id);},revoke(){revoked=true;}},()=>now);
 return {c,actions,pending,canceled,time(v){now=v;},get revoked(){return revoked;}};
}
test('advertises only scoped tools, no grant/revoke/approve or generic execution',()=>{
 const {c}=fixture();const names=c.listTools().map(t=>t.name);
 assert.equal(names.length,5);assert(!names.some(n=>/approve|grant|eval|shell|cookie|password|cdp/i.test(n)));
 assert(c.listTools().filter(x=>x.name.startsWith('request')).every(t=>t.annotations.destructiveHint===true));
});
test('read and scroll route only narrow operation',async()=>{
 const f=fixture();assert.deepEqual(parse(await f.c.call('inspect_shared_page',{})),{elements:[{id:1,role:'button',name:'Test'}]});
 await f.c.call('scroll_shared_page',{deltaY:300});
 assert.deepEqual(f.actions,[{op:'inspect'},{op:'scroll',deltaY:300}]);
});
test('click request never runs mutation or marks success before device',async()=>{
 const f=fixture(),r=parse(await f.c.call('request_page_click',{element:1}));
 assert.equal(r.status,'awaiting_owner');assert.equal(f.actions.length,0);
 assert.equal(f.pending[0].op.op,'click');
 assert.equal(parse(await f.c.call('check_page_request',{requestId:r.requestId})).status,'awaiting_owner');
 assert.equal(f.c.recordDeviceOutcome(r.requestId,'completed'),true);
 assert.equal(parse(await f.c.call('check_page_request',{requestId:r.requestId})).status,'completed');
 assert.equal(f.c.recordDeviceOutcome(r.requestId,'failed'),false);
});
test('provider cannot approve requests, set outcome, supply target or execute arbitrary code',async()=>{
 const f=fixture();
 for(const [name,args] of [['approve',{}],['recordDeviceOutcome',{}],['request_page_click',{element:1,tabId:2}],['inspect_shared_page',{cookie:true}],['request_page_text',{element:1,text:'a\u0000b'}],['scroll_shared_page',{deltaY:9999}],['Runtime.evaluate',{expression:'evil'}]]){
  assert.equal((await f.c.call(name,args)).isError,true);
 }
 assert.equal(f.actions.length,0);assert.equal(f.pending.length,0);
});
test('independent authenticated pairing has no request visibility',async()=>{
 const a=fixture(),b=fixture(),r=parse(await a.c.call('request_page_text',{element:5,text:'synthetic text'}));
 assert.equal((await b.c.call('check_page_request',{requestId:r.requestId})).isError,true);
 assert.equal(b.c.recordDeviceOutcome(r.requestId,'completed'),false);
});
test('expiration and revocation remove access and request outcome',async()=>{
 const f=fixture(),r=parse(await f.c.call('request_page_click',{element:1}));
 f.time(60000);assert.equal(f.c.recordDeviceOutcome(r.requestId,'completed'),false);assert.deepEqual(f.canceled,[r.requestId]);
 f.c.revoke();assert.equal(f.revoked,true);assert.deepEqual(f.c.listTools(),[]);
 assert.equal((await f.c.call('inspect_shared_page',{})).isError,true);
});
test('no private data returned from work finishing after revoke',async()=>{
 let finish;const device={execute:()=>new Promise(r=>finish=r),requestOwnerApproval:async()=>true,cancelOwnerRequest(){},revoke(){}};
 const c=new ConnectorContract(device);const call=c.call('inspect_shared_page',{});c.revoke();finish({content:'synthetic private payload'});
 const result=await call;assert(result.isError);assert(!JSON.stringify(result).includes('synthetic private payload'));
});

test('immediate device-confirmed outcome is not lost during handoff',async()=>{
 let c;const device={execute:async()=>({ok:true}),requestOwnerApproval:async(id)=>{assert.equal(c.recordDeviceOutcome(id,'completed'),true);return true;},cancelOwnerRequest(){},revoke(){}};
 c=new ConnectorContract(device);const result=parse(await c.call('request_page_click',{element:1}));assert.equal(result.status,'completed');
});
