// Real packaged Minternet site WebView2, never a standalone Chromium process.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve,sep,extname} from 'node:path';
import {execFileSync} from 'node:child_process';
import {chromium} from 'playwright';
import {verifyWatchTogether} from './webview2-marmalade-watch.mjs';
const root=resolve(process.env.MARMALADE_ROOT||'');
const cdp=process.env.MINTERNET_CODEC_CDP;
if(!process.env.MARMALADE_ROOT||!cdp)throw Error('Missing pinned Marmalade checkout or native test endpoint');
const tmp=mkdtempSync(join(tmpdir(),'minternet-hevc-')),fixture=join(tmp,'hevc.mkv');
let server,browser;
try{
 execFileSync('ffmpeg',['-hide_banner','-loglevel','error','-f','lavfi','-i','testsrc2=size=320x180:rate=24','-f','lavfi','-i','sine=frequency=440:sample_rate=48000','-t','13','-c:v','libx265','-pix_fmt','yuv420p10le','-x265-params','pools=1:frame-threads=1:log-level=error','-c:a','eac3','-y',fixture],{timeout:90000});
 const bytes=readFileSync(fixture);
 server=createServer((req,res)=>{
  const path=new URL(req.url,'http://127.0.0.1').pathname;
  if(path==='/video/1'){
   const match=/^bytes=(\d+)-(\d+)$/.exec(req.headers.range||'');
   if(!match){res.writeHead(200,{'Content-Type':'video/x-matroska','Content-Length':bytes.length,'Accept-Ranges':'bytes'});res.end(bytes);return;}
   const start=+match[1],end=Math.min(+match[2],bytes.length-1);
   if(start>end){res.writeHead(416,{'Content-Range':'bytes */'+bytes.length});res.end();return;}
   res.writeHead(206,{'Content-Range':'bytes '+start+'-'+end+'/'+bytes.length,'Content-Type':'video/x-matroska','Content-Length':end-start+1,'Accept-Ranges':'bytes'});res.end(bytes.subarray(start,end+1));return;
  }
  if(path==='/'){
   res.writeHead(200,{'Content-Type':'text/html; charset=utf-8'});
   res.end('<input type="file" id="pick"><video id="player" controls></video><script src="/mkv-decoder-io.js"></script><script src="/auto-mkv-audio.js"></script>');return;
  }
  try{
   const file=resolve(root,'.'+path);if(!file.startsWith(root+sep))throw Error('outside root');
   res.writeHead(200,{'Content-Type':extname(file)==='.wasm'?'application/wasm':'text/javascript'});res.end(readFileSync(file));
  }catch{res.writeHead(404);res.end();}
 });
 await new Promise((r,j)=>{server.once('error',j);server.listen(18761,'127.0.0.1',r);});
 browser=await chromium.connectOverCDP(cdp,{timeout:30000});
 let page;
 const until=Date.now()+45000;
 while(!page&&Date.now()<until){
   page=browser.contexts().flatMap(c=>c.pages()).find(p=>p.url().startsWith('https://example.com'));
   if(!page)await new Promise(r=>setTimeout(r,250));
 }
 assert(page,'Actual Minternet website tab was not created');
 page.on('pageerror',e=>console.error('Native codec page error',String(e)));
 for(const [kind,forceWebm] of [['file',false],['native',false],['file',true],['native',true]]){
   await page.goto('http://127.0.0.1:18761/',{waitUntil:'domcontentloaded'});
   await page.waitForFunction(()=>typeof window.__minternetMediaApply==='function'&&!!window.chrome?.webview&&!!window.MarmaladeMkvAudio,null,{timeout:15000});
   await page.locator('#pick').setInputFiles(fixture);
   const ready=await page.evaluate(async({kind,forceWebm,size})=>{
     const supported=MediaSource.isTypeSupported.bind(MediaSource);
     const nativeHevc=supported('video/mp4; codecs="hvc1.2.4.L120.90"');
     MediaSource.isTypeSupported=mime=>/hev1|hvc1/i.test(mime)||(forceWebm&&/avc1|mp4a/i.test(mime))?false:supported(mime);
     const media=document.querySelector('video'),file=document.querySelector('#pick').files[0];
     const url=location.origin+'/video/1?key='+'a'.repeat(64);
     const state=kind==='file'?{role:'host',source:'file',file}:{role:'host',source:'native',nativeStreamUrl:url};
     const errors=[];
     window.MarmaladeAddonBridge={state,media,el:{fileInfo:{textContent:''}},notify:m=>errors.push(m)};
     media.src=kind==='file'?URL.createObjectURL(file):url;
     const init=kind==='file'?MarmaladeMkvAudio.handle(file):MarmaladeMkvAudio.handleNative({url,name:'hevc.mkv',size});
     const ok=await Promise.race([init,new Promise((_,j)=>setTimeout(()=>j(Error('Native codec initialization deadline')),90000))]);
     return {ok,errors,nativeHevc,info:MarmaladeAddonBridge.el.fileInfo.textContent,duration:MarmaladeMkvAudio.getDuration()};
   },{kind,forceWebm,size:bytes.length});
   assert(ready.ok,JSON.stringify(ready));
   assert.match(ready.info,forceWebm?/Compatible VP8 video/:/Compatible (H\.264|VP8) video/);
   assert(ready.duration>=12.5);
   await page.evaluate(()=>{void document.querySelector('video').play().catch(console.error);});
   await page.waitForFunction(()=>document.querySelector('video').currentTime>1,null,{timeout:30000});
   const energy=await page.evaluate(async()=>{
    const v=document.querySelector('video'),ctx=new AudioContext(),src=ctx.createMediaElementSource(v),a=ctx.createAnalyser();
    src.connect(a);a.connect(ctx.destination);await ctx.resume();await new Promise(r=>setTimeout(r,350));
    const s=new Float32Array(a.fftSize);a.getFloatTimeDomainData(s);
    const e=Math.sqrt(s.reduce((n,x)=>n+x*x,0)/s.length);await ctx.close();return e;
   });
   assert(energy>.001,'Decoded audio must be audible: '+energy);
   await page.evaluate(()=>{const v=document.querySelector('video');v.pause();v.currentTime=10;});
   await page.waitForFunction(()=>{const v=document.querySelector('video');return !v.seeking&&v.readyState>=2&&v.currentTime>=9.9&&v.videoWidth===320;},null,{timeout:90000});
   console.log('PASS actual Minternet WebView2 HEVC',kind,{forceWebm,energy,...ready});
   await page.evaluate(()=>{MarmaladeMkvAudio.cleanup();document.querySelector('video').removeAttribute('src');});
 }
 await verifyWatchTogether(browser,page,tmp);
}finally{
 await browser?.close().catch(()=>{});
 if(server)await new Promise(r=>{server.close(r);server.closeAllConnections();});
 rmSync(tmp,{recursive:true,force:true});
}
