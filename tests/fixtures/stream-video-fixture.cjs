// Loopback-only video fixture. No copyrighted media, external network,
// downloaded content or credentials. Paint a changing clock into actual frames.
'use strict';
const http=require('node:http');
const fs=require('node:fs');
const marker=process.argv[2];
if(!marker||process.env.RUNNER_ENVIRONMENT!=='github-hosted')throw Error('Hosted CI synthetic fixture only');
const decoy=`<video id="decoy" muted autoplay playsinline width="32" height="24"></video><script>
const d=document.createElement("canvas");d.width=640;d.height=360;const p=d.getContext("2d");p.fillStyle="green";p.fillRect(0,0,640,360);
const tiny=document.getElementById("decoy");tiny.srcObject=d.captureStream(10);tiny.play().catch(()=>{});
setInterval(()=>{p.fillStyle="green";p.fillRect(0,0,640,360)},120);
</script>`;
const html=`<!doctype html><title>Minternet synthetic moving stream</title>
<video id="source" muted autoplay playsinline width="320" height="180" controls></video>
<script>
function stage(name){try{navigator.sendBeacon('/stage/'+name,'');}catch{}}
window.addEventListener('error',()=>stage('script-error'));
stage('script-started');
const canvas=document.createElement('canvas');canvas.width=320;canvas.height=180;
const ctx=canvas.getContext('2d');
let painted=0;
function frame(){
  const stamp=Math.floor(Date.now()/100)%256;
  // Alternate per paint, not wall-clock parity: hidden Chromium timers
  // may run every 1000 ms (10 stamp units, preserving clock parity).
  ctx.fillStyle=painted++%7<3?'red':'blue';ctx.fillRect(0,0,320,180);
  for(let i=0;i<8;i++){
    ctx.fillStyle=stamp&(1<<i)?'white':'black';ctx.fillRect(i*40,100,40,80);
  }
}
frame();setInterval(frame,50);
const video=document.querySelector('video');const stream=canvas.captureStream(20);
const audio=new AudioContext(),destination=audio.createMediaStreamDestination(),tone=audio.createOscillator();
tone.frequency.value=440;tone.connect(destination);tone.start();
stream.addTrack(destination.stream.getAudioTracks()[0]);video.srcObject=stream;
video.addEventListener('loadedmetadata',()=>stage('metadata-ready'));
video.addEventListener('playing',()=>stage('playing'));
document.addEventListener('visibilitychange',()=>stage(document.hidden?'source-hidden':'source-visible'));
stage(audio.state==='running'?'audio-running':'audio-suspended');
video.play().then(()=>stage('play-resolved')).catch(()=>stage('play-rejected'));
</script>`;
let requests=0;
const embedded=process.env.MINTERNET_STREAM_SMOKE_EMBEDDED==='1';
const spa=process.env.MINTERNET_STREAM_SMOKE_SPA==='1';
const format=process.env.MINTERNET_STREAM_SMOKE_FORMAT;
const layout=process.env.MINTERNET_STREAM_SMOKE_LAYOUT||'normal';
if(!['normal','fixed','absolute','masked','root'].includes(layout))throw Error('Unknown finite media fixture layout');
const finite=spa&&['url','mse','blob'].includes(format);
const bytes=finite?fs.readFileSync(process.env.MINTERNET_STREAM_SMOKE_FILE):null;
if(finite&&embedded)throw Error('Separate active-document format fixture required');
const finiteHtml=finite?`<!doctype html><title>Minternet synthetic finite SPA player</title>
<style>body{margin:0;background:#222;${layout==='root'?'width:1px;height:1px;overflow:hidden':''}} #host{position:${layout==='root'?'static':'relative'};width:${layout==='root'?1:720}px;height:${layout==='root'?1:440}px}
#shell{position:${layout==='normal'?'relative':'static'};width:${layout==='normal'?720:1}px;height:${layout==='normal'?440:1}px;overflow:hidden;${layout==='masked'?'clip-path:inset(0)':''}}
#source{display:block;position:${['fixed','masked'].includes(layout)?'fixed':'absolute'};width:640px;height:360px;left:0;top:0}</style>
<div id="host"><div id="shell"><video id="source" muted autoplay playsinline controls></video></div></div>
<script>
const video=document.getElementById('source'), mode=${JSON.stringify(format)};
function stage(name){try{navigator.sendBeacon('/stage/'+name,'');}catch{}}
window.addEventListener('error',()=>stage('script-error'));
const spare=document.createElement('div');spare.hidden=true;
for(let i=0;i<14000;i++)spare.append(document.createElement('span'));document.body.append(spare);
video.addEventListener('playing',()=>stage('playing'));
(async()=>{
 // Let the original document finish loading, then transition within the
 // same document, with no title change, before starting playback.
 await new Promise(r=>setTimeout(r,650));
 history.pushState({synthetic:true},'', '/watch');stage('spa-route-changed');
 if(mode==='url')video.src='/synthetic.webm';
 else{
   const response=await fetch('/synthetic.webm');
   if(!response.ok)throw Error('Generated fixture unavailable');
   if(mode==='blob')video.src=URL.createObjectURL(await response.blob());
   else{
     const data=await response.arrayBuffer();
     const ms=new MediaSource();
     video.src=URL.createObjectURL(ms);
     await new Promise((resolve,reject)=>{ms.addEventListener('sourceopen',()=>{
       try{
         const b=ms.addSourceBuffer('video/webm;codecs=vp9');
         b.addEventListener('updateend',()=>{ms.endOfStream();resolve()},{once:true});
         b.addEventListener('error',reject,{once:true});b.appendBuffer(data);
       }catch(e){reject(e);}
     },{once:true});});
   }
 }
 await video.play();stage('play-resolved');
 if(${JSON.stringify(layout)}!=='normal'){
   await new Promise(requestAnimationFrame);
   const box=video.getBoundingClientRect();
   const hit=document.elementFromPoint(Math.min(innerWidth-2,box.left+box.width/2),Math.min(innerHeight-2,box.top+box.height/2));
   stage(hit===video&&!video.paused&&video.readyState>=2?'layout-visible':'layout-not-visible');
 }
})().catch(()=>stage('play-rejected'));
</script>`:null;
let frameUrl=null;
const server=http.createServer((req,res)=>{
  if(req.method==='POST'&&req.url?.startsWith('/stage/')){
    const name=req.url.slice(7);
    const allowed=['script-started','script-error','metadata-ready','playing','source-hidden','source-visible','audio-running','audio-suspended','play-resolved','play-rejected','spa-route-changed','layout-visible','layout-not-visible'];
    if(allowed.includes(name)&&requests++<32)fs.appendFileSync(marker+'.requests','source '+name+'\n');
    res.writeHead(204);return res.end();
  }
  if(requests++<32)fs.appendFileSync(marker+'.requests',req.url==='/'?'video request\n':req.url==='/blank'?'blank request\n':'other request\n');
  if(finite&&req.url==='/synthetic.webm'){
    let from=0,to=bytes.length-1,status=200;
    const range=/^bytes=(\d+)-(\d*)$/.exec(req.headers.range||'');
    if(range){from=Number(range[1]);to=Math.min(to,range[2]?Number(range[2]):to);status=206;}
    if(from>to){res.writeHead(416,{'Content-Range':'bytes */'+bytes.length});return res.end();}
    const headers={'Content-Type':'video/webm','Accept-Ranges':'bytes','Content-Length':to-from+1,'Cache-Control':'no-store'};
    if(status===206)headers['Content-Range']='bytes '+from+'-'+to+'/'+bytes.length;
    res.writeHead(status,headers);return res.end(bytes.subarray(from,to+1));
  }
  if(req.url==='/blank'){
    res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
    return res.end('<!doctype html><title>Unrelated blank synthetic tab</title><p>Blank non-video fixture.</p>');
  }
  if(req.url!=='/'){res.writeHead(404);return res.end();}
  res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
  if(finite)return res.end(finiteHtml);
  if(embedded)return res.end('<!doctype html><title>Minternet cross-origin embedded stream</title>'+decoy+'<iframe allow="autoplay" src="'+frameUrl+'" width="400" height="240"></iframe>');
  res.end(html+decoy);
});
function listenMain(){server.listen(0,'127.0.0.1',()=>fs.writeFileSync(marker,'http://127.0.0.1:'+server.address().port+'/'));}
if(embedded){
  const frameServer=http.createServer((req,res)=>{
    if(req.method==='POST'&&req.url?.startsWith('/stage/')){
      const name=req.url.slice(7);
      if(/^[a-z-]{1,64}$/.test(name)&&requests++<32)fs.appendFileSync(marker+'.requests','frame '+name+'\n');
      res.writeHead(204);return res.end();
    }
    if(req.url!=='/frame'){res.writeHead(404);return res.end();}
    fs.appendFileSync(marker+'.requests','cross-origin video frame requested\n');
    res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});res.end(html);
  });
  frameServer.listen(0,'127.0.0.1',()=>{frameUrl='http://127.0.0.1:'+frameServer.address().port+'/frame';listenMain();});
}else listenMain();
