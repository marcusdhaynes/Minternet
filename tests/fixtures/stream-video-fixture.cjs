// Loopback-only video fixture. No copyrighted media, external network,
// downloaded content or credentials. Paint a changing clock into actual frames.
'use strict';
const http=require('node:http');
const fs=require('node:fs');
const marker=process.argv[2];
if(!marker||process.env.RUNNER_ENVIRONMENT!=='github-hosted')throw Error('Hosted CI synthetic fixture only');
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
  res.end(html);
});
server.listen(0,'127.0.0.1',()=>fs.writeFileSync(marker,'http://127.0.0.1:'+server.address().port+'/'));
