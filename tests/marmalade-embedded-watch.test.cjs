'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
function fixture(){
 const location={protocol:'https:',href:'https://media.example/video'},self={origin:'https://media.example'};
 const doc={querySelectorAll:s=>s==='video,audio'?[video]:[],querySelector:()=>null};
 const video={tagName:'VIDEO',readyState:4,currentTime:6,videoWidth:640,videoHeight:360,duration:120,paused:false,seeking:false,ended:false,playbackRate:1,mediaKeys:null,disablePictureInPicture:false,srcObject:null,ownerDocument:doc,getBoundingClientRect:()=>({width:640,height:360}),play(){this.paused=false;return Promise.resolve();},pause(){this.paused=true;}};
 return {video,location,self,eval:(request)=>vm.runInNewContext(read('native/desktop/src-tauri/src/marmalade_watch_player.js').replace('__REQUEST__',JSON.stringify(request)),{document:doc,location,self})};
}
test('native embedded player probe is document-bound and controls the intended ordinary video',()=>{
 const h=fixture(),url=h.location.href;
 const probe=h.eval({action:'probe',embedded:true,url:null});
 assert.equal(probe.ready,true);assert.equal(probe.playing,true);assert.equal(probe.url,url);assert.equal(probe.area,640*360);
 const pause=h.eval({action:'pause',embedded:true,url});assert.equal(pause.playing,false);assert.equal(h.video.paused,true);
 assert.equal(h.eval({action:'seek',embedded:true,url,time:30}).time,30);
 assert.equal(h.eval({action:'play',embedded:true,url}).playing,true);
 assert.ok(h.eval({action:'read',embedded:true,url:'https://different.example/'}).error);
 h.video.mediaKeys={};assert.ok(h.eval({action:'probe',embedded:true,url:null}).error);
 h.video.mediaKeys=null;h.self.origin='null';assert.ok(h.eval({action:'probe',embedded:true,url:null}).error);
});
test('native Watch Together uses exact frame handles, no arbitrary IPC and preserves host-only answer gate',()=>{
 const watch=read('native/desktop/src-tauri/src/marmalade_watch.rs');
 const browserTest=read('tests/webview2-marmalade-watch.mjs');
 const mirror=read('native/desktop/src-tauri/src/marmalade_local_mirror.js');
 assert.match(watch,/stream_frames::probe\(view,player_script/);
 assert.match(watch,/stream_frames::execute\(view,\*handle,script.to_owned\(\)\)/);
 assert.match(watch,/if !embedded/);
 assert.match(watch,/local_sdp\(s\)/);
 assert.match(watch,/__minternetMarmaladeFrameReply/);
 assert.match(mirror,/clones.push\(t.clone\(\)\)/);
 assert.match(browserTest,/contentDocument===null/);
 assert.match(browserTest,/Cross-origin native frame must decode moving video/);
 assert.match(browserTest,/Original frame audio\/playback must remain after stop/);
});
