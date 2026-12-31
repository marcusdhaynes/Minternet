'use strict';
const {test}=require('node:test');const assert=require('node:assert/strict');
const {mountMuseSetup}=require('./setup-panel.cjs');
function dom(){const root={children:[],append(...e){this.children.push(...e)}};const document={createElement(tag){return {tag,textContent:'',handlers:{},setAttribute(){},addEventListener(n,f){this.handlers[n]=f;},remove(){root.children=root.children.filter(e=>e!==this)}}}};return{root,document};}
test('UI requires user gesture; no setup shell commands or advanced inputs',async()=>{
 const {root,document}=dom(),calls=[];let state={state:'unpaired',copyAvailable:false};
 const setup={status:()=>state,start:async(e,p)=>{calls.push(['start',p]);state={state:'linking',copyAvailable:true}},openProvider:async()=>calls.push(['open']),copyKey:async()=>{calls.push(['copy']);state.copyAvailable=false},finish:async()=>{calls.push(['verify']);state={state:'paired'}},disconnect:async()=>{calls.push(['disconnect']);state={state:'unpaired'}}};
 const ui=mountMuseSetup({root,document,setup,authenticateOwner:async()=> 'verified proof'});
 const button=text=>root.children.find(n=>n.tag==='button'&&n.textContent===text);
 const click=async(text,trusted=true)=>{const b=button(text);assert(!b.hidden);await b.handlers.click({isTrusted:trusted});};
 assert.equal(button('Connect Muse').hidden,false);assert.equal(button('Open Muse').hidden,true);
 await click('Connect Muse',false);assert.deepEqual(calls,[]);
 await click('Connect Muse');await click('Copy connection key');await click('Confirm connection');
 assert.equal(button('Disconnect Muse').hidden,false);assert.equal(button('Connect Muse').hidden,true);
 await click('Disconnect Muse');assert.equal(button('Connect Muse').hidden,false);
 assert.deepEqual(calls,[['start','verified proof'],['open'],['copy'],['verify'],['disconnect']]);ui.dispose();assert.equal(root.children.length,0);
});
