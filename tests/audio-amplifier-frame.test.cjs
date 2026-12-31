'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const read=file=>fs.readFileSync(path.join(__dirname,'..',file),'utf8');
const script=read('ui/audio-gain.js'),rust=read('native/desktop/src-tauri/src/main.rs'),frames=read('native/desktop/src-tauri/src/stream_frames.rs');
function harness(){
 const media={volume:.8,readyState:0,currentSrc:'https://example.test/player.wav',crossOrigin:null,mediaKeys:null,matches:()=>true};
 const listeners={},shadowListeners={};
 const shadow={querySelectorAll(selector){return selector==='audio,video'?[media]:[];},addEventListener(type,fn){shadowListeners[type]=fn;}};
 const host={shadowRoot:shadow};
 const document={documentElement:{},querySelectorAll(selector){scans++;return selector==='*'?[host]:[];},addEventListener(type,fn){listeners[type]=fn;}};
 const nodes=[],param=()=>({value:0});let connected=0,contextCount=0;
 const node=(kind,props={})=>{const n={kind,...props,connect(target){return target;}};nodes.push(n);return n;};
 const ctx={state:'running',destination:{},createGain:()=>node('gain',{gain:param()}),createDynamicsCompressor:()=>node('compressor',{threshold:param(),knee:param(),ratio:param(),attack:param(),release:param()}),createWaveShaper:()=>node('peak'),createMediaElementSource(m){assert.equal(m,media);connected++;return node('source');}};
 const observers=[];let scans=0,disconnects=0;
 const window={AudioContext:function(){contextCount++;return ctx;}};
 vm.runInNewContext(script,{window,document,location:{href:'https://example.test/',origin:'https://example.test'},MutationObserver:function(fn){this.observe=root=>observers.push(root);this.disconnect=()=>disconnects++;},requestAnimationFrame:fn=>fn(),URL});
 return {api:window.__minternetAudioGain,media,listeners,shadowListeners,observers,get connected(){return connected;},get contexts(){return contextCount;},get scans(){return scans;},get disconnects(){return disconnects;}};
}
test('open shadow media discovered after metadata and connected just once; same page volume restored',()=>{
 const h=harness();
 h.api.setLevel(.5);assert.equal(h.media.volume,.4);assert.equal(h.connected,0);
 assert.equal(h.observers.length,2,'both document and actual open root observed');
 h.media.readyState=1;
 h.shadowListeners.loadedmetadata({target:h.media});
 assert.equal(h.media.volume,.8,'site volume restored before graph');
 assert.equal(h.connected,1);
 for(const level of [1,2,3,6,0,5,1])h.api.setLevel(level);
 assert.equal(h.connected,1);assert.equal(h.contexts,1);
});
test('nonmedia page avoids constructing idle audio context at unity',()=>{
 const h=harness();h.listeners.pointerdown({type:'pointerdown',isTrusted:true});
 assert.equal(h.contexts,0);
});
test('native default-unity changes do no full DOM scan and watcher releases after boost',()=>{
 const h=harness();for(let n=0;n<10;n++)h.api.setLevel(1);assert.equal(h.scans,0);
 h.api.setLevel(2);assert(h.scans>0);h.api.setLevel(1);assert.equal(h.disconnects,1);
 const scans=h.scans;h.api.setLevel(1);assert.equal(h.scans,scans);
});
test('ordinary frames use fixed native volume dispatch, private and Tor views retain original initialization',()=>{
 assert.match(rust,/if !private&&!tor&&!secret \{\s*builder\.initialization_script_for_all_frames\(include_str!\("\.\.\/\.\.\/\.\.\/\.\.\/ui\/audio-gain\.js"\)\)/);
 assert.match(rust,/if !private&&!tor&&!secret\{stream_frames::attach/);
 assert.match(rust,/if ordinary\{stream_frames::set_volume\(&view,ratio\);\}/);
 assert.match(frames,/FrameDOMContentLoadedEventHandler::create/);
 assert.match(frames,/apply_audio\(&frame,frame_volume\.get\(\)\)/);
 assert.match(frames,/level\.set\(ratio\);/);
 const body=frames.slice(frames.indexOf('fn apply_audio('),frames.indexOf('fn register('));
 assert.match(body,/window\.__minternetAudioGain\?\.setLevel/);
 assert.match(body,/Box::new\(\|_,_\|Ok\(\(\)\)\)/);
 assert.doesNotMatch(body,/tx\.send|postMessage|location|document\./);
});
