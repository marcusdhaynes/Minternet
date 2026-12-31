'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');const path=require('node:path');const vm=require('node:vm');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
function harness(){
  const originalVideo={id:'source-video',readyState:'live',muted:false,stop(){this.readyState='ended';},clone(){return clone;}};
  const originalAudio={id:'source-audio',readyState:'live',stop(){this.readyState='ended';}};
  const distinctAudio={id:'capture-audio',readyState:'live',stop(){this.readyState='ended';}};
  const clone={id:'mirror-only',readyState:'live',stop(){this.readyState='ended';},addEventListener(){}};
  const video={paused:false,ended:false,readyState:4,videoWidth:320,videoHeight:180,isConnected:true,mediaKeys:null,
    muted:true,volume:1,currentTime:10,duration:100,seekable:{length:1,start:()=>0,end:()=>100},
    pause(){this.paused=true;},play(){this.paused=false;return Promise.resolve();},
    srcObject:{getTracks:()=>[originalVideo,originalAudio]},
    captureStream:()=>({getVideoTracks:()=>[originalVideo],getTracks:()=>[originalVideo,originalAudio,distinctAudio]}),
    addEventListener(){},removeEventListener(){}};
  class Recorder{static isTypeSupported(){return true;}constructor(stream){assert.deepEqual([...stream.tracks],[clone]);this.state='inactive';}
    addEventListener(){}start(){this.state='recording';}stop(){this.state='inactive';}}
  class Stream{constructor(tracks){this.tracks=tracks;}}
  const window={addEventListener(){},removeEventListener(){},MediaRecorder:Recorder};
  const docWindow={innerWidth:800,innerHeight:600,frameElement:null,getComputedStyle:v=>v.testStyle||{display:'block',visibility:'visible',opacity:'1'}};
  const document={documentElement:{clientWidth:800,clientHeight:600},defaultView:docWindow,querySelectorAll(selector){return selector==='video'?allVideos:[];}};
  const allVideos=[video];
  video.ownerDocument=document;video.getBoundingClientRect=()=>({left:0,top:0,right:320,bottom:180,width:320,height:180});
  const location={href:'http://127.0.0.1/',protocol:'http:'};const self={origin:'http://127.0.0.1'};
  const context=vm.createContext({window,document,location,self,MediaRecorder:Recorder,MediaStream:Stream,
    setInterval:()=>1,clearInterval(){}});
  const capture=vm.runInContext('('+read('native/desktop/src-tauri/src/stream_media_capture.js')+')',context);
  const key='abcdefghijklmnopqrstuvwxyzABCDEF';
  return {video,allVideos,originalVideo,originalAudio,distinctAudio,clone,window,location,self,request:(op,k=key,url='http://127.0.0.1/',embedded=false,control)=>capture(op,k,url,embedded,control)};
}
test('stream owns only a cloned video track and never stops original source audio or video',()=>{
 const h=harness();
 assert.equal(h.request('probe').playing,true);
 assert.equal(h.request('start').mime,'video/webm;codecs=vp8');
 assert.equal(typeof h.window.__minternetLiveVideoPreview,'function');
 assert.equal(h.window.__minternetLiveVideoPreview.key,undefined);
 assert.equal(h.originalAudio.readyState,'live');
 assert.equal(h.distinctAudio.readyState,'ended');
 assert.ok(h.request('poll','invalid').error);
 assert.ok(h.request('stop','invalid').error);
 assert.equal(h.clone.readyState,'live');
 const stop=h.request('stop');assert.equal(stop.tracksStopped,true);assert.equal(stop.sourcePlaying,true);
 assert.equal(h.clone.readyState,'ended');
 assert.equal(h.originalAudio.readyState,'live');assert.equal(h.originalVideo.readyState,'live');
});
test('protected, paused and navigated inputs do not start live capture',()=>{
 const h=harness();
 h.video.mediaKeys={};assert.equal(h.request('probe').playing,false);assert.ok(h.request('start').error);
 h.video.mediaKeys=null;h.video.disablePictureInPicture=true;assert.ok(h.request('start').error);
 h.video.disablePictureInPicture=false;h.video.paused=true;assert.equal(h.request('probe').playing,false);
 h.video.paused=false;assert.ok(h.request('start',undefined,'https://another.example/').error);
});
test('native trust checks, live-only transport limits, and actual frame smoke gate remain explicit',()=>{
 const native=read('native/desktop/src-tauri/src/main.rs'),module=read('native/desktop/src-tauri/src/stream_media.rs');
 const receiver=read('ui/stream-preview.js'),workflow=read('.github/workflows/native-windows.yml');
 assert.match(native,/if webview\.label\(\)!="chrome"\{return Err\("Live video requires trusted browser chrome"/);
 assert.match(native,/if webview\.label\(\)!="minternet-media-player"\{return Err\("Live video batches belong to the floating player"/);
 assert.match(module,/!t\.private&&!t\.tor&&t\.secret_id\.is_none\(\)/);
 assert.match(module,/view\.url\(\).*s\.url/);
 assert.match(module,/MAX_CHUNK:usize=700_000/);
 assert.match(module,/MAX_CHUNKS:usize=4/);
 assert.match(receiver,/buffer\.remove\(start,video\.currentTime-1\.5\)/);
 assert.match(receiver,/video\.requestVideoFrameCallback\(observeFrame\)/);
 assert.doesNotMatch(receiver,/fetch\(|RTCPeerConnection|localStorage|indexedDB/);
 assert.match(workflow,/Verify live Stream mini-player with moving synthetic WebView2 video/);
});

test('embedded capture requires an exact same-document one-use grant and honors opaque/protected frames',()=>{
 const h=harness();
 const key='abcdefghijklmnopqrstuvwxyzABCDEF';
 assert.ok(h.request('start',key,'http://127.0.0.1/',true).error);
 h.self.origin='null';assert.ok(h.request('probe',key,null,true).error);
 h.self.origin='http://127.0.0.1';h.video.mediaKeys={};assert.equal(h.request('probe',key,null,true).playing,false);
 h.video.mediaKeys=null;
 assert.equal(h.request('probe',key,null,true).playing,true);
 assert.ok(h.request('start','wrong-key','http://127.0.0.1/',true).error);
 h.location.href='http://127.0.0.1/changed';assert.ok(h.request('start',key,h.location.href,true).error);
 h.location.href='http://127.0.0.1/';
 assert.equal(h.request('probe',key,null,true).url,h.location.href);
 assert.equal(h.request('start',key,h.location.href,true).mime,'video/webm;codecs=vp8');
 assert.ok(h.request('start',key,h.location.href,true).error);
 assert.equal(h.request('stop',key,h.location.href,true).tracksStopped,true);
});
test('native embedded frame discovery is scoped and retains direct & cross-origin Windows gates',()=>{
 const native=read('native/desktop/src-tauri/src/main.rs');
 const frame=read('native/desktop/src-tauri/src/stream_frames.rs');
 const source=read('native/desktop/src-tauri/src/stream_media.rs');
 const workflow=read('.github/workflows/native-windows.yml');
 assert.match(native,/if !private&&!tor&&!secret\{stream_frames::attach/);
 assert.match(frame,/FrameNavigationStartingEventHandler/);assert.match(frame,/FrameDestroyedEventHandler/);
 assert.match(frame,/e\.label==label&&e\.id==handle\.id&&e\.epoch\.get\(\)==handle\.generation/);
 assert.match(source,/frame_probe_script\(&source\.key\)/);
 assert.match(source,/stream_frames::execute\(&view,f\.handle,script/);
 assert.match(workflow,/Verify live Stream mini-player with moving synthetic WebView2 video/);
 assert.match(workflow,/Verify embedded cross-origin video Stream mini-player in native WebView2/);
 assert.match(workflow,/embedded source true/);
});


test('source-scoped controls operate on actual selected media and reject unauthorized or unavailable controls',()=>{
 const h=harness(),key='abcdefghijklmnopqrstuvwxyzABCDEF',url=h.location.href;
 const control=(action,value,k=key)=>h.request('control',k,url,true,{action,value});
 assert.equal(h.request('probe',key,null,true).playing,true);
 assert.ok(h.request('start',key,url,true).mime);
 assert.ok(control('pause',null,'stale').error);assert.equal(h.video.paused,false);
 assert.equal(control('pause').state.paused,true);assert.equal(h.video.paused,true);
 assert.equal(control('play').state.paused,false);assert.equal(h.video.paused,false);
 assert.equal(control('mute',false).state.muted,false);assert.equal(h.video.muted,false);
 assert.equal(control('volume',.35).state.volume,.35);assert.equal(h.video.volume,.35);
 assert.equal(control('seek',45).state.currentTime,45);assert.equal(h.video.currentTime,45);
 assert.equal(control('seek',101).ok,false);assert.equal(h.video.currentTime,45);
 assert.equal(control('volume',2).ok,false);assert.equal(h.video.volume,.35);
 assert.equal(control('mute','false').ok,false);assert.equal(h.video.muted,false);
 assert.equal(control('eval','alert(1)').ok,false);
 h.video.duration=Infinity;assert.equal(control('seek',5).ok,false);
 const snapshot=h.request('poll',key,url,true).state;
 assert.equal(snapshot.duration,null);assert.equal(snapshot.seekStart,null);assert.equal(snapshot.seekEnd,null);
 h.location.href=url+'else';assert.ok(control('pause').error);h.location.href=url;
 h.video.mediaKeys={};assert.ok(control('pause').error);
 assert.equal(h.video.paused,false);assert.equal(h.clone.readyState,'ended');
});
test('source snapshots handle disjoint ranges and finite source timeline only',()=>{
 const h=harness(),key='abcdefghijklmnopqrstuvwxyzABCDEF',url=h.location.href;
 h.video.seekable={length:2,start:i=>[0,50][i],end:i=>[20,80][i]};
 h.video.currentTime=66;h.request('probe');h.request('start');
 const control=(action,value)=>h.request('control',key,url,false,{action,value});
 let state=h.request('poll').state;assert.equal(state.seekStart,50);assert.equal(state.seekEnd,80);
 assert.equal(control('seek',25).ok,false);assert.equal(control('seek',72).ok,true);
 h.video.seekable={length:0};state=h.request('poll').state;
 assert.equal(state.seekStart,null);assert.equal(state.seekEnd,null);
 assert.equal(control('seek',10).ok,false);
});

test('visible screen area selects the displayed player rather than a hidden or high-resolution tiny video',()=>{
 const h=harness();
 const secondary={...h.video,videoWidth:3840,videoHeight:2160,getBoundingClientRect:()=>({left:0,top:0,right:30,bottom:20,width:30,height:20})};
 h.allVideos.unshift(secondary);assert.equal(h.request('probe').area,320*180);
 assert.ok(h.request('start').mime);h.request('control',undefined,undefined,false,{action:'pause'});assert.equal(h.video.paused,true);assert.equal(secondary.paused,false);
 h.request('stop');h.video.paused=false;secondary.testStyle={display:'none',visibility:'visible',opacity:'1'};
 assert.equal(h.request('probe').area,320*180);h.video.testStyle={display:'block',visibility:'hidden',opacity:'1'};
 assert.ok(h.request('start').error);assert.equal(h.request('probe').playing,false);
});

test('a truly visible fixed or absolute player is not clipped by a static overflow wrapper',()=>{
 const h=harness(),style={display:'block',visibility:'visible',opacity:'1'};
 const host={testStyle:{...style,position:'relative'},getBoundingClientRect:()=>({left:0,top:0,right:800,bottom:600})};
 const wrapper={testStyle:{...style,overflowX:'hidden',overflowY:'hidden',position:'static'},parentElement:host,
   getBoundingClientRect:()=>({left:0,top:0,right:1,bottom:1})};
 h.video.parentElement=wrapper;
 h.video.testStyle={...style,position:'fixed'};h.video.offsetParent=null;
 assert.equal(h.request('probe').area,320*180);
 h.video.testStyle.position='absolute';h.video.offsetParent=host;
 assert.equal(h.request('probe').area,320*180);
 // If clipping is on the actual containing block, the player is hidden.
 h.video.offsetParent=wrapper;assert.equal(h.request('probe').playing,false);
 h.video.testStyle.position='fixed';h.video.offsetParent=null;
 wrapper.testStyle.clipPath='inset(0)';assert.equal(h.request('probe').playing,false);
 wrapper.testStyle.clipPath='none';wrapper.testStyle.maskImage='linear-gradient(black,black)';assert.equal(h.request('probe').playing,false);
 wrapper.testStyle.maskImage='none';wrapper.testStyle.contentVisibility='hidden';assert.equal(h.request('probe').playing,false);
 wrapper.testStyle.contentVisibility='visible';wrapper.testStyle.opacity='0';assert.equal(h.request('probe').playing,false);
 wrapper.testStyle.opacity='1';wrapper.testStyle.display='none';assert.equal(h.request('probe').playing,false);
 wrapper.testStyle.display='block';h.video.disablePictureInPicture=true;
 assert.equal(h.request('probe').reason,'restricted');
});
test('HTML root/body overflow propagated to the viewport does not hide a displayed absolute player',()=>{
 const h=harness(),doc=h.video.ownerDocument;
 const body={testStyle:{display:'block',visibility:'visible',opacity:'1',position:'static',overflowX:'hidden',overflowY:'hidden'},
   parentElement:doc.documentElement,getBoundingClientRect:()=>({left:0,top:0,right:1,bottom:1})};
 doc.body=body;doc.documentElement.localName='html';doc.documentElement.testStyle={display:'block',visibility:'visible',opacity:'1',overflowX:'visible',overflowY:'visible'};
 h.video.parentElement=body;h.video.testStyle={display:'block',visibility:'visible',opacity:'1',position:'absolute'};h.video.offsetParent=body;
 assert.equal(h.request('probe').area,320*180);
 doc.documentElement.testStyle.overflowX='hidden';doc.documentElement.testStyle.overflowY='hidden';body.testStyle.position='relative';
 assert.equal(h.request('probe').playing,false);
});
test('playing restriction and unavailable-capture diagnostics do not silently list blocked or paused video',()=>{
 const h=harness();
 h.video.mediaKeys={};assert.equal(h.request('probe').reason,'restricted');
 h.video.mediaKeys=null;h.video.disablePictureInPicture=true;assert.equal(h.request('probe').reason,'restricted');
 h.video.disablePictureInPicture=false;h.video.ownerDocument.featurePolicy={allowsFeature:()=>false};
 assert.equal(h.request('probe').reason,'restricted');
 h.video.ownerDocument.featurePolicy={allowsFeature:()=>true};h.video.captureStream=undefined;
 assert.equal(h.request('probe').reason,'unavailable');
 h.video.captureStream=()=>({});h.video.readyState=1;
 assert.equal(h.request('probe').reason,'waiting');
 h.video.readyState=4;h.video.paused=true;assert.equal(h.request('probe').reason,'none');
});
test('native SPA discovery is bound to actual URL and rechecks the ordinary tab and selected document',()=>{
 const source=read('native/desktop/src-tauri/src/stream_media.rs');
 const workflow=read('.github/workflows/native-windows.yml');
 const fixture=read('qualification/stream-detection/run.ps1');
 assert.match(source,/fn source_address\(actual:&tauri::Url/);
 assert.match(source,/previous==Some\(address\)&&cached!=address/);
 assert.match(source,/let actual=view\.url\(\)/);
 assert.match(source,/let \(current,cached,previous\)=tab_identity/);
 assert.match(source,/now\.label!=s\.label\|\|now\.url!=s\.url/);
 assert.match(source,/view\.url\(\).*s\.url/);
 assert.match(source,/native-source-spa-cache-stale/);
 assert.match(fixture,/native-source-spa-cache-stale/);
 assert.match(fixture,/foreach \(\$format in @\('url','blob','mse'\)\)/);
 assert.match(fixture,/seek checked true/);
 assert.match(workflow,/Verify active SPA URL blob and MSE Stream mini-player on exact native WebView2/);
});
