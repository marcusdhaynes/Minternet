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
  const context=vm.createContext({window,document,location:{href:'http://127.0.0.1/'},MediaRecorder:Recorder,MediaStream:Stream,
    setInterval:()=>1,clearInterval(){}});
  const capture=vm.runInContext('('+read('native/desktop/src-tauri/src/stream_media_capture.js')+')',context);
  const key='abcdefghijklmnopqrstuvwxyzABCDEF';
  return {video,originalVideo,originalAudio,distinctAudio,clone,window,request:(op,k=key,url='http://127.0.0.1/')=>capture(op,k,url)};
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
