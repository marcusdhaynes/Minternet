'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const script=fs.readFileSync(path.join(__dirname,'../native/desktop/src-tauri/src/marmalade_local_mirror.js'),'utf8');
const url='https://example.com/video',session='00112233445566778899aabbccddeeff';
const sdp1='v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=candidate:1 1 udp 1 127.0.0.1 12345 typ host\r\n';
const sdp2=sdp1.replace('12345','23456');
const deferred=()=>{let resolve,reject;const promise=new Promise((r,j)=>{resolve=r;reject=j;});return {promise,resolve,reject};};
const settle=async()=>{for(let i=0;i<12;i++)await Promise.resolve();};
function harness(){
 const peers=[],reports=[],actions=[],originals=[];
 const track=kind=>({kind,readyState:'live',muted:false,stopped:false,addEventListener(){},stop(){this.stopped=true;this.readyState='ended';},clone(){return track(kind);}});
 function freshStream(){const video=track('video'),audio=track('audio');originals.push(video,audio);return {getVideoTracks:()=>[video],getAudioTracks:()=>[audio],getTracks:()=>[video,audio]};}
 const video={readyState:4,videoWidth:640,paused:false,mediaKeys:null,srcObject:null,currentSrc:url+'/movie',muted:false,isConnected:true,
  getBoundingClientRect:()=>({width:640,height:360}),captureStream:freshStream,addEventListener(){},removeEventListener(){}};
 class Peer{
  constructor(){this.iceGatheringState='complete';this.connectionState='new';this.signalingState='stable';this.remote=deferred();this.remoteCalls=0;this.closed=false;peers.push(this);}
  async setRemoteDescription(d){this.remoteCalls++;await this.remote.promise;this.signalingState=d.type==='offer'?'have-remote-offer':'stable';}
  async createOffer(){return {type:'offer',sdp:sdp1};}
  async createAnswer(){return {type:'answer',sdp:sdp1};}
  async setLocalDescription(v){this.localDescription=v;this.signalingState=v.type==='offer'?'have-local-offer':'stable';}
  addTrack(){} addTransceiver(){} addEventListener(){} removeEventListener(){}
  close(){this.closed=true;}
 }
 const window={addEventListener(){}},document={querySelectorAll:selector=>selector==='video'?[video]:[]};
 vm.runInNewContext(script,{window,document,location:{href:url},RTCPeerConnection:Peer,MediaStream:class{constructor(tracks=[]){this.tracks=tracks;}getTracks(){return this.tracks;}getVideoTracks(){return this.tracks.filter(t=>t.kind==="video");}getAudioTracks(){return this.tracks.filter(t=>t.kind==="audio");}addTrack(t){this.tracks.push(t);}},setTimeout:()=>1,clearTimeout(){},setInterval:()=>2,clearInterval(){},Promise});
 const mirror=window.MarmaladeLocalMirror;
 return {peers,reports,actions,originals,mirror,send:(action,sdp)=>mirror.sender({action,session,url,sdp},m=>reports.push(m))};
}
test('duplicate identical in-flight and answered offer does not restart peer or emit second SDP answer',async()=>{
 const h=harness();
 const first=h.send('mirror-offer',sdp1);
 await h.send('mirror-offer',sdp1);
 assert.equal(h.peers.length,1);
 assert.equal(h.peers[0].remoteCalls,1);
 h.peers[0].remote.resolve();await first;
 await h.send('mirror-offer',sdp1);
 assert.equal(h.peers.length,1);
 assert.equal(h.reports.filter(m=>m.type==='mirror-answer').length,1);
 // A different SDP or explicit stop is a legitimate fresh connection.
 const second=h.send('mirror-offer',sdp2);
 assert.equal(h.peers.length,2);assert(h.peers[0].closed);
 h.peers[1].remote.resolve();await second;
 await h.send('mirror-stop');
 assert(h.peers[1].closed);
 assert(h.originals.every(t=>t.readyState==="live"),"original capture tracks never stopped");
 const third=h.send('mirror-offer',sdp2);
 assert.equal(h.peers.length,3);
 h.peers[2].remote.resolve();await third;
 assert.equal(h.reports.filter(m=>m.type==='mirror-answer').length,3);
});
test('stopped or superseded async sender cannot emit a stale error into replacement connection',async()=>{
 const h=harness();
 const old=h.send('mirror-offer',sdp1);
 await h.send('mirror-stop');
 const replacement=h.send('mirror-offer',sdp2);
 h.peers[0].remote.reject(Error('old peer closed'));
 await old;
 h.peers[1].remote.resolve();await replacement;
 assert.equal(h.reports.length,1);
 assert.equal(h.reports[0].type,'mirror-answer');
});
test('receiver serializes duplicate simultaneous answer while retaining fresh receiver reconnect',async()=>{
 const h=harness();
 const r=h.mirror.receiver({session,url,send:m=>h.actions.push(m)});
 r.ready.catch(()=>{});
 await settle();
 assert.equal(h.actions.filter(m=>m.action==='mirror-offer').length,1);
 const response={type:'mirror-answer',session,sdp:sdp1,sourceMuted:false};
 const first=r.receive(response),second=r.receive(response);
 assert.equal(h.peers[0].remoteCalls,1,'parallel duplicate setRemoteDescription');
 h.peers[0].remote.resolve();await Promise.all([first,second]);
 await r.receive(response);
 assert.equal(h.peers[0].remoteCalls,1);
 r.close();
 const next=h.mirror.receiver({session,url,send:m=>h.actions.push(m)});
 next.ready.catch(()=>{});await settle();
 const later=next.receive({...response,sdp:sdp2});
 assert.equal(h.peers[1].remoteCalls,1);
 h.peers[1].remote.resolve();await later;
 next.close();
});
