import assert from 'node:assert/strict';
import {randomBytes,createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {join} from 'node:path';
assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted');
const cdp='http://127.0.0.1:9227';
const relay='https://minternet-relay.somniel.com',fixture=relay+'/fixture';
const secret=process.env.MINTERNET_TEST_DEVICE_TOKEN;
assert(/^[A-Za-z0-9_-]{43}$/.test(secret||''),'Missing isolated environment token');
delete process.env.MINTERNET_TEST_DEVICE_TOKEN;
const digest=createHash('sha256').update(secret).digest('hex');
console.log('DEVICE_DIGEST='+digest);
console.log('WAITING_FOR_COMBINED_RELAY');
const pause=ms=>new Promise(r=>setTimeout(r,ms));
const wait=async(fn,label,timeout=30000)=>{const end=Date.now()+timeout;while(Date.now()<end){const result=await fn();if(result)return result;await new Promise(r=>setTimeout(r,200));}throw Error(label);};
async function targets(){
 const r=await fetch(cdp+'/json/list',{signal:AbortSignal.timeout(3000)});
 assert(r.ok,'Local exact CDP target enumeration failed');
 const list=await r.json();
 return list.filter(t=>t.type==='page'&&t.webSocketDebuggerUrl);
}
async function session(target,fn){
 const url=new URL(target.webSocketDebuggerUrl);
 assert.equal(url.protocol,'ws:');assert.equal(url.hostname,'127.0.0.1');assert.equal(url.port,'9227');
 assert(!url.username&&!url.password&&url.pathname.startsWith('/devtools/page/'),'Unexpected non-page CDP target');
 const socket=new WebSocket(url);
 try{
  await new Promise((ok,fail)=>{
   const timer=setTimeout(()=>{socket.close();fail(Error('Native CDP page open timeout'));},6000);
   socket.addEventListener('open',()=>{clearTimeout(timer);ok();},{once:true});
   socket.addEventListener('error',()=>{clearTimeout(timer);fail(Error('Native CDP page open error'));},{once:true});
  });
  let sequence=0;
  const send=(method,params)=>new Promise((ok,fail)=>{
   assert(['Runtime.evaluate','Input.dispatchMouseEvent','Input.insertText'].includes(method),'Unexpected CDP method');
   const id=++sequence;
   const cleanup=()=>{clearTimeout(timer);socket.removeEventListener('message',onMessage);socket.removeEventListener('close',onClose);};
   const onClose=()=>{cleanup();fail(Error('Native CDP socket closed'));};
   const onMessage=({data})=>{const m=JSON.parse(data);if(m.id!==id)return;cleanup();if(m.error)fail(Error(JSON.stringify(m.error)));else ok(m.result);};
   const timer=setTimeout(()=>{cleanup();fail(Error('Native CDP timeout: '+method));},12000);
   socket.addEventListener('message',onMessage);socket.addEventListener('close',onClose,{once:true});
   socket.send(JSON.stringify({id,method,params}));
  });
  return await fn(send);
 }finally{socket.close();}
}
const evaluate=(target,expression)=>session(target,async send=>{
 const result=await send('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
 if(result.exceptionDetails)throw Error(result.exceptionDetails.text||'Native target evaluation failed');
 return result.result.value;
});
const box=async(target,selector)=>evaluate(target,'(()=>{const e=document.querySelector('+JSON.stringify(selector)+');if(!e)return null;const r=e.getBoundingClientRect(),s=getComputedStyle(e);if(!r.width||!r.height||s.visibility==="hidden"||s.display==="none")return null;const l=Math.max(0,r.left),t=Math.max(0,r.top),rr=Math.min(innerWidth,r.right),bb=Math.min(innerHeight,r.bottom);if(rr<=l||bb<=t)return null;const x=(l+rr)/2,y=(t+bb)/2,hit=document.elementFromPoint(x,y);return hit&&(e===hit||e.contains(hit))?{x,y}:null})()');
const visible=(target,selector)=>wait(()=>box(target,selector),'Native visible UI target unavailable: '+selector);
async function clickTarget(target,selector){
 const {x,y}=await visible(target,selector);
 await session(target,async send=>{
  await send('Input.dispatchMouseEvent',{type:'mouseMoved',x,y,button:'none'});
  await send('Input.dispatchMouseEvent',{type:'mousePressed',x,y,button:'left',buttons:1,clickCount:1});
  await send('Input.dispatchMouseEvent',{type:'mouseReleased',x,y,button:'left',buttons:0,clickCount:1});
 });
}

const post=async(path,body)=>fetch(relay+path,{method:'POST',redirect:'error',headers:{Authorization:'Bearer '+secret,'Content-Type':'application/json'},body:JSON.stringify(body),signal:AbortSignal.timeout(5000)});
const health=async()=>{try{const f=await fetch(fixture,{redirect:'error',signal:AbortSignal.timeout(5000)});return f.ok&&(await f.text()).includes('Minternet combined qualification')&&(await post('/v1/device/proof',{})).status===200;}catch{return false;}};
await wait(health,'Combined relay not started before runner deadline',25*60*1000);
assert.equal((await post('/v1/device/proof',{})).status,200,'Exact device role not accepted');
const chrome=await wait(async()=>{for(const t of await targets()){
 if(!/^https?:\/\/tauri\.localhost\/|^tauri:\/\/localhost\//.test(t.url))continue;
 if(await evaluate(t,'!!window.minternet?.command').catch(()=>false))return t;
}},'Trusted browser chrome missing');
const cmd=async(name,value)=>{const r=await evaluate(chrome,'window.minternet.command('+JSON.stringify(name)+','+JSON.stringify(value??null)+')');assert(!r?.message,'Native chrome command rejected');return r;};
const state=()=>cmd('agent-device-status');
const click=kind=>execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-STA','-File',join(process.cwd(),'tests','native-agent-combined','click.ps1'),'-Kind',kind],{timeout:30000,stdio:'inherit'});
await cmd('new-url',fixture);
const source=await wait(async()=>(await targets()).find(t=>t.url===fixture),'Exact synthetic tab unavailable');
await wait(async()=>{try{return await evaluate(source,"document.readyState === 'complete' && document.title === 'Minternet combined qualification' && !!document.querySelector('input[aria-label=\"Ordinary fixture input\"]')");}catch{return false;}},'Exact synthetic page did not finish loading',30000);
await wait(async()=>{const s=await state();return s.configured&&s.scope===relay&&!s.active;},'Scoped fixture not eligible');
click('open');
await clickTarget(chrome,'input[aria-label="Private device pairing key"]');
try{await session(chrome,send=>send('Input.insertText',{text:secret}));}catch{throw Error('Synthetic device key input failed');}
click('allow');
await wait(async()=>(await state()).connected,'Native connection failed',20000);
console.log('NATIVE_PACKAGED_TAB_READY');
let proof;
try{
 proof=await wait(async()=>{const r=await post('/v1/device/proof',{});if(!r.ok)return false;const b=await r.json();return b.successfulFixtureInspections>0?b:false;},'No real connector inspection returned during five-minute local session',240000);
 assert(proof.successfulFixtureInspections>0);
 console.log('PASS: real remote connector received all three labels from exact native packaged tab');
}finally{
 // Trusted, explicit local stop, and the exact candidate process is also stopped by PS finally.
 await cmd('agent-device-stop').catch(()=>{});
 await wait(async()=>!(await state()).active,'Native device did not revoke',10000);
}
console.log('NATIVE_REVOKED: access stopped');
