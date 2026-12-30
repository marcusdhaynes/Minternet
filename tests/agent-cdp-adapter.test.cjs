'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {AgentCdpAdapter}=require('../src/core/agent-cdp-adapter.cjs');
const target={id:'one',controller:'view',generation:1,mode:'normal',origin:'https://example.com'};
const ax=(id,role,name,value)=>({backendDOMNodeId:id,role:{value:role},name:{value:name},value:{value}});
function fixture(){
 let t={...target},hit=1,attrs=['type','text'],commands=[];
 const adapter=new AgentCdpAdapter({currentTarget:async()=>t,callForTarget:async(_,method,params)=>{
  commands.push({method,params});
  switch(method){
   case 'Accessibility.getFullAXTree':return {nodes:[ax(1,'button','Apply','private-value'),ax(2,'textbox','Password','SENSITIVE'),ax(3,'textbox','Ordinary text','PRIVATE')]};
   case 'DOM.describeNode':return {node:{backendNodeId:params.backendNodeId,nodeName:params.backendNodeId===3?'INPUT':'BUTTON',attributes:attrs}};
   case 'DOM.getBoxModel':return {model:{content:[1,1,11,1,11,11,1,11]}};
   case 'Page.getLayoutMetrics':return {cssVisualViewport:{clientWidth:100,clientHeight:100}};
   case 'DOM.getNodeForLocation':return {backendNodeId:hit};
   default:return {};
  }
 }});
 return {adapter,commands,change(v){t={...t,...v}},hit(v){hit=v},attrs(v){attrs=v}};
}
test('AX redacts values and sensitive names',async()=>{
 const f=fixture(),result=await f.adapter.execute(target,{op:'inspect'});
 assert.deepEqual(result.elements.map(e=>e.id),[1,3]);assert(!JSON.stringify(result).includes('private-value'));assert(!JSON.stringify(result).includes('PRIVATE'));
});
test('native CDP click only at matching visible node',async()=>{
 const f=fixture();await f.adapter.execute(target,{op:'inspect'});f.hit(999);
 await assert.rejects(f.adapter.execute(target,{op:'click',element:1}),/no longer owns/);
 assert(!f.commands.some(x=>x.method==='Input.dispatchMouseEvent'));
});
test('rejects password fields even if AX label looks ordinary',async()=>{
 const f=fixture();await f.adapter.execute(target,{op:'inspect'});f.attrs(['type','password']);
 await assert.rejects(f.adapter.execute(target,{op:'type',element:3,text:'test'}),/not eligible/);
 assert(!f.commands.some(x=>x.method==='Input.insertText'));
});
test('native mode change blocks individual dispatch',async()=>{
 const f=fixture();await f.adapter.execute(target,{op:'inspect'});f.change({mode:'private'});
 await assert.rejects(f.adapter.execute(target,{op:'click',element:1}),/Document changed/);
});
test('trusted input and visible matching click use only fixed CDP calls',async()=>{
 const f=fixture();await f.adapter.execute(target,{op:'inspect'});
 await f.adapter.execute(target,{op:'type',element:3,text:'test'});
 await f.adapter.execute(target,{op:'inspect'});await f.adapter.execute(target,{op:'click',element:1});
 const input=f.commands.filter(c=>c.method==='Input.insertText');assert.equal(input.length,1);assert.equal(input[0].params.text,'test');
 assert.deepEqual(f.commands.filter(c=>c.method==='Input.dispatchMouseEvent').map(c=>c.params.type),['mousePressed','mouseReleased']);
 assert(!f.commands.some(c=>c.method==='Runtime.evaluate'));
});
