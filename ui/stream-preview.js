'use strict';
// A bounded live MSE decoder. No file is created, no network fetch occurs, and
// the source URL never leaves the browser's native tab owner. All chunks are
// discarded as soon as they leave the short rolling playback window.
(()=>{
  const MAX_QUEUE=8,MAX_B64=700000,POLL_MS=160;
  function start(video,selection,{command,onStatus,onFrame,onStage,onState,onControlError}){
    const key=selection.key,mime=selection.mime;
    if(!/^[-_A-Za-z0-9]{32}$/.test(key)||!['video/webm;codecs=vp8','video/webm;codecs=vp9'].includes(mime)||
       !window.MediaSource?.isTypeSupported(mime))throw Error('Live preview codec is unavailable.');
    const source=new MediaSource(),url=URL.createObjectURL(source);
    let closed=false,buffer=null,pollTimer=null,frameId=null,queue=[],lastFrame=Date.now(),firstFrame=false,firstBatch=false,waiting=false,sourcePaused=false,watchdog=null;
    function stop(send=true){
      if(closed)return;
      onStage?.("player-stop");
      closed=true;clearTimeout(pollTimer);clearInterval(watchdog);queue=[];
      if(frameId!==null)video.cancelVideoFrameCallback?.(frameId);
      if(send)void command('stream-media-stop',{key}).catch(()=>{});
      video.pause();
      if(video.src===url){video.removeAttribute('src');video.load();}
      URL.revokeObjectURL(url);
    }
    function fail(reason){
      if(closed)return;
      onStage?.("player-decoder-failed");
      stop();
      onStatus(String(reason?.message||reason));
    }
    function observeFrame(now,meta){
      if(closed)return;
      lastFrame=Date.now();
      if(!firstFrame)onStage?.("player-first-frame");
      if(!firstFrame||(waiting&&!sourcePaused)){
        firstFrame=true;waiting=false;onStatus(null);
      }
      onFrame?.(now,meta);
      frameId=video.requestVideoFrameCallback(observeFrame);
    }
    function drain(){
      if(closed||!buffer||buffer.updating)return;
      try{
        const range=buffer.buffered;
        if(range.length){
          const end=range.end(range.length-1),start=range.start(0);
          // Live preview follows the source, not a growing DVR playback.
          // Seek only if far behind, preserving normal near-live cadence.
          if(end-video.currentTime>1.8)video.currentTime=Math.max(start,end-.28);
          if(video.currentTime-start>3){
            buffer.remove(start,video.currentTime-1.5);return;
          }
        }
        if(queue.length)buffer.appendBuffer(queue.shift());
      }catch(e){fail(e);}
    }
    // Keep one native control in flight, coalescing slider changes at the
    // UI commit boundary. Native replies carry actual source state.
    let pendingControl=null,controlVersion=0;
    async function control(action,value){
      if(closed||pendingControl)return;
      ++controlVersion;
      const task=command('stream-media-control',{key,action,value});
      pendingControl=task;
      try{
        const reply=await task;
        if(closed)return;
        onState?.(reply.state);
        if(reply.ok!==true)onControlError?.(reply.reason||'Source control rejected.');
      }catch(e){if(!closed)onControlError?.(String(e?.message||e));}
      finally{if(pendingControl===task)pendingControl=null;}
    }
    async function poll(){
      if(closed)return;
      try{
        const version=controlVersion;
        const r=await command('stream-media-poll',{key});
        if(closed)return;
        if(!Array.isArray(r?.chunks)||r.chunks.length>4)throw Error('Live preview returned invalid bytes.');
        if(!pendingControl&&version===controlVersion)onState?.(r.state);
        if(r.controlError)onControlError?.(r.controlError);
        if(r.paused===true&&!sourcePaused){sourcePaused=true;onStatus(null);}
        else if(r.paused!==true&&sourcePaused){sourcePaused=false;lastFrame=Date.now();waiting=true;}
        if(!firstBatch&&r.chunks.length){firstBatch=true;onStage?.("player-first-batch");}
        for(const encoded of r.chunks){
          if(typeof encoded!=='string'||encoded.length>MAX_B64||queue.length>=MAX_QUEUE)
            throw Error('Live preview fell behind.');
          const decoded=atob(encoded);
          queue.push(Uint8Array.from(decoded,ch=>ch.charCodeAt(0)));
        }
        drain();
        if(video.paused)void video.play().catch(()=>{});
        pollTimer=setTimeout(poll,POLL_MS);
      }catch(e){fail(e);}
    }
    source.addEventListener('sourceopen',()=>{
      if(closed)return;
      onStage?.('player-mse-open');
      try{
        buffer=source.addSourceBuffer(mime);
        buffer.addEventListener('updateend',drain);
        buffer.addEventListener('error',()=>fail('The live video decoder failed.'));
        source.duration=Infinity;
        onStage?.('player-sourcebuffer-ready');
        void poll();
      }catch(e){fail(e);}
    },{once:true});
    source.addEventListener('sourceclose',()=>{if(!closed)fail('The live preview ended.');},{once:true});
    video.muted=true;
    video.src=url;
    // Frame-based status, not a successful API call: do not label black or
    // stalled media as live. Source pause also produces an honest status.
    if(video.requestVideoFrameCallback)frameId=video.requestVideoFrameCallback(observeFrame);
    else video.addEventListener('playing',()=>{lastFrame=Date.now();firstFrame=true;onStatus(null);},{once:true});
    watchdog=setInterval(()=>{
      if(sourcePaused)return;
      if(Date.now()-lastFrame>4500&&!waiting){waiting=true;onStatus(firstFrame?'Waiting for source video…':'Waiting for the first live frame…');}
      if(Date.now()-lastFrame>18000)fail('The source stopped supplying video frames. Reopen Stream to retry.');
    },700);
    return {stop,control};
  }
  window.MinternetStreamPreview={start};
})();
