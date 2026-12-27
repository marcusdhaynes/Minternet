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
const canvas=document.createElement('canvas');canvas.width=320;canvas.height=180;
const ctx=canvas.getContext('2d');
function frame(){
  const stamp=Math.floor(Date.now()/100)%256;
  ctx.fillStyle=stamp%2?'red':'blue';ctx.fillRect(0,0,320,180);
  for(let i=0;i<8;i++){
    ctx.fillStyle=stamp&(1<<i)?'white':'black';ctx.fillRect(i*40,100,40,80);
  }
}
frame();setInterval(frame,50);
const video=document.querySelector('video');const stream=canvas.captureStream(20);
const audio=new AudioContext(),destination=audio.createMediaStreamDestination(),tone=audio.createOscillator();
tone.frequency.value=440;tone.connect(destination);tone.start();
stream.addTrack(destination.stream.getAudioTracks()[0]);video.srcObject=stream;
video.play().catch(()=>{});
</script>`;
const server=http.createServer((req,res)=>{
  if(req.url==='/blank'){
    res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
    return res.end('<!doctype html><title>Unrelated blank synthetic tab</title><p>Blank non-video fixture.</p>');
  }
  if(req.url!=='/'){res.writeHead(404);return res.end();}
  res.writeHead(200,{'Content-Type':'text/html; charset=utf-8','Cache-Control':'no-store'});
  res.end(html);
});
server.listen(0,'127.0.0.1',()=>fs.writeFileSync(marker,'http://127.0.0.1:'+server.address().port+'/'));
