// Real released Windows portable versions, normal browser profile, genuine
// native chrome and helper. This never queries an actual user's browser.
import assert from 'node:assert/strict';
import { chromium } from 'playwright';
import {spawn,execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {readFileSync,existsSync,readdirSync,copyFileSync,mkdirSync} from 'node:fs';
import {join} from 'node:path';
const root=process.env.MNTR_UPGRADE_ROOT,target=process.env.MNTR_UPGRADE_TARGET,previous=process.env.MNTR_UPGRADE_PREVIOUS,
 candidate=process.env.MNTR_UPGRADE_CANDIDATE,hash=process.env.MNTR_UPGRADE_HASH,roaming=process.env.MNTR_UPGRADE_ROAMING,cdp=process.env.MNTR_UPGRADE_CDP;
assert(root&&target&&previous&&candidate&&hash&&roaming&&/^http:\/\/127\.0\.0\.1:\d+$/.test(cdp));
const hashFile=f=>createHash('sha256').update(readFileSync(f)).digest('hex');
const old1577='ea9f8218b10a30a1158799e14db46f61440f71ac929bf94edef25333bd43a889',
 old1578='166d12e131004e744053a9cfabb7ceb9814afaf0693ca29ec7b9a68f6670e5ad';
const primary=join(roaming,'browser-session.v1.json');
const delay=ms=>new Promise(r=>setTimeout(r,ms));
const readPrimary=()=>JSON.parse(readFileSync(primary,'utf8'));
const live=pid=>{try{process.kill(pid,0);return true;}catch{return false;}};
async function until(fn,desc,ms=45000){let error;const stop=Date.now()+ms;while(Date.now()<stop){try{const value=await fn();if(value)return value;}catch(e){error=e;}await delay(250);}throw Error(desc+(error?': '+error.message:''));}
function launch(path,args=[]){const p=spawn(path,args,{windowsHide:false,stdio:'ignore'});assert(p.pid);return p;}
function targetPids(){const q=target.replaceAll("'","''");let v=execFileSync('pwsh',['-NoProfile','-Command',`Get-CimInstance Win32_Process | Where-Object {$_.ExecutablePath -eq '${q}'} | ForEach-Object { $_.ProcessId }`],{encoding:'utf8',timeout:15000});return v.trim().split(/\s+/).filter(Boolean).map(Number);}
async function getChrome(){
 for(let i=0;i<80;i++){
  try{
   const browser=await chromium.connectOverCDP(cdp,{timeout:2000});
   const chrome=await until(async()=>{for(const p of browser.contexts().flatMap(c=>c.pages())){
      if(await p.locator('#address').count().catch(()=>0)&&await p.evaluate(()=>!!window.minternetGroups).catch(()=>false))return p;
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
async function snapshotReady(c,count){return until(async()=>{const s=await snap(c);return ordinary(s).length===count?s:null;},'Expected native tab count '+count);}
async function seed(c){
 for(const key of fixture){
  if(key==='blank'){await ok(c,'new');}
  else await ok(c,'new-url',url(key));
 }
 let s=await snapshotReady(c,6);
 const keyTab=key=>key==='blank'?ordinary(s).find(t=>t.url==='about:blank'):ordinary(s).find(t=>t.url===url(key));
 assert(keyTab('pinned')&&keyTab('alpha')&&keyTab('beta')&&keyTab('gamma')&&keyTab('blank')&&keyTab('closed'),JSON.stringify(s.tabs));
 await ok(c,'pin',keyTab('pinned').id);
 const stable=Object.fromEntries(fixture.filter(k=>k!=='closed').map(k=>[k,keyTab(k).syncId]));
 const ids={alpha:keyTab('alpha').id,beta:keyTab('beta').id,gamma:keyTab('gamma').id,blank:keyTab('blank').id};
 const groups=await c.evaluate(ids=>{
   const g=window.minternetGroups;
   const a=g.createGroup('Expanded fixture','blue',ids.alpha);g.assign(ids.beta,a.id);
   const b=g.createGroup('Collapsed fixture','green',ids.gamma);g.assign(ids.blank,b.id);g.toggleCollapsed(b.id);
   return {a:a.id,b:b.id};
 },ids);
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()),'Group commit pending');
 await ok(c,'unload-tab',keyTab('beta').id);
 await ok(c,'close',keyTab('closed').id);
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
 const ui=await c.evaluate(()=>{const state=window.minternetGroups.getState(),tabs=window.minternetGroups.getLatest().tabs;return {groups:state.groups,records:tabs.map(t=>({sync:t.syncId,group:state.assignments[String(t.id)]||null}))};});
 assert(ui.groups.some(g=>g.id===e.groups.a)&&ui.groups.some(g=>g.id===e.groups.b),'Actual group chrome lost chips');
 const um=new Map(ui.records.map(t=>[t.sync,t.group]));for(const [key,gid]of [['alpha',e.groups.a],['beta',e.groups.a],['gamma',e.groups.b],['blank',e.groups.b]])if(e.stable[key])assert.equal(um.get(e.stable[key]),gid,key+' actual UI membership');
 assert(await c.evaluate(()=>window.minternetGroups.flushGroupCheckpoint()),'Actual group checkpoint not acknowledged');
 return s;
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
 const result=await getChrome();
 const freshPids=targetPids();assert.equal(freshPids.length,1,'One relaunched native process expected');
 const disk=await until(()=>{if(!existsSync(primary))return null;const s=readPrimary();return s.windowPid===freshPids[0]?s:null;},'Relaunched app failed to become session primary',20000);
 assert(disk.tabs.length>0,'Relaunched primary wrote blank session');
 return {...result,pid:freshPids[0]};
}
let phase='start';try{
 assert.equal(hashFile(target),old1577);let old=launch(target),c=(await getChrome()).chrome;phase='seed exact 1577';
 assert.match((await command(c,'app-version')).version,/1577-g2088ba91/);
 const e=await seed(c);console.log('PASS exact released 1577 normal UI: pinned+expanded/collapsed groups+unloaded+deliberate close',Object.keys(e.stable));
 // Execute exact old updater, which downloads the exact public 1578 asset.
 phase='normal released 1577 to 1578';
 const update=await c.evaluate(()=>window.minternet.command('update-install'));assert(update?.started===true,JSON.stringify(update));
 await waitInstalled(old1578);await until(()=>!live(old.pid),'Old released app did not exit',20000);await delay(2000);
 c=(await getChrome()).chrome;assert.match((await command(c,'app-version')).version,/1578-g17a85675/);
 let oldNew=targetPids();assert.equal(oldNew.length,1);
 const post=await snap(c);
 const intact=Object.values(e.stable).every(id=>ordinary(post).some(t=>t.syncId===id));
 if(!intact){
     const saved=readPrimary();assert(Object.values(e.stable).every(id=>saved.tabs.some(t=>t.syncId===id)),'Old race erroneously destroyed primary file');
     assert.equal(saved.groupSession.groups.length,2,'Old primary group metadata lost');
     const shards=readdirSync(roaming).filter(f=>/^browser-session\.window\..*\.json$/.test(f));
     console.log('REPRODUCED old update launch as empty secondary; primary still retains all original tabs/groups',shards.length);
     await quit(c,oldNew[0]);old=launch(target);c=(await getChrome()).chrome;oldNew=[old.pid];
     await assertSession(c,e,true);
 }else console.log('Old updater race did not occur this run; actual released 1577→1578 retained session.');
 // Any empty secondary HOME record recovered from old race is a separate tab;
 // remove it before qualifying exact five original identities.
 let actual=await snap(c);for(const extra of ordinary(actual).filter(t=>!Object.values(e.stable).includes(t.syncId)))await ok(c,'close',extra.id);
 await await assertSession(c,e);
 // Force old primary to remain running while new helper starts: the exact
 // condition that caused the reported lost groups after the old update.
 phase='1578 to new candidate helper waits old primary';
 let next=await forceUpgrade(c,oldNew[0],candidate,hash);c=next.chrome;let pid=next.pid;
 await await assertSession(c,e);console.log('PASS fixed helper survived delayed primary exit and preserved all exact stable groups/pins/unloaded tabs.');
 assert(readdirSync(roaming).some(f=>/^browser-session\.update-generation-\d+\.json$/.test(f)),'Expected immutable pre-update session backup');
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
 await await assertSession(c,e);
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
 await await assertSession(c,e);assert.equal((await command(c,'undo-status')).log.at(-1).action,'Close tab(s)');
 // Close/reopen once more to prove audit persists, not merely RAM.
 await quit(c,pid);const last=launch(target);pid=last.pid;c=(await getChrome()).chrome;await await assertSession(c,e);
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
 console.log('PASS separate real second-window checkpoint merged and retained across primary undo');
 await quit(c,pid);
}catch(e){console.error('UPGRADE QUALIFICATION FAILED phase='+phase,e);throw e;}
