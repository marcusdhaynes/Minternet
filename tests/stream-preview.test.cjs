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
    srcObject:{getTracks:()=>[originalVideo,originalAudio]},
    captureStream:()=>({getVideoTracks:()=>[originalVideo],getTracks:()=>[originalVideo,originalAudio,distinctAudio]}),
    addEventListener(){},removeEventListener(){}};
  class Recorder{static isTypeSupported(){return true;}constructor(stream){assert.deepEqual([...stream.tracks],[clone]);this.state='inactive';}
    addEventListener(){}start(){this.state='recording';}stop(){this.state='inactive';}}
  class Stream{constructor(tracks){this.tracks=tracks;}}
  const window={addEventListener(){},removeEventListener(){},MediaRecorder:Recorder};
  const document={querySelectorAll(selector){return selector==='video'?[video]:[];}};
  const location={href:'http://127.0.0.1/',protocol:'http:'};const self={origin:'http://127.0.0.1'};
  const context=vm.createContext({window,document,location,self,MediaRecorder:Recorder,MediaStream:Stream,
    setInterval:()=>1,clearInterval(){}});
  const capture=vm.runInContext('('+read('native/desktop/src-tauri/src/stream_media_capture.js')+')',context);
  const key='abcdefghijklmnopqrstuvwxyzABCDEF';
  return {video,originalVideo,originalAudio,distinctAudio,clone,window,location,self,request:(op,k=key,url='http://127.0.0.1/',embedded=false)=>capture(op,k,url,embedded)};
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
