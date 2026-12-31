// Real Chromium compatibility test, original silent generated media only.
// Run with STREAM_CHROMIUM and STREAM_FINITE_FILE pointing to local fixtures.
'use strict';
const {chromium}=require('playwright');
const fs=require('node:fs'),path=require('node:path'),http=require('node:http'),assert=require('node:assert/strict');
const capture=fs.readFileSync(path.join(__dirname,'../native/desktop/src-tauri/src/stream_media_capture.js'),'utf8');
const receiver=fs.readFileSync(path.join(__dirname,'../ui/stream-preview.js'),'utf8');
const bytes=fs.readFileSync(process.env.STREAM_FINITE_FILE);
const server=http.createServer((req,res)=>{
 if(req.url==='/sample.webm'){
    let from=0,to=bytes.length-1,status=200;
    const range=/^bytes=(\d+)-(\d*)$/.exec(req.headers.range||'');
    if(range){from=Number(range[1]);to=Math.min(to,range[2]?Number(range[2]):to);status=206;}
    if(from>to){res.writeHead(416,{'content-range':'bytes */'+bytes.length});return res.end();}
    const headers={'content-type':'video/webm','accept-ranges':'bytes','content-length':to-from+1};
    if(status===206)headers['content-range']='bytes '+from+'-'+to+'/'+bytes.length;
    res.writeHead(status,headers);return res.end(bytes.subarray(from,to+1));
 }
 res.writeHead(200,{'content-type':'text/html'});
 res.end('<!doctype html><title>Synthetic format test</title><div id="holder"></div>');
});
(async()=>{
 await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
 const base='http://127.0.0.1:'+server.address().port;
 const browser=await chromium.launch({headless:true,executablePath:process.env.STREAM_CHROMIUM,args:['--no-sandbox','--disable-dev-shm-usage','--autoplay-policy=no-user-gesture-required']});
 try{
  for(const mode of ['url','blob','mse']){
   const context=await browser.newContext();
   // This fixture must never fetch a real video, music, or user data.
   await context.route('**/*',route=>new URL(route.request().url()).origin===base?route.continue():route.abort());
   const source=await context.newPage(),mini=await context.newPage();
   try{
    await source.goto(base+'/');
    await source.evaluate(async mode=>{
      const holder=document.getElementById('holder');
      const video=document.createElement('video');video.id='source';video.muted=true;video.autoplay=true;
      video.style.cssText='width:640px;height:360px;display:block';
      // The actual SPA route is different from the initial cached URL.
      history.pushState({},'', '/watch');
      const shell=mode==='blob'?holder.attachShadow({mode:'open'}):holder;
      shell.append(video);
      const spare=document.createElement('div');spare.hidden=true;
      for(let i=0;i<14000;i++)spare.append(document.createElement('span'));
      document.body.append(spare);
      if(mode==='url')video.src='/sample.webm';
      else if(mode==='blob')video.src=URL.createObjectURL(await (await fetch('/sample.webm')).blob());
      else{
        const data=await (await fetch('/sample.webm')).arrayBuffer(),ms=new MediaSource();
        video.src=URL.createObjectURL(ms);
        await new Promise((resolve,reject)=>ms.addEventListener('sourceopen',()=>{
          const buffer=ms.addSourceBuffer('video/webm;codecs=vp9');
          buffer.addEventListener('updateend',()=>{ms.endOfStream();resolve()},{once:true});
          buffer.addEventListener('error',reject,{once:true});buffer.appendBuffer(data);
        },{once:true}));
      }
      await video.play();
    },mode);
    const key='abcdefghijklmnopqrstuvwxyzABCDEF';
    const live=source.url();
    assert.equal(live,base+'/watch');
    const invoke=(op,command,k=key,url=live)=>source.evaluate(({capture,op,k,url,command})=>
      (0,eval)('('+capture+')')(op,k,url,false,command),{capture,op,k,url,command});
    // The document-bound trust check must remain strict for a stale URL.
    assert.match((await invoke('probe',null,'',base+'/')).error,/navigated/);
    const probe=await invoke('probe');
    assert.equal(probe.playing,true,JSON.stringify(probe));
    assert.equal(probe.area,640*360);
    const selection=await invoke('start');assert.ok(selection.mime,JSON.stringify(selection));
    await mini.goto(base+'/mini');
    await mini.exposeFunction('bridge',async(name,value)=>{
      const op=name.slice('stream-media-'.length);
      const result=await invoke(op,op==='control'?value:null,value.key);
      if(result.error)throw Error(result.error);
      return result;
    });
    await mini.addScriptTag({content:receiver});
    await mini.evaluate(({key,selection})=>{
      const video=document.createElement('video');video.muted=true;video.autoplay=true;
      document.body.append(video);
      const c=document.createElement('canvas');c.width=320;c.height=180;
      const x=c.getContext('2d',{willReadFrequently:true});
      window.proof={stamps:[],colors:[],status:[],state:null};
      window.session=MinternetStreamPreview.start(video,{key,...selection},{
        command:(name,value)=>bridge(name,value),
        onState:s=>proof.state=s,onStatus:s=>{if(s)proof.status.push(s);},
        onFrame:()=>{
          x.drawImage(video,0,0,320,180);
          const p=x.getImageData(20,20,1,1).data;
          if(Math.abs(p[0]-p[2])<80)return;
          let stamp=0;
          for(let i=0;i<8;i++){const a=x.getImageData(i*40+20,140,1,1).data;if(a[0]+a[1]+a[2]>400)stamp|=1<<i;}
          proof.stamps.push(stamp);proof.colors.push(p[0]>p[2]?'red':'blue');
        }
      });
    },{key,selection});
    await mini.waitForFunction(()=>new Set(proof.stamps).size>=10&&new Set(proof.colors).size===2,null,{timeout:20000});
    const before=await mini.evaluate(()=>({distinct:new Set(proof.stamps).size,colors:new Set(proof.colors).size}));
    assert.ok(before.distinct>=10&&before.colors===2);
    const ctl=(action,value)=>invoke('control',{action,value});
    assert.equal((await ctl('pause')).state.paused,true);
    const seek=await ctl('seek',15);assert.equal(seek.ok,true,JSON.stringify(seek));
    await mini.waitForFunction(()=>proof.state&&Math.abs(proof.state.currentTime-15)<.5,null,{timeout:8000});
    assert.equal((await ctl('volume',.35)).state.volume,.35);
    assert.equal((await ctl('play')).state.paused,false);
    const previous=await mini.evaluate(()=>proof.stamps.length);
    await mini.waitForFunction(n=>proof.stamps.length>=n+8,previous,{timeout:15000});
    const ended=await invoke('stop');assert.equal(ended.tracksStopped,true);assert.equal(ended.sourcePlaying,true);
    const location=await source.evaluate(mode=>{
      const video=(mode==='blob'?document.getElementById('holder').shadowRoot:document).querySelector('video');
      video.disablePictureInPicture=true;return {url:location.href,paused:video.paused};
    },mode);
    assert.equal(location.paused,false);
    const denied=await invoke('probe',null,'');
    assert.equal(denied.playing,false);assert.equal(denied.reason,'restricted');
    console.log('PASS actual Chromium '+mode+' active SPA/visible discovery, '+before.distinct+' rendered stamps, seek/media controls, resumed frame decoding, source retained, restricted PiP refused');
   }finally{await context.close();}
  }
 }finally{await browser.close();server.close();}
})().catch(e=>{console.error(e);server.close();process.exitCode=1;});
