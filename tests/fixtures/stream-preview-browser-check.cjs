const {chromium}=require('playwright');
const fs=require('fs');const path=require('path');const assert=require('assert/strict');
const root=path.resolve(__dirname,'../..');
const capture=fs.readFileSync(path.join(root,'native/desktop/src-tauri/src/stream_media_capture.js'),'utf8');
const receiver=fs.readFileSync(path.join(root,'ui/stream-preview.js'),'utf8');
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.MINTERNET_TEST_CHROMIUM,headless:true,args:['--no-sandbox','--disable-gpu','--autoplay-policy=no-user-gesture-required']});
 try{
 const context=await browser.newContext();
 const source=await context.newPage();const mini=await context.newPage();
 await source.setContent('<video id="source" muted playsinline autoplay width="320" height="180"></video>');
 await source.evaluate(async()=>{
   const c=document.createElement('canvas');c.width=320;c.height=180;const x=c.getContext('2d');
   const tick=()=>{const n=Math.floor(Date.now()/100)%256;x.fillStyle=n%2?'red':'blue';x.fillRect(0,0,320,180);for(let i=0;i<8;i++){x.fillStyle=n&(1<<i)?'white':'black';x.fillRect(i*40,100,40,80);}};
   tick();setInterval(tick,50);const v=document.getElementById('source');const stream=c.captureStream(20);const audio=new AudioContext();const dest=audio.createMediaStreamDestination();const tone=audio.createOscillator();tone.frequency.value=440;tone.connect(dest);tone.start();await audio.resume();stream.addTrack(dest.stream.getAudioTracks()[0]);v.srcObject=stream;await v.play();
 });
 await source.waitForFunction(()=>document.getElementById('source').readyState>=2);
 const key='abcdefghijklmnopqrstuvwxyzABCDEF';
 const request=(op,k=key)=>source.evaluate(({op,k,capture})=>(new Function('return ('+capture+')'))()(op,k,location.href),{op,k,capture});
 assert.equal((await request('probe')).playing,true);
 const selected=await request('start');console.log('source',selected);assert.ok(selected.mime,JSON.stringify(selected));
 await mini.setContent('<video id="live" muted autoplay width="320" height="180"></video>');
 await mini.exposeFunction('nativeCommand',async(name,value)=>{const r=await request(name==='stream-media-poll'?'poll':'stop',value.key);if(r.error)throw Error(r.error);return r;});
 await mini.addScriptTag({content:receiver});
 await mini.evaluate(({key,mime})=>{
   const v=document.getElementById('live');const c=document.createElement('canvas');c.width=320;c.height=180;const x=c.getContext('2d',{willReadFrequently:true});
   window.proof={stamps:[],lags:[],colors:[],statuses:[]};
   window.session=MinternetStreamPreview.start(v,{key,mime},{command:window.nativeCommand,onStatus:s=>proof.statuses.push(s),onFrame:()=>{
      x.drawImage(v,0,0,320,180);
      let n=0;for(let i=0;i<8;i++){const p=x.getImageData(i*40+20,140,1,1).data;if(p[0]+p[1]+p[2]>400)n|=1<<i;}
      const color=x.getImageData(20,20,1,1).data;
      proof.stamps.push(n);proof.lags.push((Math.floor(Date.now()/100)%256-n+256)%256*100);proof.colors.push(color[0]>color[2]?'red':'blue');
   }});
 },{key,mime:selected.mime});
 await mini.waitForFunction(()=>new Set(proof.stamps).size>=8&&new Set(proof.colors).size===2,{timeout:20000});
 const evidence=await mini.evaluate(()=>({frames:proof.stamps.length,distinct:new Set(proof.stamps).size,colors:[...new Set(proof.colors)],lags:proof.lags,statuses:proof.statuses,muted:document.getElementById('live').muted}));
 assert.equal(evidence.muted,true);assert.ok(Math.max(...evidence.lags)<3000,JSON.stringify(evidence));
 console.log('real rendered video',JSON.stringify(evidence));
 const wrong=await request('poll','ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ');assert.ok(wrong.error);
 await mini.evaluate(()=>session.stop());
 await new Promise(r=>setTimeout(r,300));
 assert.ok((await request('poll')).error);
 assert.deepEqual(await source.evaluate(()=>({paused:document.getElementById('source').paused,audio:document.getElementById('source').srcObject.getAudioTracks()[0].readyState,video:document.getElementById('source').srcObject.getVideoTracks()[0].readyState})),{paused:false,audio:'live',video:'live'});
 const frameTime=await source.evaluate(()=>document.getElementById('source').currentTime);
 await source.waitForFunction(t=>document.getElementById('source').currentTime>t+.15,frameTime);
 console.log('source playback and audio track unchanged, stop releases stream');
 }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
