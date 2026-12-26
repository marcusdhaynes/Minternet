'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const path=require('node:path');
const source=fs.readFileSync(path.join(__dirname,'../ui/chatgpt-autosend.js'),'utf8');

function simulate({prompt='Explain stars',temporary=false,body='',host='chatgpt.com',prefilled=true,otherDraft='' }={}){
  let sends=0,filled=0,clock=0,tick=()=>{};
  const listeners=new Map();
  const sendButton={disabled:false,getAttribute:()=>null,
    getBoundingClientRect:()=>({width:22,height:22}),click(){sends++;}};
  const form={querySelector:selector=>selector.includes('send-button')?sendButton:null,
    querySelectorAll:()=>[]};
  const editor={tagName:'TEXTAREA',value:prefilled?prompt:otherDraft,
    closest:()=>form,focus(){},getAttribute:()=>null,
    dispatchEvent(){filled++}};
  const document={
    body:{innerText:body},
    documentElement:{},
    querySelector:selector=>selector==='#prompt-textarea'?editor:null,
    querySelectorAll:()=>[],
    execCommand:()=>true,
    addEventListener:(name,cb)=>listeners.set(name,cb),
    removeEventListener:(name,cb)=>{if(listeners.get(name)===cb)listeners.delete(name)}
  };
  const context={document,location:{hostname:host,protocol:'https:'},
    window:{addEventListener(){},removeEventListener(){}},Date:{now:()=>clock},HTMLTextAreaElement:class {},Event,MutationObserver:class{observe(){}disconnect(){}},
    setInterval(cb){tick=cb;return 1;},clearInterval(){}};
  context.minternetChatRequest={text:prompt,temporary};
  vm.runInNewContext(source,context);
  return {get sends(){return sends},get filled(){return filled},editor,window:context.window,
    advance:(ms)=>{clock+=ms;tick()},event:(name,isTrusted=true)=>listeners.get(name)?.({isTrusted,target:editor})};
}
test('ChatGPT normal prompts are sent once from composer, not search',()=>{
  const h=simulate();
  assert.equal(h.sends,1);
  assert.equal(h.window.__minternetChatSent,'submitted');
});
test('Temporary prompts fail closed until page confirms Temporary Chat',()=>{
  const normal=simulate({temporary:true,body:'New chat'});
  assert.equal(normal.sends,0);
  const safe=simulate({temporary:true,body:"Temporary chat. This chat won't appear in history."});
  assert.equal(safe.sends,1);
});
test('Untrusted hosts and different in-progress drafts are never submitted',()=>{
  assert.equal(simulate({host:'example.org'}).sends,0);
  assert.equal(simulate({prefilled:false,otherDraft:'My existing draft'}).sends,0);
});


test('manual composer input cancels a pending address-bar prompt before it can insert text',()=>{
  const h=simulate({prefilled:false});
  h.event('beforeinput');
  h.editor.value='A draft with a character inserted in the middle';
  h.advance(3000);
  assert.equal(h.editor.value,'A draft with a character inserted in the middle');
  // The user is allowed to delete the draft without an old query coming back.
  h.editor.value='';
  h.advance(3000);
  assert.equal(h.editor.value,'');
  assert.equal(h.sends,0);
  assert.equal(h.filled,0);
  assert.equal(h.window.__minternetChatSent,'user-editing');
});
test('a different existing draft permanently cancels a pending address-bar prompt',()=>{
  const h=simulate({prefilled:false,otherDraft:'my draft'});
  h.editor.value='';
  h.advance(3000);
  assert.equal(h.sends,0);
  assert.equal(h.filled,0);
});
test('delayed intentional address-bar prompts still fill and send once without user input',()=>{
  const h=simulate({prefilled:false});
  h.event('input',false);
  h.advance(3000);
  h.advance(3000);
  assert.equal(h.editor.value,'Explain stars');
  assert.equal(h.filled,1);
  assert.equal(h.sends,1);
});
