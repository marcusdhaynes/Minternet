// Manual real Chromium qualification (generated media only). Set STREAM_CHROMIUM
// to an installed Chromium path, and STREAM_BASELINE=1 to test the parent revision.
// The simulated native eval bridge resolves in the exact selected document.
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import {execFileSync} from 'node:child_process';
import http from 'node:http';
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
const require=createRequire(import.meta.url),{chromium}=require('playwright');
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const read=p=>process.env.STREAM_BASELINE==='1'?execFileSync('git',['show',(process.env.STREAM_BASELINE_REF||'e790cb3800b7ece9013618fa19458f7923227aa9')+':'+p],{cwd:root,encoding:'utf8'}):readFileSync(path.join(root,p),'utf8');
const capture=read('native/desktop/src-tauri/src/stream_media_capture.js');
const player=read('ui/stream-preview.js');
const key='abcdefghijklmnopqrstuvwxyzABCDEF';
const sourceHtml=`<video autoplay muted playsinline></video><script>
const video=document.querySelector('video'),canvas=document.createElement('canvas');
canvas.width=320;canvas.height=180;
const g=canvas.getContext('2d'),stream=canvas.captureStream(25);
const audio=new AudioContext(),d=audio.createMediaStreamDestination(),tone=audio.createOscillator();
tone.connect(d);tone.start();stream.addTrack(d.stream.getAudioTracks()[0]);
let paints=0;
function draw(){
  const stamp=Math.floor(Date.now()/20)%65536;
  g.fillStyle=paints++%8<4?'red':'blue';g.fillRect(0,0,320,180);
  for(let i=0;i<16;i++){g.fillStyle=stamp&(1<<i)?'white':'black';g.fillRect(i*20,95,20,85)}
}
draw();setInterval(draw,40);video.srcObject=stream;video.play();
</script>`;
const finite=process.env.STREAM_FINITE_FILE?readFileSync(process.env.STREAM_FINITE_FILE):null;
const listen=handler=>new Promise(resolve=>{const server=http.createServer(handler);server.listen(0,'127.0.0.1',()=>resolve(server));});
const child=await listen((_,res)=>{res.setHeader('Content-Type','text/html');res.end(sourceHtml);});
const server=await listen((req,res)=>{
  if(req.url==='/synthetic.webm'&&finite){
    const match=/^bytes=(\d+)-(\d*)$/.exec(req.headers.range||'');
    if(match){
      const from=Number(match[1]),to=Math.min(finite.length-1,match[2]?Number(match[2]):finite.length-1);
      if(from>to){res.writeHead(416);return res.end();}
      res.writeHead(206,{'Content-Type':'video/webm','Accept-Ranges':'bytes','Content-Range':`bytes ${from}-${to}/${finite.length}`,'Content-Length':to-from+1});
      return res.end(finite.subarray(from,to+1));
    }
    res.writeHead(200,{'Content-Type':'video/webm','Accept-Ranges':'bytes','Content-Length':finite.length});return res.end(finite);
  }
  res.setHeader('Content-Type','text/html');
  if(req.url==='/finite')return res.end('<video src="/synthetic.webm" autoplay muted playsinline></video>');
  res.end(req.url==='/embed'?'<iframe allow="autoplay" src="http://127.0.0.1:'+child.address().port+'/"></iframe>':
    req.url==='/player'?'<video muted playsinline width="320" height="180"></video>':sourceHtml);
});
const base='http://127.0.0.1:'+server.address().port;
const browser=await chromium.launch({headless:true,executablePath:process.env.STREAM_CHROMIUM||undefined,
  args:['--no-sandbox','--autoplay-policy=no-user-gesture-required','--disable-dev-shm-usage','--disable-backgrounding-occluded-windows']});
try{
 for(const embedded of process.env.STREAM_FINITE_ONLY==='1'?[]:process.env.STREAM_EMBEDDED_ONLY==='1'?[true]:[false,true]){
  const context=await browser.newContext(),source=await context.newPage(),receiver=await context.newPage();
  try{
   await source.goto(base+(embedded?'/embed':'/'));
   const frame=embedded?source.frames().find(f=>f!==source.mainFrame()):source.mainFrame();
   await frame.waitForFunction(()=>{const v=document.querySelector('video');return v&&!v.paused&&v.readyState>=2;});
   const call=(op,command)=>frame.evaluate(({capture,key,op,embedded,command})=>
     (0,eval)('('+capture+')')(op,key,location.href,embedded,command),{capture,key,op,embedded,command});
   assert.equal((await call('probe')).playing,true);
   const selection=await call('start');assert.ok(selection.mime,JSON.stringify(selection));
   await receiver.goto(base+'/player');await receiver.bringToFront();
   let polls=0,stalls=0,origin=Date.now();
   await receiver.exposeFunction('bridge',async(name,value)=>{
     const op=name.slice('stream-media-'.length);
     if(op==='poll'){
       polls++;
       // Known deterministic IPC intermittency; no external network.
       if(stalls<2&&Date.now()-origin>[4000,9000][stalls]){stalls++;await new Promise(r=>setTimeout(r,400));}
       else await new Promise(r=>setTimeout(r,12));
     }
     const r=await call(op,op==='control'?value:null);
     if(r.error)throw Error(r.error);return r;
   });
   await receiver.addScriptTag({content:player});
   await receiver.evaluate(({key,selection})=>{
      const video=document.querySelector('video'),canvas=document.createElement('canvas');
      canvas.width=320;canvas.height=180;const ctx=canvas.getContext('2d',{willReadFrequently:true});
      const result={frames:[],errors:[],state:null,lastStamp:null};
      window.report=result;
      window.session=MinternetStreamPreview.start(video,{key,...selection},{
       command:(name,value)=>bridge(name,value),
       onStatus:message=>{if(message)result.errors.push(message);},
       onControlError:message=>result.errors.push(message),
       onState:state=>result.state=state,
       onFrame:()=>{
        ctx.drawImage(video,0,0,320,180);
        const color=ctx.getImageData(20,20,1,1).data;if(Math.abs(color[0]-color[2])<80)return;
        let stamp=0;for(let i=0;i<16;i++){const p=ctx.getImageData(i*20+10,150,1,1).data;if(p[0]+p[1]+p[2]>400)stamp|=1<<i;}
        if(stamp===result.lastStamp)return;result.lastStamp=stamp;
        const now=Date.now(),lag=(Math.floor(now/20)%65536-stamp+65536)%65536*20;
        result.frames.push({now,lag});
       }
      });
   },{key,selection});
   await receiver.waitForFunction(()=>report.frames.length>=8,{timeout:20000});
   await receiver.waitForTimeout(14000);
   const metrics=await receiver.evaluate(()=>{
    const f=report.frames.slice(4),sorted=f.map(v=>v.lag).sort((a,b)=>a-b);
    return {frames:f.length,median:sorted[Math.floor(sorted.length/2)],p95:sorted[Math.floor(sorted.length*.95)],
      maximum:sorted.at(-1),maxGap:Math.max(...f.slice(1).map((v,i)=>v.now-f[i].now)),errors:report.errors};
   });
   assert.equal(stalls,2);
   console.log(JSON.stringify({embedded,baseline:process.env.STREAM_BASELINE==='1',stalls,polls,...metrics}));
   assert.ok(metrics.frames>=50&&metrics.p95<=1200&&metrics.maximum<=2200&&metrics.maxGap<=2500,JSON.stringify(metrics));
   assert.deepEqual(metrics.errors,[]);
   // Exercise original source controls, not just mirrored decoder.
   const ctl=(action,value)=>receiver.evaluate(async({action,value})=>session.control(action,value),{action,value});
   await ctl('pause');assert.equal(await frame.evaluate(()=>document.querySelector('video').paused),true);
   await ctl('mute',false);assert.equal(await frame.evaluate(()=>document.querySelector('video').muted),false);
   await ctl('volume',.35);assert.equal(await frame.evaluate(()=>document.querySelector('video').volume),.35);
   await ctl('mute',true);await ctl('volume',1);await ctl('play');
   assert.equal(await frame.evaluate(()=>document.querySelector('video').paused),false);
   const before=await receiver.evaluate(()=>report.frames.length);
   await receiver.waitForFunction(n=>report.frames.length>=n+12,before,{timeout:12000});
   const stop=await call('stop');assert.equal(stop.sourcePlaying,true);assert.equal(stop.tracksStopped,true);
   await receiver.evaluate(()=>session.stop(false));
   console.log(JSON.stringify({embedded,controls:true,resumed:true,cleanup:true}));
  }finally{await context.close();}
 }
 if(finite){
   const context=await browser.newContext(),source=await context.newPage(),receiver=await context.newPage();
   try{
     await source.goto(base+'/finite');
     await source.waitForFunction(()=>{const v=document.querySelector('video');return v&&!v.paused&&v.readyState>=2&&v.seekable.length>0;});
     const call=(op,command)=>source.evaluate(({capture,key,op,command})=>
       (0,eval)('('+capture+')')(op,key,location.href,false,command),{capture,key,op,command});
     assert.equal((await call('probe')).playing,true);
     const selection=await call('start');assert.ok(selection.mime);
     await receiver.goto(base+'/player');await receiver.bringToFront();
     await receiver.exposeFunction('bridge',async(name,value)=>{
       const op=name.slice('stream-media-'.length),r=await call(op,op==='control'?value:null);
       if(r.error)throw Error(r.error);return r;
     });
     await receiver.addScriptTag({content:player});
     await receiver.evaluate(({key,selection})=>{
       window.report={frames:0,errors:[],state:null};
       window.session=MinternetStreamPreview.start(document.querySelector('video'),{key,...selection},{
         command:(name,value)=>bridge(name,value),onStatus:v=>{if(v)report.errors.push(v)},
         onControlError:v=>report.errors.push(v),onState:v=>report.state=v,onFrame:()=>report.frames++
       });
     },{key,selection});
     await receiver.waitForFunction(()=>report.frames>15&&report.state?.seekEnd>15);
     const before=await receiver.evaluate(()=>report.frames);
     await receiver.evaluate(()=>session.control('seek',12));
     await source.waitForFunction(()=>document.querySelector('video').currentTime>=12);
     await receiver.waitForFunction(n=>report.frames>=n+20,before);
     const report=await receiver.evaluate(()=>window.report);
     assert.deepEqual(report.errors,[]);
     assert.ok(report.state.currentTime>=12);
     const stopped=await call('stop');assert.equal(stopped.sourcePlaying,true);assert.equal(stopped.tracksStopped,true);
     await receiver.evaluate(()=>session.stop(false));
     console.log(JSON.stringify({finiteSeek:true,sourceTime:report.state.currentTime,decodedFramesAfterSeek:report.frames-before,cleanup:true}));
   }finally{await context.close();}
 }
}finally{await browser.close();server.close();child.close();}
