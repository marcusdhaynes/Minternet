// Runs only on a disposable GitHub-hosted Windows runner under the existing
// actual Minternet WebView2 CDP qualification. No simulated native message pump.
import assert from 'node:assert/strict';
import {readFileSync,writeFileSync,mkdirSync,rmSync,existsSync} from 'node:fs';
import {join} from 'node:path';
import {execFileSync} from 'node:child_process';
import {chromium} from 'playwright';
import {waitForProfileEndpoint} from './webview2-cdp-profile.mjs';
export async function verifyWatchTogether(browser,source,tmp){
 assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted');
 const root=process.env.MARMALADE_WATCH_ROOT;
 assert(root,'Missing pinned Watch Together website source');
 const movie=join(tmp,'watch.webm');
 execFileSync('ffmpeg',['-hide_banner','-loglevel','error','-f','lavfi','-i','testsrc2=size=640x360:rate=24','-f','lavfi','-i','sine=frequency=440:sample_rate=48000','-t','30','-c:v','libvpx-vp9','-deadline','realtime','-cpu-used','8','-c:a','libopus','-y',movie],{timeout:90000});
 const sourceUrl='https://example.com/minternet-watch-fixture',roomUrl='https://marmaladeum.com/';
 // Seed only a synthetic enabled-extension manifest in the disposable runner.
 // This exercises the real extension gate, not extension installation itself.
 const ext=join(process.env.APPDATA,'app.minternet.browser','extensions','installed','minternet-ffaabbccddeeff1122334455');
 assert(!existsSync(ext),'Synthetic test extension directory unexpectedly exists');
 mkdirSync(ext,{recursive:true});
 writeFileSync(join(ext,'manifest.json'),JSON.stringify({name:'Marmaladeum',version:'0.3.3',manifest_version:3,permissions:['storage']}));
 const chrome=await (async()=>{for(const p of browser.contexts().flatMap(c=>c.pages())){if(await p.evaluate(()=>!!window.minternet?.command).catch(()=>false))return p;}throw Error('Native trusted chrome not found');})();
 const cmd=async(name,value)=>{const r=await chrome.evaluate(({name,value})=>window.minternet.command(name,value),{name,value});assert(!r?.message,r?.message);return r;};
 const snapshot=()=>chrome.evaluate(()=>window.__TAURI__.core.invoke('browser_snapshot'));
 const getTab=async url=>{for(let i=0;i<80;i++){const s=await snapshot(),t=s.tabs.find(t=>t.url===url);if(t)return t;await new Promise(r=>setTimeout(r,250));}throw Error('Native browser tab missing: '+url);};
 let room,roomBrowser;
 try{
  const list=await cmd('extensions-list');assert(list.extensions.some(e=>e.name==='Marmaladeum'&&e.enabled&&e.marmaladeToolbar));
  await source.route('https://example.com/minternet-watch-*',r=>r.request().url().endsWith('.webm')?r.fulfill({path:movie,contentType:'video/webm'}):r.fulfill({contentType:'text/html',body:'<!doctype html><video id="source" width="640" height="360" src="/minternet-watch-video.webm" loop></video>'}));
  await source.goto(sourceUrl);await source.locator('#source').evaluate(v=>v.play());await source.waitForFunction(()=>document.querySelector('#source').currentTime>.3);
  const srcTab=await getTab(sourceUrl);
  await cmd('new-url',roomUrl);
  // The room belongs to the extension-enabled native profile, never to
  // trusted chrome's WebView2 browser process. Connect to its own CDP port.
  assert(process.env.MINTERNET_CODEC_PROFILE_ROOT,'Missing runner-local profile root');
  const roomCdp=await waitForProfileEndpoint(join(process.env.MINTERNET_CODEC_PROFILE_ROOT,'extension-sites'));
  assert.notEqual(roomCdp,process.env.MINTERNET_CODEC_CDP,'Extension and trusted chrome unexpectedly share one WebView2 process');
  roomBrowser=await chromium.connectOverCDP(roomCdp,{timeout:30000});
  for(let i=0;i<80&&!room;i++){room=roomBrowser.contexts().flatMap(c=>c.pages()).find(p=>p.url()===roomUrl);if(!room)await new Promise(r=>setTimeout(r,250));}
  assert(!(await Promise.all(roomBrowser.contexts().flatMap(c=>c.pages()).map(p=>p.evaluate(()=>!!window.minternet?.command).catch(()=>false)))).some(Boolean),'Trusted chrome leaked into extension profile');
  assert(room,'Native room WebView2 was not created');
  await room.route('https://marmaladeum.com/**',r=>r.fulfill({contentType:'text/html',body:'<!doctype html><div id="dropZone"><div id="internetSurface" hidden><div id="internetVideo"></div><button id="internetOpen"></button><button id="internetMirror"></button><button id="internetStopMirror"></button><span id="internetNotice"></span></div></div><button id="internetSource"></button><button id="timestampToggle"></button>'}));
  await room.goto(roomUrl,{waitUntil:'domcontentloaded'});
  await room.addScriptTag({content:readFileSync(join(root,'local-mirror.js'),'utf8')});
  await room.addScriptTag({content:readFileSync(join(root,'internet-sync.js'),'utf8')});
  await room.evaluate(()=>{const state={role:'host',source:null,peer:null,volumePercent:100,soundMuted:false},el={fileName:{},play:{},back:{},forward:{},seek:{},current:{},duration:{},playIcon:{}};window.rooms=0;window.watchEvents=[];window.addEventListener('message',e=>{if(e.data?.source==='minternet-marmalade')window.watchEvents.push({type:e.data.type||'reply',ok:e.data.ok,error:e.data.error,protocol:e.data.protocol});});window.MarmaladeInternet.install({state,el,removeMedia(){window.MarmaladeInternet.reset();state.source=null;},selectRole(r){state.role=r;},createRoom(){window.rooms++;state.peer={open:true};},updateRoomPanel(){},updateRoomActions(){},updateBroadcastIndicator(){},showStage(){},refreshGuestWelcome(){},notify(){},syncState(){},send(){},connection(){},timeString:String,PLAY_PATH:'play',PAUSE_PATH:'pause'});});
  await cmd('activate',srcTab.id);
  await cmd('marmalade-watch');
  try{
   // Assert the real native COM round trip independently of decoded media.
   // A page-side selection message alone is not an acknowledged attachment.
   await room.waitForFunction(()=>window.watchEvents.some(e=>e.type==='selection-ready'&&e.protocol===2),null,{timeout:25000});
   await room.waitForFunction(()=>document.querySelector('#internetLocalMirror')?.videoWidth===640,null,{timeout:40000});
  }
  catch(e){console.error('Native Watch Together diagnostics',await room.evaluate(()=>({status:document.querySelector('#internetNotice').textContent,events:window.watchEvents})));throw e;}
  const report=await room.locator('#internetLocalMirror').evaluate(async v=>{const c=document.createElement('canvas');c.width=64;c.height=36;const cx=c.getContext('2d');const sample=()=>{cx.drawImage(v,0,0,64,36);return [...cx.getImageData(0,0,64,36).data];};const a=sample();await new Promise(r=>setTimeout(r,500));const b=sample();return {changed:a.filter((x,i)=>Math.abs(x-b[i])>12).length,audio:v.srcObject.getAudioTracks().length};});
  assert(report.changed>100,'Native video must decode moving frames');assert.equal(report.audio,1);
  const state=await room.evaluate(()=>({rooms:window.rooms,events:window.watchEvents,buttons:document.querySelector('#internetOpen').hidden&&document.querySelector('#internetMirror').hidden}));
  assert.equal(state.rooms,1);assert(state.buttons);assert(state.events.some(e=>e.type==='selection-ready'&&e.protocol===2));
  console.log('PASS actual Minternet WebView2 native acknowledgement and decoded local video',report,state);
  await room.locator('#internetStopMirror').evaluate(b=>b.click());
  await room.waitForFunction(()=>!document.querySelector('#internetLocalMirror'));
  // The top-level document contains no video. A separate HTTPS origin serves
  // an ordinary user-selected, unprotected video via the real native frame.
  const embedUrl='https://example.com/minternet-watch-embedded';
  const frameUrl='https://example.net/minternet-watch-frame';
  const framePattern='https://example.net/minternet-watch-*';
  await source.context().route(framePattern,r=>r.request().url().endsWith('.webm')?r.fulfill({path:movie,contentType:'video/webm'}):r.fulfill({contentType:'text/html',body:'<!doctype html><video id="source" width="640" height="360" src="/minternet-watch-frame-video.webm" loop controls></video>'}));
  await source.route(embedUrl,r=>r.fulfill({contentType:'text/html',body:'<!doctype html><iframe id="player" src="'+frameUrl+'" width="660" height="380" allow="autoplay"></iframe>'}));
  await cmd('activate',srcTab.id);
  await source.goto(embedUrl);
  const video=source.frameLocator('#player').locator('#source');
  await video.evaluate(v=>v.play());await video.evaluate(v=>{if(v.readyState<2)throw Error('Embedded source not ready');});
  await source.waitForFunction(()=>document.querySelectorAll('video').length===0&&document.querySelector('#player').contentDocument===null);
  const embeddedTab=await getTab(embedUrl);
  await cmd('activate',embeddedTab.id);
  await room.evaluate(()=>{window.watchEvents=[];});
  await cmd('marmalade-watch');
  try{
   await room.waitForFunction(()=>window.watchEvents.some(e=>e.type==='selection-ready'&&e.protocol===2),null,{timeout:25000});
   await room.waitForFunction(()=>document.querySelector('#internetLocalMirror')?.videoWidth===640,null,{timeout:40000});
  }catch(e){console.error('Native embedded Watch Together diagnostics',await room.evaluate(()=>({status:document.querySelector('#internetNotice').textContent,events:window.watchEvents})));throw e;}
  const embedded=await room.locator('#internetLocalMirror').evaluate(async v=>{
   const c=document.createElement('canvas');c.width=64;c.height=36;const cx=c.getContext('2d');
   const sample=()=>{cx.drawImage(v,0,0,64,36);return [...cx.getImageData(0,0,64,36).data];};
   const a=sample();await new Promise(r=>setTimeout(r,500));const b=sample();return {changed:a.filter((x,i)=>Math.abs(x-b[i])>12).length,audio:v.srcObject.getAudioTracks().length};
  });
  assert(embedded.changed>100,'Cross-origin native frame must decode moving video');assert.equal(embedded.audio,1);
  // Playback controls must target the selected frame, not the blank parent.
  const nativeRead=await room.evaluate(()=>new Promise((resolve,reject)=>{
   let id='embedded-read-'+Date.now();const timeout=setTimeout(()=>reject(Error('Embedded read timeout')),4000);
   function receive(e){if(e.source!==window||e.data?.source!=='minternet-marmalade'||e.data?.id!==id)return;clearTimeout(timeout);window.removeEventListener('message',receive);resolve(e.data);}
   window.addEventListener('message',receive);
   window.chrome.webview.postMessage(JSON.stringify({minternetMarmalade:1,action:'read',id,expectedUrl:'https://example.com/minternet-watch-embedded'}));
  }));
  assert.equal(nativeRead.ok,true);assert.equal(nativeRead.result.playing,true);assert(nativeRead.result.time>=0);
  console.log('PASS actual Minternet WebView2 cross-origin embedded Watch Here local moving video/audio and playback controls',embedded);
  await room.locator('#internetStopMirror').evaluate(b=>b.click());await room.waitForFunction(()=>!document.querySelector('#internetLocalMirror'));
  // The room removes its own video before asynchronous native cleanup.
  for(let i=0;i<16;i++){
   if(await video.evaluate(v=>!v.muted&&!v.paused))break;
   await new Promise(r=>setTimeout(r,250));
  }
  const before=await video.evaluate(v=>({time:v.currentTime,playing:!v.paused,muted:v.muted}));
  await new Promise(r=>setTimeout(r,700));
  const after=await video.evaluate(v=>({time:v.currentTime,playing:!v.paused,muted:v.muted}));
  assert(before.playing&&after.playing&&after.time>before.time&&!after.muted,'Original frame audio/playback must remain after stop');
  await source.context().unroute(framePattern);

 }finally{await roomBrowser?.close().catch(()=>{});rmSync(ext,{recursive:true,force:true});}
}
