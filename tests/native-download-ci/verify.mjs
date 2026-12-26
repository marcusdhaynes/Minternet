// Exact newly built Minternet executable + its actual WebView2 chrome.
// No mocked native bridge, manually inserted download row, or URL drag.
import assert from 'node:assert/strict';
import {readFileSync,existsSync,statSync,readdirSync} from 'node:fs';
import {join,resolve,basename} from 'node:path';
import {createHash} from 'node:crypto';
import {createServer} from 'node:https';
import {execFileSync} from 'node:child_process';
assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted');
const root=process.env.MINTERNET_TEST_ROOT,file=process.env.MINTERNET_TEST_FILE,hash=process.env.MINTERNET_TEST_FILE_SHA,cdp=process.env.MINTERNET_TEST_CDP;
assert(root&&file&&hash&&cdp);
const nonce=process.env.MINTERNET_TEST_PROOF_NONCE;
assert(/^[0-9a-f]{32}$/.test(nonce||''),'Missing exact test association nonce');
assert.equal(cdp,'http://127.0.0.1:9227');
assert(process.env.MINTERNET_FIXTURE_KEY&&process.env.MINTERNET_FIXTURE_CERT);
const filename=basename(file);
const bytes=Buffer.from('Minternet disposable CI native-download proof. No executable data.\n','utf8');
const digest=b=>createHash('sha256').update(b).digest('hex');
assert.equal(digest(bytes),hash);
const wait=async(fn,label,timeout=30000)=>{const end=Date.now()+timeout;while(Date.now()<end){const result=await fn();if(result)return result;await new Promise(r=>setTimeout(r,200));}throw Error(label);};
const readJSON=p=>{try{return JSON.parse(readFileSync(p,'utf8').replace(/^\uFEFF/,''));}catch(e){if(e instanceof SyntaxError||e.code==='ENOENT')return null;throw e;}};
const opened=()=>{try{return existsSync(join(root,'opened.jsonl'))?readFileSync(join(root,'opened.jsonl'),'utf8').replace(/^\uFEFF/,'').trim().split(/\r?\n/).filter(Boolean).map(x=>JSON.parse(x.replace(/^\uFEFF/,''))):[];}catch(e){if(e instanceof SyntaxError||e.code==='ENOENT')return [];throw e;}};
const same=(a,b)=>resolve(a).toLowerCase()===resolve(b).toLowerCase();
let server;
const hits={page:0,file:0,fileFinished:0,other:0};
const pause=ms=>new Promise(r=>setTimeout(r,ms));
// Connecting with Playwright 1.56.1 changes download behavior globally.
// Keep the browser's native download management intact: use only scoped
// page WebSocket Runtime.evaluate and trusted Input.dispatchMouseEvent.
// No Browser-domain commands, no manually inserted rows or DOM clicks.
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
   assert(['Runtime.evaluate','Input.dispatchMouseEvent'].includes(method),'Unexpected CDP method');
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
function fileSnapshot(){
 try{
  return readdirSync(join(root,'downloads')).slice(0,12).map(name=>{
   try{return {name,bytes:statSync(join(root,'downloads',name)).size};}catch{return {name,bytes:null};}
  });
 }catch{return [];}
}
try{
 server=createServer({key:readFileSync(process.env.MINTERNET_FIXTURE_KEY),cert:readFileSync(process.env.MINTERNET_FIXTURE_CERT)},(req,res)=>{
  if(req.url==='/file'&&req.method==='GET'){
    hits.file++;
    const disposition='attachment; filename="'+filename+'"';
    console.log('Synthetic GET /file hit '+hits.file+': MIME application/octet-stream, disposition '+disposition+', '+bytes.length+' bytes');
    res.writeHead(200,{'Content-Type':'application/octet-stream','Content-Disposition':disposition,'Content-Length':bytes.length,'Cache-Control':'no-store'});
    res.on('finish',()=>{hits.fileFinished++;console.log('Synthetic attachment response finished '+hits.fileFinished);});
    res.end(bytes);return;
  }
  if((req.url==='/'||req.url==='/?second=1')&&req.method==='GET'){
    hits.page++;console.log('Synthetic GET / visible fixture hit '+hits.page);
    res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
    res.end('<!doctype html><title>Local synthetic download</title><a id="get" href="/file">Download harmless CI fixture</a><script>window.fixtureTrustedClicks=[];document.getElementById("get").addEventListener("click",event=>window.fixtureTrustedClicks.push(event.isTrusted));</script>');return;
  }
  hits.other++;res.writeHead(404);res.end();
 });
 await new Promise((r,j)=>{server.once('error',j);server.listen(0,'127.0.0.1',r);});
 const chrome=await wait(async()=>{for(const t of await targets()){
  if(!/^https?:\/\/tauri\.localhost\/|^tauri:\/\/localhost\//.test(t.url))continue;
  if(await evaluate(t,'!!window.minternet?.command').catch(()=>false))return t;
 }},'Native trusted chrome missing');
 const cmd=async(name,value)=>{const r=await evaluate(chrome,'window.minternet.command('+JSON.stringify(name)+','+JSON.stringify(value??null)+')');assert(!r?.message,r?.message);return r;};
 const mode=await cmd('downloads-mode-set','automatic');
 const folder=await cmd('downloads-folder-set',join(root,'downloads'));
 assert.equal(mode.ok,true);assert.equal(mode.downloadMode,'automatic');
 assert.equal(folder.ok,true);assert.equal(folder.usingSystemDownloads,false);assert(same(folder.downloadFolder,join(root,'downloads')));
 console.log('Native download mode/folder acknowledged exact disposable directory');
 assert.equal((await cmd('downloads-list')).length,0,'runner profile contains previous download history');
 assert.equal(fileSnapshot().length,0,'disposable downloads directory not empty');
 const fixture='https://127.0.0.1:'+server.address().port+'/';
 await cmd('new-url',fixture);
 const source=await wait(async()=>(await targets()).find(t=>t.url===fixture),'Native site WebView2 missing exact loopback fixture');
 await clickTarget(source,'#get');
 let lastState='',lastLogged=0;
 const item=await wait(async()=>{
  const rows=await cmd('downloads-list'),files=fileSnapshot();
  assert(Array.isArray(rows),'Native downloads list is not an array');
  const state=JSON.stringify({hits,rows:rows.slice(0,8).map(({id,name,status,receivedBytes})=>({id,name,status,receivedBytes})),files});
  if(state!==lastState||Date.now()-lastLogged>=5000){console.log('Native download observation '+state);lastState=state;lastLogged=Date.now();}
  return rows.find(d=>d.name===filename&&d.status==='completed');
 },'Actual WebView2 download never completed (see bounded row/file/hit diagnostics)',60000);
 assert(hits.page>=1&&hits.file>=1&&hits.fileFinished>=1,'No complete genuine synthetic HTTP attachment response');
 assert.deepEqual(await evaluate(source,'window.fixtureTrustedClicks'),[true],'Synthetic link did not receive one trusted click');
 assert.equal(item.name,filename);
 assert.equal(item.receivedBytes,bytes.length);
 assert.equal(digest(readFileSync(file)),hash);
 assert.equal(opened().length,0,'download opened without a deliberate click');
 const button='#downloadsButton';
 const row='[data-download-id="'+item.id+'"] strong';
 // Chrome is a different native controller from the site. A CDP input
 // event can target its DOM without transferring actual Windows focus.
 // This popup closes on blur. Use real OS input on the exact UIA
 // names, and retain CDP only for read-only trusted chrome diagnostics.
 await evaluate(chrome, `(()=>{
  const log=[];window.__nativeDownloadProofEvents=log;
  // Observe the real UI-initiated command without dispatching it ourselves
  // or changing its arguments, result, rejection or permission checks.
  const commands=[];window.__nativeDownloadProofCommands=commands;
  const original=window.minternet.command;
  window.minternet.command=async function(name,value){
    const record=name==='downloads-open'?{name,value}:null;
    if(record)commands.push(record);
    try{
      const result=await original.apply(this,arguments);
      if(record)record.result={ok:result?.ok===true,message:result?.message||null};
      return result;
    }catch(error){
      if(record)record.result={ok:false,message:String(error?.message||error)};
      throw error;
    }
  };
  const record=(e)=>{const t=e.target instanceof Element?e.target.closest('#downloadsButton,[data-download-id]'):null;
   if(!t&&e.type!=='blur'&&e.type!=='focus')return;
   log.push({type:e.type,trusted:e.isTrusted,target:t?.id||t?.dataset.downloadId||null});
   if(log.length>20)log.shift();
  };
  for(const type of ['pointerdown','click','focus','blur'])window.addEventListener(type,record,true);
  return true;
 })()`);
 async function snapshot(){
  return evaluate(chrome,`(()=>{
   const info=e=>{if(!e)return null;const r=e.getBoundingClientRect(),s=getComputedStyle(e),x=(r.left+r.right)/2,y=(r.top+r.bottom)/2;
    const h=x>=0&&y>=0&&x<innerWidth&&y<innerHeight?document.elementFromPoint(x,y):null;
    return {tag:e.tagName,id:e.id,cls:String(e.className).slice(0,150),label:(e.getAttribute('aria-label')||'').slice(0,100),rect:[r.x,r.y,r.width,r.height],visibility:s.visibility,display:s.display,hit:h?{tag:h.tagName,id:h.id,cls:String(h.className).slice(0,150)}:null};
   };
   const button=document.querySelector('#downloadsButton'),popup=document.querySelector('#downloadsPopup');
   return {focus:document.hasFocus(),viewport:[innerWidth,innerHeight],expanded:button?.getAttribute('aria-expanded'),button:info(button),popup:info(popup),rows:[...document.querySelectorAll('#downloadsPopup [data-download-id]')].slice(0,5).map(e=>({id:e.dataset.downloadId,label:e.querySelector('strong')?.textContent?.slice(0,100),row:info(e),name:info(e.querySelector('strong'))})),events:window.__nativeDownloadProofEvents||[]};
  })()`);
 }
 const osClick=kind=>execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-STA','-ExecutionPolicy','Bypass','-File',join(process.cwd(),'tests','native-download-ci','click.ps1'),'-Kind',kind],{timeout:30000,stdio:'inherit'});
 const logSnapshot=async label=>console.log('Trusted chrome '+label+' '+JSON.stringify(await snapshot()));
 async function readyPopup(){
  let last='',lastAt=0,stableSince=0;
  await wait(async()=>{
   const state=await snapshot(),value=JSON.stringify(state);
   if(value!==last||Date.now()-lastAt>=4000){console.log('Trusted chrome popup '+value);last=value;lastAt=Date.now();}
   const rowInfo=state.rows.find(r=>r.id===String(item.id)&&r.label===filename);
   const visible=state.expanded==='true'&&state.popup&&rowInfo?.name?.hit&&await box(chrome,row);
   if(!visible){stableSince=0;return false;}
   if(!stableSince)stableSince=Date.now();
   return Date.now()-stableSince>=2000;
  },'Exact completed row unavailable or clipped during native popup stability gate',15000);
 }
 await logSnapshot('before OS button click');
 osClick('button');
 await readyPopup();
 // These are legitimate unrelated popup dismissals through the actual
 // trusted UI, not download commands or direct native resize. The pending
 // Downloads row must remain hit-testable across native reconciliation.
 await evaluate(chrome,`(()=>{window.minternetNavigationHistory.close();window.minternetFormSuggestions.close();return true;})()`);
 await readyPopup();
 console.log('PASS actual native downloads popup retained visible filename across unrelated overlay dismissals and periodic layout');
 assert.equal(await evaluate(chrome,'document.querySelector('+JSON.stringify(row)+').textContent'),filename);
 // Actual OS mouse click on the accessible filename; no direct bridge action.
 osClick('filename');
 await logSnapshot('after OS filename click');
 const events=await evaluate(chrome,'window.__nativeDownloadProofEvents||[]');
 assert(events.some(e=>e.type==='click'&&e.trusted&&e.target==='downloadsButton'),'No trusted toolbar click observed');
 assert(events.some(e=>e.type==='click'&&e.trusted&&e.target===String(item.id)),'No trusted filename click observed');
 const commandProof=await wait(async()=>{
  const commands=await evaluate(chrome,'window.__nativeDownloadProofCommands||[]');
  return commands.length===1&&commands[0].result?commands[0]:null;
 },'Trusted filename click did not complete native downloads-open command');
 console.log('Actual trusted filename native action '+JSON.stringify(commandProof));
 assert.equal(commandProof.name,'downloads-open');
 assert.equal(commandProof.value,item.id);
 assert(commandProof.result.ok,commandProof.result.message||'Native downloads-open failed');
 const click=await wait(()=>{
  const errors=join(root,'association-error.log');
  if(existsSync(errors))throw Error('Native association handler error: '+readFileSync(errors,'utf8'));
  return opened()[0];
 },'OS file association did not receive completed download after successful native command and independent association preflight');
 assert.equal(click.kind,'download');
 assert.equal(click.nonce,nonce);
 assert(same(click.path,file),JSON.stringify(click));
 assert.equal(click.sha256,hash);
 assert.equal(click.bytes,bytes.length);
 console.log('PASS exact completed native filename click opened only the expected synthetic data file',click.sha256);
 await pause(300);
 if(!await box(chrome,row)){
  await logSnapshot('before reopening for drag');
  osClick('button');
 }
 await readyPopup();
 await wait(()=>existsSync(join(root,'target-ready.json')),'Independent WinForms drop target unavailable');
 // Actual OS pointer executes from an independent process while native
 // WebView2/Win32 drag runs. The drop target never reads anything but this file.
 execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-STA','-ExecutionPolicy','Bypass','-File',join(process.cwd(),'tests','native-download-ci','drag.ps1')],{timeout:30000,stdio:'inherit'});
 const proof=await wait(()=>existsSync(join(root,'dropped.json'))&&readJSON(join(root,'dropped.json')),'External WinForms target received no OS FileDrop',30000);
 assert.equal(proof.error,undefined,JSON.stringify(proof));
 assert.equal(proof.fileDrop,true);
 assert.equal(proof.paths.length,1);
 assert(same(proof.paths[0],file),JSON.stringify(proof));
 assert.equal(proof.sha256,hash);
 assert.equal(proof.bytes,bytes.length);
 assert.equal(statSync(file).size,bytes.length);
 assert.equal(digest(readFileSync(file)),hash,'copy drag changed or removed original');
 await new Promise(r=>setTimeout(r,500));
 assert.equal(opened().length,1,'drag triggered unintended open');
 assert.equal((await evaluate(chrome,'window.__nativeDownloadProofCommands||[]')).length,1,'Drag triggered second native open command');
 console.log('PASS external Windows CF_HDROP/FileDrop: exact path and SHA256, copy retained original, no second open',proof.sha256);
 // The fixture remains served and the exact normal-launch browser stays
 // open. Exercise actual non-client border drags with a site, a second tab,
 // and a native toolbar overlay. Neither the source renderer nor navigation
 // is replaced by a test-only mock.
 const resize=position=>execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-STA','-ExecutionPolicy','Bypass','-File',join(process.cwd(),'tests','native-download-ci','resize.ps1'),...(position?['-PositionFirst']:[])],{timeout:30000,stdio:'inherit'});
 if(await box(chrome,row))osClick('button');
 const sourceMarker=await evaluate(source,'window.__resizeProof=crypto.randomUUID()');
 resize(true);
 assert.equal(await evaluate(source,'window.__resizeProof'),sourceMarker,'First site reloaded during actual border drag');
 await cmd('new-url',fixture+'?second=1');
 const second=await wait(async()=>(await targets()).find(t=>t.url===fixture+'?second=1'),'Second native tab did not load');
 const secondMarker=await evaluate(second,'window.__resizeProof=crypto.randomUUID()');
 const beforeViewport=await evaluate(second,'[innerWidth,innerHeight]');
 osClick('button');await readyPopup();
 resize(false);
 assert.equal(await evaluate(second,'window.__resizeProof'),secondMarker,'Second site reloaded during native border resize');
 await readyPopup();
 const afterViewport=await evaluate(second,'[innerWidth,innerHeight]');
 assert(Math.abs(afterViewport[0]-beforeViewport[0])<20&&Math.abs(afterViewport[1]-beforeViewport[1])<20,'Restored browser viewport did not settle');
 assert.equal(await evaluate(source,'window.__resizeProof'),sourceMarker,'Background tab was lost during native resize');
 console.log('PASS eight actual OS pointer border resizes, two retained real site renderers, correct settled viewport and live native download overlay');

}finally{
 if(server)await new Promise(r=>{server.close(r);server.closeAllConnections();});
}
