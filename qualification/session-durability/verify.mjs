// Real released Windows portable versions, normal browser profile, genuine
// native chrome and helper. This never queries an actual user's browser.
import assert from 'node:assert/strict';
import { chromium } from 'playwright';
import {spawn,execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {createServer} from 'node:net';
import {createServer as createHttpServer} from 'node:http';
import {readFileSync,existsSync,readdirSync,copyFileSync,mkdirSync,writeFileSync,utimesSync} from 'node:fs';
import {join,basename} from 'node:path';
const root=process.env.MNTR_UPGRADE_ROOT,target=process.env.MNTR_UPGRADE_TARGET,previous=process.env.MNTR_UPGRADE_PREVIOUS,
 candidate=process.env.MNTR_UPGRADE_CANDIDATE,hash=process.env.MNTR_UPGRADE_HASH,roaming=process.env.MNTR_UPGRADE_ROAMING,cdp=process.env.MNTR_UPGRADE_CDP;
assert(root&&target&&previous&&candidate&&hash&&roaming&&/^http:\/\/127\.0\.0\.1:\d+$/.test(cdp));
const hashFile=f=>createHash('sha256').update(readFileSync(f)).digest('hex');
const candidateVersionSuffix='g'+(process.env.MNTR_UPGRADE_CANDIDATE_SHA||process.env.GITHUB_SHA).slice(0,8);
const production=process.env.MNTR_UPGRADE_PRODUCTION==='1';
const old1577=production?process.env.MNTR_UPGRADE_START_SHA:'ea9f8218b10a30a1158799e14db46f61440f71ac929bf94edef25333bd43a889',
 old1578='166d12e131004e744053a9cfabb7ceb9814afaf0693ca29ec7b9a68f6670e5ad';
const primary=join(roaming,'browser-session.v1.json');
const delay=ms=>new Promise(r=>setTimeout(r,ms));
const readPrimary=()=>JSON.parse(readFileSync(primary,'utf8'));
const live=pid=>{try{process.kill(pid,0);return true;}catch{return false;}};
async function until(fn,desc,ms=45000){let error;const stop=Date.now()+ms;while(Date.now()<stop){try{const value=await fn();if(value)return value;}catch(e){error=e;}await delay(250);}throw Error(desc+(error?': '+error.message:''));}
function launch(path,args=[]){const p=spawn(path,args,{windowsHide:false,stdio:'ignore'});assert(p.pid);return p;}
function targetPids(){
 // The normal EXE is given a random unique basename. Win32_Process may
 // report the expanded profile directory while TEMP uses DOS 8.3 aliases.
 // Use exact basename (unique to this qualification) instead of comparing
 // un-normalized paths, and still check the actual EXE hash/version/owner.
 const name=basename(target,'.exe');assert(/^Minternet-Session-Candidate-[0-9a-f]{32}$/.test(name));
 const output=execFileSync('pwsh',['-NoProfile','-Command',`Get-Process -Name '${name}' -ErrorAction SilentlyContinue | ForEach-Object { [PSCustomObject]@{Id=$_.Id;Path=$_.Path} } | ConvertTo-Json -Compress`],{encoding:'utf8',timeout:15000}).trim();
 if(!output)return [];
 const parsed=JSON.parse(output),rows=Array.isArray(parsed)?parsed:[parsed];
 return rows.filter(o=>Number.isSafeInteger(o.Id)&&o.Id>0&&live(o.Id)&&(!o.Path||(basename(o.Path).toLowerCase()===basename(target).toLowerCase()&&hashFile(o.Path)===hashFile(target)))).map(o=>o.Id);
}
async function uniqueTargetPid(){
 let ids=[];
 return await until(()=>{ids=targetPids();return ids.length===1?ids[0]:null;},'Expected one live exact random-name browser process, saw '+ids.length,25000);
}
async function getChrome(requireVersion){
 for(let i=0;i<80;i++){
  try{
   const browser=await chromium.connectOverCDP(cdp,{timeout:2000});
   const chrome=await until(async()=>{for(const p of browser.contexts().flatMap(c=>c.pages())){
      if(await p.locator('#address').count().catch(()=>0)&&await p.evaluate(()=>!!window.minternetGroups).catch(()=>false)){
        if(requireVersion){
          const v=await Promise.race([command(p,'app-version').catch(()=>null),delay(2500).then(()=>null)]);
          if(typeof v?.version!=='string'||!v.version.endsWith(requireVersion))continue;
        }
        return p;
      }
    }},'Trusted native chrome did not become ready',10000);
   return {browser,chrome};
  }catch{}await delay(300);
 }
 throw Error('No normal native chrome found');
}
const snap=c=>c.evaluate(()=>window.__TAURI__.core.invoke('browser_snapshot'));
const command=(c,name,value)=>c.evaluate(async({name,value})=>window.minternet.command(name,value),{name,value});
async function ok(c,name,value){const r=await command(c,name,value);assert(!r?.message,`${name}: ${JSON.stringify(r)}`);return r;}
const fixture=['pinned','alpha','beta','gamma','blank','closed'];
const url=key=>`https://example.com/?mntr_session_fixture=${key}`;
const ordinary=s=>s.tabs.filter(t=>!t.private&&!t.tor&&!t.secretTab);
const sortIds=a=>[...a].sort();
async function snapshotReady(c,count){
 let seen;
 try{return await until(async()=>{seen=await snap(c);return ordinary(seen).length===count?seen:null;},'Expected native tab count '+count);}
 catch(e){console.error('Synthetic actual native tab count/state',seen?.tabs?.length,seen?.tabs?.map(t=>({id:t.id,url:t.url,private:t.private,tor:t.tor,syncId:t.syncId})));throw e;}
}
function seedRealProfile(){
 // A preexisting native checkpoint is the reported scenario, not a blank
 // launch. The runner checked this exact app directory did not already exist.
 assert(!existsSync(roaming),'Unexpected existing normal profile');
 mkdirSync(roaming,{recursive:true});
 const data={version:1,checkpointGeneration:1,active:1,tabs:fixture.map((key,i)=>({url:key==='blank'?'about:blank':url(key),syncId:(i+1).toString(16).padStart(32,'0'),pinned:false})),groupSession:{version:3,groups:[],tabState:[]}};
 writeFileSync(primary,JSON.stringify(data));
 if(production){
   // A genuine app-owned prior generation. Current native restore must not
   // resurrect this old variant; it is selectable only in the recovery menu.
   const older={version:1,checkpointGeneration:0,active:1,tabs:[
     {url:url('recovery-old-alpha'),syncId:data.tabs[1].syncId,pinned:false},
     {url:url('recovery-old-pinned'),syncId:'00000000000000000000000000000091',pinned:true}],
     groupSession:{version:3,groups:[{id:'recovery-legacy-group',name:'Legacy recovery fixture',color:'amber',collapsed:true}],
       tabState:[{syncId:data.tabs[1].syncId,groupId:'recovery-legacy-group'}]}};
   const legacy=join(roaming,'browser-session.update-generation-0.json');
   writeFileSync(legacy,JSON.stringify(older));utimesSync(legacy,new Date('2001-01-01T00:00:00Z'),new Date('2001-01-01T00:00:00Z'));
 }
}
async function seed(c){
 // Actual unmodified old release restored the normal profile from disk.
 // Perform all grouping, pin, unload and deliberate close operations through
 // the real native chrome rather than testing only a manufactured group file.
 let s=await snapshotReady(c,6);
 assert.equal(await c.evaluate(()=>window.__minternetSecondaryWindow),false,'Old release failed primary session acquisition');
 console.log('PASS previous exact ordinary profile restored six prior tabs',ordinary(s).map(t=>t.url));
 const keyTab=key=>key==='blank'?ordinary(s).find(t=>t.url==='about:blank'):ordinary(s).find(t=>t.url===url(key));
 assert(keyTab('pinned')&&keyTab('alpha')&&keyTab('beta')&&keyTab('gamma')&&keyTab('blank')&&keyTab('closed'),JSON.stringify(s.tabs));
 await ok(c,'pin',keyTab('pinned').id);console.log('PASS native pin command');
 const stable=Object.fromEntries(fixture.filter(k=>k!=='closed').map(k=>[k,keyTab(k).syncId]));
 const ids={alpha:keyTab('alpha').id,beta:keyTab('beta').id,gamma:keyTab('gamma').id,blank:keyTab('blank').id};
 const groups=await c.evaluate(ids=>{
   const g=window.minternetGroups;
   const a=g.createGroup('Expanded fixture','blue',ids.alpha);g.assign(ids.beta,a.id);
   const b=g.createGroup('Collapsed fixture','green',ids.gamma);g.assign(ids.blank,b.id);g.toggleCollapsed(b.id);
   return {a:a.id,b:b.id};
 },ids);
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()),'Group commit pending');console.log('PASS actual group edit+checkpoint',groups);
 await ok(c,'unload-tab',keyTab('beta').id);console.log('PASS native unload retains ordinary tab');
 await ok(c,'close',keyTab('closed').id);console.log('PASS native deliberate close');
 await ok(c,'activate',keyTab('alpha').id);
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()),'Group commit after close pending');
 s=await snapshotReady(c,5);
 const expected={groups,stable,urls:ordinary(s).map(t=>t.url)};
 // closed key may be absent from updated snapshot; retain deliberate closure URL as proof.
 await assertSession(c,expected);
 return expected;
}
async function assertSession(c,e,allowExtra=false){
 const s=await until(async()=>{const s=await snap(c);const tabs=ordinary(s);
  if(!Object.values(e.stable).every(id=>tabs.some(t=>t.syncId===id)))return null;
  const g=s.groupSession;if(g?.version!==3||!g.groups.some(x=>x.id===e.groups.a)||!g.groups.some(x=>x.id===e.groups.b))return null;return s;
 },'Expected exact ordinary tabs/groups missing',20000);
 const tabs=ordinary(s);
 if(!allowExtra)assert.equal(tabs.length,Object.values(e.stable).length);
 assert(!tabs.some(t=>t.url===url('closed')),'Deliberately closed tab resurrected');
 const p=tabs.find(t=>t.syncId===e.stable.pinned);assert(p?.pinned);
 const g=s.groupSession;
 assert.equal(g.groups.find(x=>x.id===e.groups.a).collapsed,false);
 assert.equal(g.groups.find(x=>x.id===e.groups.b).collapsed,true);
 const m=new Map(g.tabState.map(t=>[t.syncId,t.groupId]));
 for(const [key,gid]of [['alpha',e.groups.a],['beta',e.groups.a],['gamma',e.groups.b],['blank',e.groups.b]])if(e.stable[key])assert.equal(m.get(e.stable[key]),gid,key+' membership');
 // A native Undo response precedes async trusted chrome V3 restoration.
 // Wait for exact membership to become visible; never accept native-only
 // success or permit the UI to overwrite the authoritative restored groups.
 const memberships=[['alpha',e.groups.a],['beta',e.groups.a],['gamma',e.groups.b],['blank',e.groups.b]];
 let ui;
 try{
   await until(async()=>{
     ui=await c.evaluate(()=>{const state=window.minternetGroups.getState(),tabs=window.minternetGroups.getLatest().tabs;return {groups:state.groups,records:tabs.map(t=>({sync:t.syncId,group:state.assignments[String(t.id)]||null}))};});
     const map=new Map(ui.records.map(t=>[t.sync,t.group]));
     return ui.groups.some(g=>g.id===e.groups.a)&&ui.groups.some(g=>g.id===e.groups.b)&&memberships.every(([key,gid])=>!e.stable[key]||map.get(e.stable[key])===gid);
   },'Actual group chrome did not reconcile exact restored stable membership',15000);
 }catch(error){console.error('Actual synthetic group UI mismatch',ui);throw error;}
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()),'Actual group checkpoint not acknowledged');
 const durable=readPrimary();
 for(const [key,gid]of memberships)if(e.stable[key]){
   assert.equal(durable.groupSession.tabState.find(t=>t.syncId===e.stable[key])?.groupId,gid,key+' durable membership after UI reconciliation');
 }
 return s;
}
async function localNavigationFixture(){
 const server=createHttpServer((req,res)=>{
   const marker=req.url==='/navigation-B'?'B':'A';
   res.writeHead(200,{'content-type':'text/html;charset=utf-8','cache-control':'no-store'});
   res.end('<!doctype html><html><head><title>Native navigation '+marker+'</title></head><body data-fixture="'+marker+'"><h1>Real ordinary native navigation '+marker+'</h1></body></html>');
 });
 await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve);});
 const origin='http://127.0.0.1:'+server.address().port;
 return {a:origin+'/navigation-A',b:origin+'/navigation-B',async close(){server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}};
}
async function actualNavigation(c,stable,dest,marker,label,canForward=false){
 let last;
 try{
   return await until(async()=>{
     last=(await snap(c)).tabs.find(t=>t.syncId===stable);
     if(last?.url!==dest||last.loading||(canForward&&!last.canForward))return null;
     const browser=await chromium.connectOverCDP(cdp,{timeout:3000});
     for(const page of browser.contexts().flatMap(x=>x.pages())){
       if(page.url()===dest&&await page.evaluate(m=>document.readyState==='complete'&&document.body?.dataset.fixture===m,marker).catch(()=>false))return last;
     }
     return null;
   },label,30000);
 }catch(error){console.error('Actual synthetic native navigation snapshot',last);throw error;}
}
async function navigateFixture(c,fixture,expectedCount){
 // new-url is HTTPS-only; ordinary address submission explicitly supports
 // HTTP loopback. Use that genuine existing navigation path and prove actual
 // document paint/state before moving through native Back/Forward, not merely
 // the optimistic address bar URL during an in-flight network navigation.
 await ok(c,'new');
 await ok(c,'navigate',fixture.a);
 const first=(await snapshotReady(c,expectedCount)).tabs.find(t=>t.url===fixture.a);assert(first);
 await actualNavigation(c,first.syncId,fixture.a,'A','Native initial navigation missing');
 await ok(c,'navigate',fixture.b);
 await actualNavigation(c,first.syncId,fixture.b,'B','Native navigation B missing');
 await ok(c,'back');await actualNavigation(c,first.syncId,fixture.a,'A','Native back missing',true);
 await ok(c,'forward');await actualNavigation(c,first.syncId,fixture.b,'B','Native forward missing');
 return first;
}
async function quit(c,pid){await c.evaluate(()=>{void window.minternet.command('quit')}).catch(()=>{});await until(()=>!live(pid),'Browser did not exit',20000);}
async function waitInstalled(expected){await until(()=>existsSync(target)&&hashFile(target)===expected,'Exact EXE replacement did not occur',120000);}
async function forceUpgrade(c,pid,helperPath,expected){
 const dir=join(root,'staged-'+Date.now());mkdirSync(dir);const helper=join(dir,'verified-update-helper.exe');copyFileSync(helperPath,helper);
 const original=hashFile(target);
 const h=launch(helper,['--minternet-apply-update',target,String(pid),expected]);
 await delay(2400);
 assert.equal(hashFile(target),original,'Helper replaced EXE before old primary process went away');
 assert(live(pid),'Old primary should still be alive during helper pre-wait');
 assert(live(h.pid),'Helper unexpectedly exited while waiting for old app');
 await quit(c,pid);await waitInstalled(expected);
 const status=await until(()=>h.exitCode!==null?h:null,'Update helper did not finish',90000);assert.equal(status.exitCode,0);
 // Confirmation must belong to the new executable's responsive native
 // IPC bridge, not a leftover WebView document from the previous process.
 const result=await getChrome(candidateVersionSuffix);
 const version=await command(result.chrome,'app-version');assert(version.version.endsWith(candidateVersionSuffix));
 assert.equal(await result.chrome.evaluate(()=>window.__minternetSecondaryWindow),false,'New executable opened as secondary');
 const statusNow=await command(result.chrome,'undo-status');assert(Number.isInteger(statusNow.count),'Candidate native Undo IPC missing');
 const disk=await until(()=>{if(!existsSync(primary))return null;const s=readPrimary();return Number.isSafeInteger(s.windowPid)&&s.windowPid>0&&s.windowPid!==pid?s:null;},'New primary checkpoint did not acquire a different native PID',30000);
 const freshPid=disk.windowPid;
 const proc=execFileSync('pwsh',['-NoProfile','-Command',`Get-Process -Id ${freshPid} -ErrorAction Stop | ForEach-Object { [PSCustomObject]@{Id=$_.Id;Path=$_.Path;Name=$_.ProcessName} } | ConvertTo-Json -Compress`],{encoding:'utf8',timeout:15000}).trim();
 const actual=JSON.parse(proc);
 assert.equal(actual.Id,freshPid);assert(live(freshPid),'Checkpoint owner process not active');
 if(actual.Path){assert.equal(hashFile(actual.Path),expected,'Live checkpoint owner path has different executable bytes');}
 assert.equal(hashFile(target),expected);
 assert(disk.tabs.length>0,'Relaunched primary wrote blank session');
 console.log('PASS actual candidate native IPC version, primary checkpoint PID, verified live process file',{version:version.version,pid:freshPid,processName:actual.Name,pathVerified:!!actual.Path,count:disk.tabs.length});
 return {...result,pid:freshPid};
}
let phase='start';try{
 assert.equal(hashFile(target),old1577);seedRealProfile();let old=launch(target),c=(await getChrome()).chrome;phase='seed exact previous released browser';
 const installed=(await command(c,'app-version')).version;
 if(production)assert.equal(installed,process.env.MNTR_UPGRADE_START_TAG.slice(1));else assert.match(installed,/1577-g2088ba91/);
 const e=await seed(c);console.log('PASS exact prior release normal UI: pinned+expanded/collapsed groups+unloaded+deliberate close',Object.keys(e.stable));
 let oldNew=[old.pid];
 if(!production){
   // Execute exact old updater, which downloads the exact public 1578 asset.
   phase='normal released 1577 to 1578';
   const update=await c.evaluate(()=>window.minternet.command('update-install'));assert(update?.started===true,JSON.stringify(update));
   await waitInstalled(old1578);await until(()=>!live(old.pid),'Old released app did not exit',20000);await delay(2000);
   c=(await getChrome()).chrome;assert.match((await command(c,'app-version')).version,/1578-g17a85675/);
   oldNew=[await uniqueTargetPid()];
   const post=await snap(c);
   const intact=Object.values(e.stable).every(id=>ordinary(post).some(t=>t.syncId===id));
   if(!intact){
     const saved=readPrimary();assert(Object.values(e.stable).every(id=>saved.tabs.some(t=>t.syncId===id)),'Old race erroneously destroyed primary file');
     assert.equal(saved.groupSession.groups.length,2,'Old primary group metadata lost');
     const shards=readdirSync(roaming).filter(f=>/^browser-session\.window\..*\.json$/.test(f));
     console.log('REPRODUCED old update launch as empty secondary; primary still retains all original tabs/groups',shards.length);
     await quit(c,oldNew[0]);old=launch(target);c=(await getChrome()).chrome;oldNew=[old.pid];
     await assertSession(c,e,true);
   }else {
     console.log('Old updater race did not occur naturally; actual released 1577→1578 retained session.');
     // Reproduce precisely the old helper's premature new-process handoff:
     // launch the same exact public release with its real confirmation flag
     // before the current primary releases the lease. Do not modify profiles
     // or fake process locks. Old code falsely acknowledges secondary startup.
     phase='controlled old updater launch before primary exit';
     const markerDir=join(root,'old-lock-race');mkdirSync(markerDir);const marker=join(markerDir,'startup-confirmed');
     const premature=launch(target,['--minternet-update-confirm',marker]);
     const secondaryChrome=await until(async()=>{
       const b=await chromium.connectOverCDP(cdp,{timeout:3000});
       for(const p of b.contexts().flatMap(x=>x.pages()))if(await p.evaluate(()=>window.__minternetSecondaryWindow===true&&!!window.minternetGroups).catch(()=>false))return p;
       return null;
     },'Old premature startup did not create isolated secondary chrome',30000);
     await until(()=>existsSync(marker),'Old startup did not incorrectly acknowledge secondary',30000);
     const sec=await snap(secondaryChrome),saved=readPrimary();
     assert(!Object.values(e.stable).some(id=>ordinary(sec).some(t=>t.syncId===id)),'Unexpected secondary original tab');
     assert(Object.values(e.stable).every(id=>saved.tabs.some(t=>t.syncId===id)),'Controlled old launch damaged primary checkpoint');
     assert.equal(saved.groupSession.groups.length,2);
     assert.equal(saved.windowPid,oldNew[0]);
     console.log('REPRODUCED old update-confirm launch acknowledges EMPTY secondary while actual old primary still owns lease; every original tab/group is intact on disk.');
     await quit(secondaryChrome,premature.pid);
     await quit(c,oldNew[0]);old=launch(target);c=(await getChrome()).chrome;oldNew=[old.pid];
     await assertSession(c,e,true);
   }
   // A new blank secondary HOME record may be recovered after the old race.
   // Keep every expected original identity and explicitly close only this
   // synthetic extra tab, never actual user data.
   let actual=await snap(c);for(const extra of ordinary(actual).filter(t=>!Object.values(e.stable).includes(t.syncId)))await ok(c,'close',extra.id);
   await assertSession(c,e);
   const baselineNavigation=await localNavigationFixture();
   try{
     const baselineTab=await navigateFixture(c,baselineNavigation,6);
     await ok(c,'close',baselineTab.id);await assertSession(c,e);
     console.log('PASS actual public 1578 baseline native Back/Forward on fully loaded ordinary loopback pages.');
   }finally{await baselineNavigation.close();}
 }
 // Force old primary to remain running while new helper starts: the exact
 // condition that caused the reported lost groups after the old update.
 phase='1578 to new candidate helper waits old primary';
 let next=await forceUpgrade(c,oldNew[0],candidate,hash);c=next.chrome;let pid=next.pid;
 await assertSession(c,e);console.log('PASS fixed helper survived delayed primary exit and preserved all exact stable groups/pins/unloaded tabs.');
 if(production){
   phase='explicit migrated recovery choice in real Back menu';
   const previous=await command(c,'session-recovery-list');
   assert(previous.available);assert(previous.sessions.length<=10);
   const legacy=previous.sessions.find(s=>s.at===Date.parse('2001-01-01T00:00:00Z')&&s.reason==='backup'&&s.tabs===2&&s.groups===1);
   assert(legacy,'Valid older app-owned snapshot was not migrated');
   assert(!JSON.stringify(previous).includes('example.com'),'Recovery list exposed raw history');
   const before=await snap(c);
   assert(!before.tabs.some(t=>t.url===url('recovery-old-alpha')||t.url===url('recovery-old-pinned')));
   const refused=await command(c,'session-recovery-restore',{id:legacy.id,confirmed:false});
   assert.match(refused.message,/confirm/i);await assertSession(c,e);
   await c.locator('#back').click({delay:600});
   await c.getByRole('button',{name:'Recover previous sessions'}).click();
   const rowDate=await c.evaluate(at=>new Date(at).toLocaleString(),legacy.at);
   const row=c.locator('.navigation-history-list button').filter({hasText:rowDate});
   await row.click();await c.getByRole('button',{name:'Recover missing tabs'}).click();
   const recovered=await snapshotReady(c,7);await assertSession(c,e,true);
   const olderAlpha=recovered.tabs.find(t=>t.url===url('recovery-old-alpha'));
   assert(olderAlpha&&olderAlpha.syncId!==e.stable.alpha);
   assert(recovered.tabs.some(t=>t.syncId==='00000000000000000000000000000091'&&t.pinned));
   assert(recovered.groupSession.groups.some(g=>g.id==='recovery-legacy-group'&&g.collapsed));
   assert(recovered.groupSession.tabState.some(t=>t.syncId===olderAlpha.syncId&&t.groupId==='recovery-legacy-group'));
   await until(()=>c.evaluate(id=>{const g=window.minternetGroups.getState(),t=window.minternetGroups.getLatest().tabs.find(t=>t.syncId===id);return g.groups.some(x=>x.id==='recovery-legacy-group'&&x.collapsed)&&t&&g.assignments[String(t.id)]==='recovery-legacy-group';},olderAlpha.syncId),'Recovered group missing from actual trusted chrome');
   assert.equal(recovered.activeId,before.activeId);
   const stored=await until(()=>readPrimary().tabs.some(t=>t.syncId===olderAlpha.syncId),'Recovered variant did not commit');
   assert(stored);
   const info=await command(c,'undo-status');assert.equal(info.next,'Recover previous session');
   await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
   await assertSession(c,e);
   console.log('PASS actual explicit migrated recovery menu preserved five live originals, restored old colliding page/group+pin, then real Undo removed only restored additions');
 }
 assert(readdirSync(roaming).some(f=>/^browser-session\.update-generation-\d+\.json$/.test(f)),'Expected immutable pre-update session backup');
 // Deterministic offline/stalled restored website: real loopback HTTPS
 // negotiation starts but TCP fixture withholds the TLS response. Keep
 // normal HTTPS-only browser policy and certificate validation unchanged. This
 // must never cover trusted Back/Undo or reveal an unpainted white website
 // merely because the menu opens and closes. No renderer mocks or forced clicks.
 phase='native stalled startup curtain and trusted Undo';
 const stallSockets=new Set();
 const stallServer=createServer(socket=>{
   stallSockets.add(socket);socket.on('data',()=>{/* deliberately withhold TLS response */});
   socket.on('error',()=>{});socket.on('close',()=>stallSockets.delete(socket));
 });
 await new Promise((resolve,reject)=>{stallServer.once('error',reject);stallServer.listen(0,'127.0.0.1',resolve);});
 try{
   const stallURL='https://127.0.0.1:'+stallServer.address().port+'/minternet-stalled-fixture';
   await ok(c,'new-url',stallURL);
   const stall=(await snapshotReady(c,6)).tabs.find(t=>t.url===stallURL);assert(stall);
   const closeAlpha=(await snap(c)).tabs.find(t=>t.syncId===e.stable.alpha);
   await ok(c,'close',closeAlpha.id);
   assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()));
   await until(()=>readPrimary().tabs.some(t=>t.syncId===stall.syncId)&&!readPrimary().tabs.some(t=>t.syncId===e.stable.alpha),'Stalled synthetic restore checkpoint was not created');
   await quit(c,pid);const warmed=launch(target);pid=warmed.pid;
   await until(()=>readPrimary().windowPid===pid,'Stalled restore did not stay primary');
   c=(await getChrome(candidateVersionSuffix)).chrome;
   await until(async()=>{const native=await command(c,'startup-status');return native.armed&&await c.locator('#startupCurtain').getAttribute('aria-hidden')==='false';},'Expected genuinely stalled native startup curtain');
   const curtain=()=>c.evaluate(()=>{const el=document.getElementById('startupCurtain'),r=el.getBoundingClientRect();return {visible:r.height>120&&r.width>300&&el.getAttribute('aria-hidden')==='false',opaque:getComputedStyle(el).backgroundColor==='rgb(11, 16, 32)',menuReady:!!window.minternetGroups};});
   assert.deepEqual(await curtain(),{visible:true,opaque:true,menuReady:true});
   await c.locator('#back').click({button:'right'});
   const undoButton=c.getByRole('button',{name:'Undo last change'});
   await undoButton.waitFor({state:'visible'});
   assert(await undoButton.evaluate(el=>{const r=el.getBoundingClientRect();return el.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2));}),'Actual trusted Undo is obstructed by stalled startup curtain');
   await undoButton.click();
   await assertSession(c,e,true);
   assert((await snap(c)).tabs.some(t=>t.syncId===stall.syncId),'Undo discarded the restored stalled tab');
   assert((await command(c,'startup-status')).armed,'Closing trusted menu released the stalled page startup lease');
   assert.deepEqual(await curtain(),{visible:true,opaque:true,menuReady:true},'Closing trusted menu revealed unpainted website');
   await ok(c,'close',stall.id);await assertSession(c,e);
   console.log('PASS real stalled native restore retains opaque cover; visible user Undo worked, restored exact group/tab, and independent startup lease remained until navigation');
 }finally{for(const socket of stallSockets)socket.destroy();await new Promise(resolve=>stallServer.close(resolve));}
 // Existing visible ordinary bookmark and group Undo paths must survive
 // real restart. Browser-wide redo is not a Minternet feature; Back/Forward
 // remain per-tab navigation, separately verified below.
 phase='ordinary bookmark and group undo after restart';
 let active=(await snap(c)).tabs.find(t=>t.syncId===e.stable.alpha);
 await ok(c,'activate',active.id);
 await until(async()=>((await snap(c)).activeId===active.id),'Ordinary bookmark target not active');
 await delay(300);await c.evaluate(()=>window.minternetBookmarks.savePage());
 const bookmark=()=>c.evaluate(u=>JSON.stringify(window.minternetBookmarks.getState()).includes(u),url('alpha'));
 await until(bookmark,'Ordinary bookmark was not created');
 await until(async()=>((await command(c,'undo-status')).next==='Change bookmark'),'Bookmark undo checkpoint missing');
 await quit(c,pid);let reopened=launch(target);pid=reopened.pid;c=(await getChrome()).chrome;
 await assertSession(c,e);assert(await bookmark(),'Ordinary bookmark lost across restart');
 assert.equal((await command(c,'undo-status')).next,'Change bookmark');
 await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
 await until(async()=>!await bookmark(),'Ordinary bookmark undo did not restore previous tree');
 assert.equal((await command(c,'undo-status')).log.at(-1).action,'Change bookmark');
 await c.evaluate(gid=>window.minternetGroups.updateGroup(gid,{name:'Renamed fixture'}),e.groups.a);
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()));
 assert.equal((await command(c,'undo-status')).next,'Change tab group');
 await quit(c,pid);reopened=launch(target);pid=reopened.pid;c=(await getChrome()).chrome;
 await assertSession(c,e);
 assert.equal((await snap(c)).groupSession.groups.find(g=>g.id===e.groups.a).name,'Renamed fixture');
 await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
 await until(async()=>((await snap(c)).groupSession?.groups.find(g=>g.id===e.groups.a)?.name==='Expanded fixture'),'Durable group rename undo missing');
 assert.equal((await command(c,'undo-status')).log.at(-1).action,'Change tab group');
 console.log('PASS ordinary bookmark and group rename Undo persisted through normal restart and used genuine Back-menu Undo');
 // Three immediate ordinary group edits must each produce a distinct atomic
 // checkpoint, retaining its own prior name after abrupt shutdown.
 phase='rapid atomic group edits and durable Undo after forced close';
 await c.evaluate(gid=>{
   for(const name of ['Rapid A','Rapid B','Rapid C'])if(!window.minternetGroups.updateGroup(gid,{name}))throw Error('Group rename failed');
 },e.groups.a);
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()));
 assert.equal((await command(c,'undo-status')).next,'Change tab group');
 assert.equal(readPrimary().groupSession.groups.find(g=>g.id===e.groups.a).name,'Rapid C');
 const groupRecords=readPrimary().undoHistory.slice(-3);
 assert.equal(groupRecords.length,3);
 assert.deepEqual(groupRecords.map(v=>v.groupSession.groups.find(g=>g.id===e.groups.a).name),['Expanded fixture','Rapid A','Rapid B']);
 process.kill(pid);await until(()=>!live(pid),'Forced group-edit process still alive');
 reopened=launch(target);pid=reopened.pid;c=(await getChrome(candidateVersionSuffix)).chrome;
 await assertSession(c,e);
 assert.equal((await snap(c)).groupSession.groups.find(g=>g.id===e.groups.a).name,'Rapid C');
 for(const name of ['Rapid B','Rapid A','Expanded fixture']){
   await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
   await until(async()=>((await snap(c)).groupSession.groups.find(g=>g.id===e.groups.a)?.name===name),'Atomic rapid group Undo did not restore '+name);
   assert.equal((await command(c,'undo-status')).log.at(-1).action,'Change tab group');
 }
 console.log('PASS three rapid acknowledged group edits retained distinct atomic prior states through forced close; real Undo restored each in reverse order');

 // Native navigation remains independent: a normal open, navigate, back,
 // forward and pin each retains its pre-action ordinary snapshot.
 phase='ordinary tab open/navigation/pin durable undo';
 const navigation=await localNavigationFixture();
 try{
   const nav=await navigateFixture(c,navigation,6);
   await ok(c,'pin',nav.id);assert.equal((await command(c,'undo-status')).next,'Pin/unpin tab');
   await quit(c,pid);reopened=launch(target);pid=reopened.pid;c=(await getChrome(candidateVersionSuffix)).chrome;
   assert((await snap(c)).tabs.find(t=>t.syncId===nav.syncId)?.pinned);
   await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
   await until(async()=>((await snap(c)).tabs.find(t=>t.syncId===nav.syncId)?.pinned===false),'Durable pin Undo did not restore unpinned tab');
   assert.equal((await command(c,'undo-status')).next,'Navigate tab');
   await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
   await actualNavigation(c,nav.syncId,navigation.a,'A','Durable navigation Undo missing');
   await ok(c,'close',nav.id);await assertSession(c,e);
   console.log('PASS normal Back/Forward are not redo; existing navigation and pin Undo persisted through restart and real restored page rendered');
 }finally{await navigation.close();}
 // Actual private-tab actions must never enter the durable undo history,
 // metadata audit, banked session snapshot or update checkpoint.
 phase='protected private tab exclusion';
 const beforeProtected=await command(c,'undo-status');await ok(c,'new-private-url',url('private-not-stored'));
 const priv=await until(async()=>((await snap(c)).tabs.find(t=>t.private&&t.url===url('private-not-stored'))),'Private fixture tab missing');
 await ok(c,'close',priv.id);
 const afterProtected=await command(c,'undo-status');
 assert.equal(afterProtected.count,beforeProtected.count);
 assert(!JSON.stringify(readPrimary()).includes('private-not-stored'),'Private fixture URL leaked to ordinary session/undo log');
 console.log('PASS real private action omitted from durable undo and ordinary session');
 // Ordinary closes are deliberate and persisted. Restart and another in-place
 // replacement may never resurrect the closed tab except explicit Undo.
 phase='durable close and normal restart';
 let ss=await snap(c);const alpha=ss.tabs.find(t=>t.syncId===e.stable.alpha);
 await ok(c,'close',alpha.id);assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()));
 const pending=await command(c,'undo-status');assert(pending.count>0&&pending.next==='Close tab(s)',JSON.stringify(pending));
 const closedE={...e,stable:{...e.stable}};delete closedE.stable.alpha;
 await quit(c,pid);const normal=launch(target);pid=normal.pid;c=(await getChrome()).chrome;
 await assertSession(c,closedE);assert(!(await snap(c)).tabs.some(t=>t.syncId===e.stable.alpha));
 assert.equal((await command(c,'undo-status')).next,'Close tab(s)');
 // Repeat in-place replacement with the same candidate bytes so the new
 // durable log is tested as installed source on both sides of the update.
 phase='durable undo through in-place update';
 next=await forceUpgrade(c,pid,candidate,hash);c=next.chrome;pid=next.pid;
 await assertSession(c,closedE);
 assert.equal((await command(c,'undo-status')).next,'Close tab(s)');
 await c.locator('#back').click({button:'right'});
 await c.getByRole('button',{name:'Undo last change'}).click();
 await assertSession(c,e);
 assert.equal((await command(c,'undo-status')).log.at(-1).action,'Close tab(s)');
 assert((await snap(c)).tabs.some(t=>t.syncId===e.stable.alpha&&t.id===alpha.id),'Undo did not restore exact durable tab ID');
 console.log('PASS Undo after normal restart and in-place update restored closed tab into exact group, audit logged.');
 // Immediate forced termination: the last deliberate closure must survive
 // even if no close handler runs; undo history stays usable after recovery.
 phase='forced exit durable undo';
 ss=await snap(c);const beta=ss.tabs.find(t=>t.syncId===e.stable.beta);
 await ok(c,'close',beta.id);await until(()=>!readPrimary().tabs.some(t=>t.syncId===e.stable.beta),'Deliberate close not on disk');
 process.kill(pid);await until(()=>!live(pid),'Forced process still alive');
 const force=launch(target);pid=force.pid;c=(await getChrome()).chrome;
 const betaClosed={...e,stable:{...e.stable}};delete betaClosed.stable.beta;
 await assertSession(c,betaClosed);assert.equal((await command(c,'undo-status')).next,'Close tab(s)');
 await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
 await assertSession(c,e);assert.equal((await command(c,'undo-status')).log.at(-1).action,'Close tab(s)');
 // Close/reopen once more to prove audit persists, not merely RAM.
 await quit(c,pid);const last=launch(target);pid=last.pid;c=(await getChrome()).chrome;await assertSession(c,e);
 assert((await command(c,'undo-status')).log.filter(x=>x.action==='Close tab(s)').length>=2);
 console.log('PASS forced-termination recovery; undo restored exact membership, two audit records persisted over restart');
 // A genuine second window must not rewrite primary state. Its closed
 // checkpoint is merged on primary restart, while earlier primary undo
 // actions cannot discard the newly recovered window's ordinary tabs.
 phase='independent second window and primary undo';
 const secondary=launch(target,['--minternet-open-window',url('secondary')]);
 const secondaryChrome=await until(async()=>{
   const b=await chromium.connectOverCDP(cdp,{timeout:3000});
   for(const p of b.contexts().flatMap(x=>x.pages())){
     if(await p.evaluate(()=>window.__minternetSecondaryWindow===true&&!!window.minternetGroups).catch(()=>false))return p;
   }
   return null;
 },'Real secondary chrome not found',30000);
 const secSnap=await until(async()=>{const s=await snap(secondaryChrome);return ordinary(s).length===1&&ordinary(s)[0].url===url('secondary')?s:null;},'Secondary tab actual navigation not ready'),secTab=ordinary(secSnap)[0];
 assert.equal(secTab.url,url('secondary'));
 const group=await secondaryChrome.evaluate(id=>window.minternetGroups.createGroup('Secondary fixture','teal',id).id,secTab.id);
 assert(await secondaryChrome.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()));
 await assertSession(c,e);
 await quit(secondaryChrome,secondary.pid);
 // Add one deliberate primary action before restart, so its next Undo
 // snapshot predates recovery of the independent secondary checkpoint.
 const mainSnap=await snap(c),mainAlpha=mainSnap.tabs.find(t=>t.syncId===e.stable.alpha);
 await ok(c,'close',mainAlpha.id);assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()));
 await quit(c,pid);const merged=launch(target);pid=merged.pid;c=(await getChrome()).chrome;
 const ordinaryMerged=await assertSession(c,closedE,true);
 assert(ordinaryMerged.tabs.some(t=>t.syncId===secTab.syncId));
 assert(ordinaryMerged.groupSession.groups.some(g=>g.id===group));
 await c.locator('#back').click({button:'right'});await c.getByRole('button',{name:'Undo last change'}).click();
 const undoMerged=await assertSession(c,e,true);
 assert(undoMerged.tabs.some(t=>t.syncId===secTab.syncId),'Primary undo discarded recovered independent-window tab');
 assert(undoMerged.groupSession.tabState.some(t=>t.syncId===secTab.syncId&&t.groupId===group),'Primary undo discarded recovered group assignment');
 const archive=await command(c,'undo-status');
 assert(archive.archivedWindows.some(w=>w.pending>0&&w.actions.some(a=>a.action==='Change tab group')),'Independent secondary group Undo history was not durably archived and visible');
 console.log('PASS separate real second-window checkpoint merged and retained across primary undo; independent secondary Undo timeline archived and inspectable');
 if(production){const choices=await command(c,'session-recovery-list');assert(choices.sessions.some(r=>r.reason==='recovered-window'&&r.tabs===1&&r.groups===1));}
 // An immediate direct reopen while the previous primary is in its final
 // close must acquire the same lease; explicit new-window launches above
 // still stay separate. No default launch is misclassified as empty.
 phase='rapid direct reopen primary handoff';
 const reopenFast=launch(target);await delay(800);assert(live(reopenFast.pid));
 await quit(c,pid);pid=reopenFast.pid;
 await until(()=>readPrimary().windowPid===pid,'Rapid reopen did not acquire primary lease',20000);
 c=(await getChrome()).chrome;
 assert.equal(await c.evaluate(()=>window.__minternetSecondaryWindow),false);
 await assertSession(c,e,true);
 console.log('PASS rapid direct reopen while old primary still closing retained all tabs/groups');
 if(production){
   phase='bounded real close/reopen archive and no protected state';
   // Eleven genuine distinct close/reopen boundaries. Current native state
   // remains intact; the bounded archive never accumulates more than ten.
   for(let i=0;i<11;i++){
     const s=await snap(c);const prior=s.tabs.find(t=>t.url===url('archive-cycle-'+(i-1)));
     if(prior)await ok(c,'close',prior.id);
     await ok(c,'new-background-url',url('archive-cycle-'+i));
     await until(async()=>readPrimary().tabs.some(t=>t.url===url('archive-cycle-'+i)),'Boundary tab not saved');
     await quit(c,pid);const next=launch(target);pid=next.pid;c=(await getChrome()).chrome;
     await assertSession(c,e,true);
     const list=await command(c,'session-recovery-list');assert(list.available&&list.sessions.length<=10);
     const reopened=await snap(c);assert(reopened.tabs.some(t=>t.url===url('archive-cycle-'+i)));
     if(i>0)assert(!reopened.tabs.some(t=>t.url===url('archive-cycle-'+(i-1))));
   }
   const choices=await command(c,'session-recovery-list');assert.equal(choices.sessions.length,10);
   const ids=new Set(choices.sessions.map(r=>r.id));assert.equal(ids.size,10);
   assert(!JSON.stringify(choices).includes('https://'));
   const disk=readFileSync(join(roaming,'browser-session.recovery.v1.json'),'utf8');
   assert(!disk.includes('private-not-stored')&&!disk.includes('synthetic-secret'));
   await quit(c,pid);const next=launch(target);pid=next.pid;c=(await getChrome()).chrome;
   const identical=await command(c,'session-recovery-list');assert.equal(identical.sessions.length,10);
   assert(identical.sessions.every(r=>ids.has(r.id)));
   console.log('PASS eleven real restarts bound ten distinct ordinary snapshots; identical restart dedupes; deliberately closed previous tab remains absent');
   phase='explicit archive recovery after all current primary checkpoints corrupt';
   const recovery=identical.sessions[0],old=await snap(c);
   await quit(c,pid);
   // Synthetic profile only: make every normal primary candidate invalid.
   // Recovery must not overwrite, delete or silently load any old record.
   const corrupt=Buffer.from('intentionally torn synthetic current checkpoint');let originalCount=0;
   for(const name of ['browser-session.v1.json','browser-session.v1.tmp','browser-session.v1.bak','browser-session.v1.bak-tmp','browser-session.v1.json.writing','browser-session.v1.tmp.writing','browser-session.v1.bak.writing','browser-session.v1.bak-tmp.writing']){
     const file=join(roaming,name);if(existsSync(file)){writeFileSync(file,corrupt);originalCount++;}
   }
   const lost=launch(target);pid=lost.pid;c=(await getChrome()).chrome;
   assert.equal(await c.evaluate(()=>window.__minternetSessionRecoveryBlocked),true);
   const empty=await snap(c);assert(!empty.tabs.some(t=>Object.values(e.stable).includes(t.syncId)));
   assert(readFileSync(primary).equals(corrupt),'Corrupt checkpoint automatically overwritten');
   const list=await command(c,'session-recovery-list');const available=list.sessions.find(r=>r.id===recovery.id);assert(available);
   // The ordinary final close dedupes the same stable ID while updating its
   // last-seen date. Select its freshly observed date, never the stale label.
   await c.locator('#back').click({delay:600});await c.getByRole('button',{name:'Recover previous sessions'}).click();
   const label=await c.evaluate(at=>new Date(at).toLocaleString(),available.at);
   await c.locator('.navigation-history-list button').filter({hasText:label}).click();
   await c.getByRole('button',{name:'Recover missing tabs'}).click();
   const restored=await until(async()=>{const s=await snap(c);return Object.values(e.stable).every(id=>s.tabs.some(t=>t.syncId===id))?s:null;},'Ordinary session not recoverable after corrupted primary');
   const selected=old.tabs.find(t=>t.id===old.activeId);
   assert.equal(restored.tabs.find(t=>t.id===restored.activeId)?.syncId,selected?.syncId);
   assert.equal(readdirSync(roaming).filter(n=>/^browser-session\.unreadable-.*\.preserved$/.test(n)).filter(n=>readFileSync(join(roaming,n)).equals(corrupt)).length,originalCount,'One or more original app-owned corrupt checkpoints was not preserved byte-for-byte');
   assert.equal(await c.evaluate(()=>window.__minternetSessionRecoveryBlocked),false);
   await until(()=>readPrimary().tabs.some(t=>t.syncId===e.stable.alpha),'Restored session was not committed');
   await assertSession(c,e,true);
   await quit(c,pid);const recoveredRestart=launch(target);pid=recoveredRestart.pid;c=(await getChrome()).chrome;
   await assertSession(c,e,true);assert.equal(await c.evaluate(()=>window.__minternetSessionRecoveryBlocked),false);
   console.log('PASS explicitly selected recovery after genuine synthetic corrupt-checkpoint startup preserved original corrupt bytes and restored active/groups');
 }
 await quit(c,pid);
}catch(e){console.error('UPGRADE QUALIFICATION FAILED phase='+phase,e);throw e;}
