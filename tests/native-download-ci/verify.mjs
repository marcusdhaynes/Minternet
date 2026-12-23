// Exact released Minternet executable + its actual WebView2 chrome.
// No mocked native bridge, manually inserted download row, or URL drag.
import assert from 'node:assert/strict';
import {readFileSync,existsSync,statSync} from 'node:fs';
import {join,resolve,basename} from 'node:path';
import {createHash} from 'node:crypto';
import {createServer} from 'node:https';
import {execFileSync} from 'node:child_process';
import {chromium} from 'playwright';
assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted');
const root=process.env.MINTERNET_TEST_ROOT,file=process.env.MINTERNET_TEST_FILE,hash=process.env.MINTERNET_TEST_FILE_SHA,cdp=process.env.MINTERNET_TEST_CDP;
assert(root&&file&&hash&&cdp);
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
let browser,server;
try{
 server=createServer({key:readFileSync(process.env.MINTERNET_FIXTURE_KEY),cert:readFileSync(process.env.MINTERNET_FIXTURE_CERT)},(req,res)=>{
  if(req.url==='/file'){
    res.writeHead(200,{'Content-Type':'application/octet-stream','Content-Disposition':`attachment; filename="${filename}"`,'Content-Length':bytes.length,'Cache-Control':'no-store'});
    res.end(bytes);return;
  }
  if(req.url==='/'){
    res.writeHead(200,{'Content-Type':'text/html; charset=utf-8'});
    res.end('<!doctype html><title>Local synthetic download</title><a id="get" href="/file">Download harmless CI fixture</a>');return;
  }
  res.writeHead(404);res.end();
 });
 await new Promise((r,j)=>{server.once('error',j);server.listen(0,'127.0.0.1',r);});
 browser=await chromium.connectOverCDP(cdp,{timeout:30000});
 const pages=()=>browser.contexts().flatMap(c=>c.pages());
 const chrome=await wait(async()=>{for(const p of pages())if(await p.evaluate(()=>!!window.minternet?.command).catch(()=>false))return p;},'Native trusted chrome missing');
 const cmd=async(name,value)=>{const r=await chrome.evaluate(({name,value})=>window.minternet.command(name,value),{name,value});assert(!r?.message,r?.message);return r;};
 await cmd('downloads-mode-set','automatic');
 await cmd('downloads-folder-set',join(root,'downloads'));
 assert.equal((await cmd('downloads-list')).length,0,'runner profile contains previous download history');
 const fixture='https://127.0.0.1:'+server.address().port+'/';
 // Use the ordinary native new-tab navigation path (same path as grouped
 // qualification). No public example.com, smoke-only startup, or fake row.
 await cmd('new-url',fixture);
 const source=await wait(()=>pages().find(p=>p.url()===fixture),'Native site WebView2 missing exact loopback fixture');
 await source.locator('#get').waitFor({state:'visible'});
 await source.locator('#get').click();
 const item=await wait(async()=>{const rows=await cmd('downloads-list');return rows.find(d=>d.name===filename&&d.status==='completed');},'Actual WebView2 download never completed',60000);
 assert.equal(item.receivedBytes,bytes.length);
 assert.equal(digest(readFileSync(file)),hash);
 assert.equal(opened().length,0,'download opened without a deliberate click');
 const button=chrome.locator('#downloadsButton');
 await button.click();
 const row=chrome.locator('[data-download-id="'+item.id+'"]');
 await row.locator('strong').waitFor({state:'visible'});
 assert.equal(await row.locator('strong').textContent(),filename);
 // Real chrome UI click; never call downloads-open directly.
 await row.locator('strong').click();
 const click=await wait(()=>opened()[0],'OS file association did not receive completed download');
 assert(same(click.path,file),JSON.stringify(click));
 assert.equal(click.sha256,hash);
 assert.equal(click.bytes,bytes.length);
 console.log('PASS exact completed native filename click opened only the expected synthetic data file',click.sha256);
 await new Promise(r=>setTimeout(r,300));
 if(!await chrome.locator('#downloadsPopup').isVisible())await button.click();
 await row.locator('strong').waitFor({state:'visible'});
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
 console.log('PASS external Windows CF_HDROP/FileDrop: exact path and SHA256, copy retained original, no second open',proof.sha256);
}finally{
 await browser?.close().catch(()=>{});
 if(server)await new Promise(r=>{server.close(r);server.closeAllConnections();});
}
