import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {chromium} from 'playwright';
import {execFileSync} from 'node:child_process';
import {readFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const cdp=process.env.MINTERNET_AUDIO_CDP;
assert.match(cdp||'',/^http:\/\/127\.0\.0\.1:\d+$/);
const temp=mkdtempSync(join(tmpdir(),'minternet-audio-test-')),mp4=join(temp,'synthetic.mp4');
function wav(amplitude){
 const sr=48000,b=Buffer.alloc(44+sr*2*4);
 b.write('RIFF');b.writeUInt32LE(b.length-8,4);b.write('WAVEfmt ',8);b.writeUInt32LE(16,16);b.writeUInt16LE(1,20);b.writeUInt16LE(1,22);b.writeUInt32LE(sr,24);b.writeUInt32LE(sr*2,28);b.writeUInt16LE(2,32);b.writeUInt16LE(16,34);b.write('data',36);b.writeUInt32LE(b.length-44,40);
 for(let i=0;i<sr*4;i++)b.writeInt16LE(Math.round(32767*amplitude*Math.sin(2*Math.PI*440*i/sr)),44+i*2);
 return b;
}
const quiet=wav(.025),loud=wav(.8);
const proofScript=`
  const original=AudioNode.prototype.connect,make=AudioContext.prototype.createMediaElementSource;
  let analyser,connections=0;
  AudioContext.prototype.createMediaElementSource=function(media){connections++; return make.call(this,media)};
  AudioNode.prototype.connect=function(target,...args){
    if(target===this.context.destination){
      analyser ||= this.context.createAnalyser(); analyser.fftSize=2048;
      original.call(this,analyser);
    }
    return original.call(this,target,...args);
  };
  window.player=()=>document.querySelector("audio,video")||document.querySelector("#shadowHost")?.shadowRoot.querySelector("audio,video");
  window.measure=()=>{const pcm=new Float32Array(2048);analyser?.getFloatTimeDomainData(pcm);
    return {rms:Math.sqrt(pcm.reduce((a,v)=>a+v*v,0)/pcm.length),peak:Math.max(...pcm.map(Math.abs)),connections,paused:window.player()?.paused,time:window.player()?.currentTime};};
  document.querySelector('#play').onclick=()=>window.player().play();
  document.querySelector('#pause').onclick=()=>window.player().pause();
`;
let a,b,browser;
const start=server=>new Promise((r,j)=>{server.once('error',j);server.listen(0,'127.0.0.1',r)});
const close=server=>server&&new Promise(r=>{server.close(r);server.closeAllConnections()});
const delay=ms=>new Promise(r=>setTimeout(r,ms));
const server=(other,video)=>createServer((req,res)=>{
 const path=new URL(req.url,'http://127.0.0.1').pathname;
 if(path==='/quiet.wav'||path==='/loud.wav'||path==='/synthetic.mp4'){
   const bytes=path==='/quiet.wav'?quiet:path==='/loud.wav'?loud:video;
   const type=path.endsWith('.mp4')?'video/mp4':'audio/wav';
   const range=/^bytes=(\d+)-(\d*)$/.exec(req.headers.range||'');
   if(range){const start=+range[1],end=Math.min(range[2]?+range[2]:bytes.length-1,bytes.length-1);if(start>end){res.writeHead(416);res.end();return;}res.writeHead(206,{'content-type':type,'content-range':`bytes ${start}-${end}/${bytes.length}`,'accept-ranges':'bytes','content-length':end-start+1});res.end(bytes.subarray(start,end+1));}
   else{res.writeHead(200,{'content-type':type,'content-length':bytes.length,'accept-ranges':'bytes'});res.end(bytes);}
   return;
 }
 res.writeHead(200,{'content-type':'text/html; charset=utf-8','cache-control':'no-store'});
 if(path==='/frame'){res.end(`<button id="reloadFrame" onclick="document.querySelector('iframe').src+='?new=1'">Reload player</button><iframe width="500" height="270" allow="autoplay" src="${other()}/video"></iframe>`);return;}
 if(path==='/cors'){res.end(`<audio src="${other()}/quiet.wav" preload="auto" loop controls></audio><button id="play">Play</button><button id="pause">Pause</button><script>document.querySelector('audio').volume=.2;</script><script>${proofScript}</script>`);return;}
 if(path==='/shadow'){res.end(`<!doctype html><title>Open shadow audio fixture</title><div id="shadowHost"></div><button id="play">Play</button><button id="pause">Pause</button><script>const root=document.querySelector('#shadowHost').attachShadow({mode:'open'});root.innerHTML='<audio controls loop preload="auto" src="/quiet.wav"></audio>';</script><script>${proofScript}</script>`);return;}
 const tag=path==='/video'?'video':'audio',src=path==='/video'?'/synthetic.mp4':path==='/loud'?'/loud.wav':'/quiet.wav';
 res.end(`<!doctype html><title>Minternet synthetic audio fixture</title><${tag} src="${src}" preload="auto" controls loop style="width:300px"></${tag}><button id="play">Play</button><button id="pause">Pause</button><script>${proofScript}</script>`);
});
try{
 execFileSync('ffmpeg',['-hide_banner','-loglevel','error','-f','lavfi','-i','color=c=green:size=160x120:rate=24','-f','lavfi','-i','sine=frequency=440:sample_rate=48000','-af','volume=0.20','-t','4','-c:v','libx264','-pix_fmt','yuv420p','-c:a','aac','-movflags','+faststart','-y',mp4],{timeout:40000});
 const video=readFileSync(mp4);a=server(()=>`http://127.0.0.1:${b.address().port}`,video);b=server(()=>`http://127.0.0.1:${a.address().port}`,video);await Promise.all([start(a),start(b)]);
 const base=`http://127.0.0.1:${a.address().port}`,embedded=`http://127.0.0.1:${b.address().port}`;
 browser=await chromium.connectOverCDP(cdp,{timeout:30000});
 const pages=()=>browser.contexts().flatMap(c=>c.pages());
 let chrome,site;const deadline=Date.now()+45000;
 while(Date.now()<deadline){
   for(const p of pages()){if(await p.locator('#volumeSlider').count().catch(()=>0))chrome=p;else if(p.url().startsWith('https://example.com'))site=p;}
   if(chrome&&site)break;await delay(250);
 }
 assert(chrome&&site,'Native chrome and native site WebView2 must both exist');
 // Use the real chrome control and its persisted setting, not the web page
 // amplifier API. Max setting is hidden until Settings; dispatch its normal event.
 await chrome.evaluate(()=>{const max=document.querySelector('#volumeMax');max.value='600';max.dispatchEvent(new Event('change',{bubbles:true}));});
 async function volume(n){
  await chrome.locator('#volumeButton').press('F2');
  await chrome.locator('#volumeNumber').fill(String(n));
  await chrome.locator('#volumeNumber').press('Enter');
  assert.equal(await chrome.locator('#volumeValue').textContent(),n+'%');await delay(700);
 }
 async function measure(frame){return frame.evaluate(()=>window.measure())}
 async function sample(frame){await delay(500);const value=await measure(frame);assert(Number.isFinite(value.rms)&&Number.isFinite(value.peak));return value;}
 async function play(frame){await frame.locator('#play').click();await frame.waitForFunction(()=>!window.player().paused&&window.player().currentTime>0.1);}
 async function verify(frame,label){
  await play(frame);await volume(50);const half=await sample(frame);
  await volume(100);const full=await sample(frame);
  assert(full.rms>.005&&half.rms/full.rms>.42&&half.rms/full.rms<.58,JSON.stringify({label,half,full}));
  const values={half,full};
  for(const n of [200,300,600]){await volume(n);values[n]=await sample(frame);}
  assert(values[200].rms>full.rms*2&&values[300].rms>values[200].rms*1.15&&values[600].rms>values[300].rms*1.15,JSON.stringify({label,values}));
  assert(values[600].peak<.85&&values[600].connections===1,JSON.stringify({label,values}));
  await volume(0);assert((await sample(frame)).rms<.001,label+' mute PCM was not silent');
  await volume(600);await frame.locator('#pause').click();assert((await sample(frame)).rms<.001,label+' pause PCM was not silent');
  await play(frame);assert((await sample(frame)).rms>values[300].rms,label+' resumed audio did not retain gain');
  await volume(100);const final=await sample(frame);assert(Math.abs(final.rms/full.rms-1)<.12&&final.connections===1,JSON.stringify({label,full,final}));
  console.log('PASS real WebView2 PCM and repeated toolbar changes',label,JSON.stringify(values));
 }
 // Direct ordinary audio and cross-origin embedded video with real decoders.
 await site.goto(base+'/audio');await verify(site,'direct audio');
 await site.goto(base+'/shadow');await verify(site,'open-shadow audio');
 await site.goto(base+'/frame');
 let child=site.frames().find(f=>f.url().startsWith(embedded+'/video'));
 if(!child){await site.frameLocator('iframe').locator('#play').waitFor();child=site.frames().find(f=>f.url().startsWith(embedded+'/video'));}
 assert(child,'Cross-origin frame absent');await verify(child,'cross-origin video');
 await volume(600);
 for(let reload=1;reload<=3;reload++){
   await site.locator('#reloadFrame').click();await delay(800);
   child=site.frames().find(f=>f.url().startsWith(embedded+'/video'));await play(child);const reloaded=await sample(child);
   assert(reloaded.rms>.12&&reloaded.connections===1,JSON.stringify({reload,reloaded}));
   console.log('PASS iframe navigation preserved current gain',reload,reloaded);
 }
 await volume(100);await site.goto(base+'/loud');await play(site);await volume(600);const ceiling=await sample(site);
 assert(ceiling.rms>.05&&ceiling.peak<.85&&ceiling.connections===1,JSON.stringify(ceiling));
 console.log('PASS loud input soft peak guard',ceiling);
 await volume(100);
 await site.goto(base+'/cors');await play(site);await volume(600);
 assert.equal(await site.evaluate(()=>window.player().volume),1);
 assert.equal((await sample(site)).connections,0,'Unsafe cross-origin source must not be attached to a DSP graph');
 await volume(100);
 assert.equal(await site.evaluate(()=>window.player().volume),.2);
 assert(await site.evaluate(()=>window.player().currentTime>0&&!window.player().paused));
 console.log('PASS restricted-CORS playback retained, ordinary media headroom only, original volume restored');
 await site.goto(base+'/loud');await play(site);
 // Open a second tab using genuine chrome, exercise background setting, then
 // resume the existing tab after selecting it via the trusted chrome.
 await chrome.locator('#newTab').click();await chrome.locator('#address').fill(base+'/audio?second=1');await chrome.locator('#address').press('Enter');
 let second;for(let i=0;i<40&&!second;i++){second=pages().find(p=>p!==site&&p.url().startsWith(base+'/audio?second=1'));if(!second)await delay(250);}
 assert(second,'Second actual native tab did not load');await play(second);await volume(200);
 assert((await sample(second)).rms>.04,'Second actual native tab did not boost');
 assert((await sample(site)).rms>.05,'Background tab audio unexpectedly interrupted');
 console.log('PASS real second-tab playback and background volume');
}finally{await browser?.close().catch(()=>{});await close(a);await close(b);rmSync(temp,{recursive:true,force:true});}
