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
let frameUrl=null;
const server=http.createServer((req,res)=>{
  if(req.method==='POST'&&req.url?.startsWith('/stage/')){
    const name=req.url.slice(7);
    const allowed=['script-started','script-error','metadata-ready','playing','source-hidden','source-visible','audio-running','audio-suspended','play-resolved','play-rejected'];
    if(allowed.includes(name)&&requests++<32)fs.appendFileSync(marker+'.requests','source '+name+'\n');
    res.writeHead(204);return res.end();
  }
  if(requests++<32)fs.appendFileSync(marker+'.requests',req.url==='/'?'video request\n':req.url==='/blank'?'blank request\n':'other request\n');
  if(req.url==='/blank'){
    res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
    return res.end('<!doctype html><title>Unrelated blank synthetic tab</title><p>Blank non-video fixture.</p>');
  }
  if(req.url!=='/'){res.writeHead(404);return res.end();}
  res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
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
