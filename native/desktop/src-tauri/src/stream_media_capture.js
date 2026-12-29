// Executed only via trusted native browser commands, in the explicitly selected
// normal tab. No URL or cookie is sent to the receiver; no saved file or network.
(operation, key, expectedUrl, embedded, control) => {
  'use strict';
  if (embedded) {
    // Honor sandboxed/opaque documents and ordinary media restrictions.
    if (!['http:', 'https:'].includes(location.protocol) || self.origin === 'null')
      return {error:'Embedded video document is not eligible.'};
    if (operation !== 'probe' && location.href !== expectedUrl)
      return {error:'The embedded video frame navigated.'};
  } else if (location.href !== expectedUrl) return {error:'The source tab navigated.'};
  const probeSlot='__minternetLiveVideoFrameGrant';
  const slot='__minternetLiveVideoPreview';
  // Rank actual screen-space video, not decoded source resolution. Hidden,
  // 1px, zero-area or offscreen elements cannot win over the player's view.
  // Respect local styling and same-origin frame geometry; cross-origin frame
  // discovery remains native and reports only its own visible viewport.
  const viewportArea=v=>{
    try{
      let doc=v.ownerDocument,el=v,r=v.getBoundingClientRect();
      let left=r.left,top=r.top,right=r.right,bottom=r.bottom;
      for(let depth=0;doc&&depth<8;depth++){
        const win=doc.defaultView;
        if(!win||!doc.documentElement)return 0;
        for(let node=el,count=0;node&&count<100;node=node.parentElement||node.getRootNode?.()?.host,count++){
          const style=win.getComputedStyle(node);
          if(style.display==='none'||style.visibility==='hidden'||style.visibility==='collapse'||Number(style.opacity)<=.01)return 0;
          if(node!==el&&typeof node.getBoundingClientRect==='function'){
            const box=node.getBoundingClientRect(),clips=v=>['hidden','clip','auto','scroll'].includes(v);
            if(clips(style.overflowX)){left=Math.max(left,box.left);right=Math.min(right,box.right);}
            if(clips(style.overflowY)){top=Math.max(top,box.top);bottom=Math.min(bottom,box.bottom);}
          }
        }
        let width=win.innerWidth||doc.documentElement.clientWidth,height=win.innerHeight||doc.documentElement.clientHeight;
        left=Math.max(0,left);top=Math.max(0,top);right=Math.min(width,right);bottom=Math.min(height,bottom);
        if(right-left<2||bottom-top<2)return 0;
        let frame=null;try{frame=win.frameElement;}catch{}
        if(!frame)return Math.round(Math.min(right-left,16384)*Math.min(bottom-top,16384));
        r=frame.getBoundingClientRect();
        // Map the child viewport into its displayed parent frame. Account for
        // scaling and clipping, including a hidden/offscreen same-origin frame.
        const sx=r.width/width,sy=r.height/height;
        left=r.left+left*sx;right=r.left+right*sx;top=r.top+top*sy;bottom=r.top+bottom*sy;
        el=frame;doc=frame.ownerDocument;
      }
    }catch{}
    return 0;
  };
  const videos=()=>{
    const out=[],seen=new Set();
    function scan(root,depth){
      if(!root||depth>5||seen.has(root)||seen.size>64)return;
      seen.add(root);
      for(const v of root.querySelectorAll('video'))out.push(v);
      for(const element of root.querySelectorAll('*')){
        if(element.shadowRoot)scan(element.shadowRoot,depth+1);
        if(element.tagName==='IFRAME')try{scan(element.contentDocument,depth+1);}catch{}
      }
    }
    scan(document,0);
    return [...new Set(out)].filter(v=>!v.paused&&!v.ended&&v.readyState>=2&&v.videoWidth>0&&v.videoHeight>0)
      .map(v=>({v,area:viewportArea(v)})).filter(x=>x.area>0)
      .sort((a,b)=>b.area-a.area);
  };
  const allowed=v=>!v.mediaKeys&&!v.disablePictureInPicture&&typeof v.captureStream==='function';
  if(operation==='probe'){
    const candidate=videos().find(({v})=>allowed(v));
    if (!candidate) return {playing:false};
    const {v:selected,area}=candidate;
    // A start in any document must be preceded by an exact one-use native
    // probe on that same document. No frame URL leaves the native bridge
    // except this explicitly selected embedded probe response.
    if(key){
      let used=false;const issued=Date.now(),original=location.href;
      window[probeSlot]=candidate=>{
        if(used||candidate!==key||location.href!==original||Date.now()-issued>4000)return false;
        used=true;return selected;
      };
      return {playing:true,area,...(embedded?{url:location.href}:{})};
    }
    return {playing:true,area};
  }
  if(operation==='stop'||operation==='poll'||operation==='control'){
    return typeof window[slot]==='function' ? window[slot](operation,key,control) : {error:'The source video is no longer available.'};
  }
  if(operation!=='start')return {error:'Unknown stream operation.'};
  // The selection must still refer to the same playing video the native
  // browser probed. Never silently switch to a different source at start.
  const video=typeof window[probeSlot]==='function'?window[probeSlot](key):null;
  if(!video||!allowed(video)||video.paused||video.ended||!video.isConnected||viewportArea(video)<=0)
    return {error:'Video selection expired or changed; choose Stream again.'};
  const mime=['video/webm;codecs=vp8','video/webm;codecs=vp9'].find(type=>window.MediaRecorder?.isTypeSupported(type));
  if(!mime)return {error:'This browser does not support the live preview codec.'};
  let mirrorTrack,recorder;
  try{
    const captured=video.captureStream();
    const tracks=captured.getVideoTracks();
    // A srcObject-backed video can return tracks shared with its own
    // source. Never stop any of those tracks (including captured audio).
    // Clone only the video track and retain no original stream reference.
    if(tracks.length!==1||tracks[0].readyState!=='live'||tracks[0].muted)
      throw Error('The video does not grant access to its frames.');
    mirrorTrack=tracks[0].clone();
    // Only stop distinct, proven non-source tracks if the original stream
    // explicitly exposes its own track identities. A URL-backed source has
    // no such witness; release those references instead of guessing owners.
    if(typeof video.srcObject?.getTracks==='function'){
      const originals=video.srcObject.getTracks();
      captured.getTracks().filter(t=>!originals.some(o=>o===t||o.id===t.id)).forEach(t=>t.stop());
    }
    const input=new MediaStream([mirrorTrack]);
    // Shorter keyframe intervals limit time spent decoding an old GOP
    // when the rolling player must catch up. Older engines may ignore the
    // optional setting; preserve compatibility with their VP8/9 encoder.
    try{recorder=new MediaRecorder(input,{mimeType:mime,videoBitsPerSecond:1800000,videoKeyFrameIntervalDuration:1000});}
    catch{recorder=new MediaRecorder(input,{mimeType:mime,videoBitsPerSecond:1800000});}
  }catch(error){
    mirrorTrack?.stop();
    return {error:'The browser refused video capture: '+String(error.message||error).slice(0,180)};
  }
  const s={video,mime,chunks:[],pending:0,error:null,lease:Date.now(),stop:null};
  // The session token and encoded bytes stay in closure state, never a DOM
  // attribute or publicly-readable window object. The source page receives
  // no native IPC rights and cannot select another tab.
  const snapshot=()=>{
    const duration=Number.isFinite(video.duration)&&video.duration>0?video.duration:null;
    let seekStart=null,seekEnd=null;
    if(duration!==null){
      for(let i=0;i<Math.min(video.seekable?.length||0,32);i++){
        const start=video.seekable.start(i),end=video.seekable.end(i);
        if(Number.isFinite(start)&&Number.isFinite(end)&&start>=0&&end>start&&end<=duration+0.01){
          // Use the actual available continuous range, not the receiver's
          // rolling MSE buffer or an inaccessible gap in the source.
          if(seekStart===null||(video.currentTime>=start&&video.currentTime<=end)){
            seekStart=start;seekEnd=Math.min(end,duration);
          }
        }
      }
    }
    return {paused:video.paused,muted:video.muted,volume:Number.isFinite(video.volume)?video.volume:1,
      currentTime:Number.isFinite(video.currentTime)?Math.max(0,video.currentTime):0,duration,seekStart,seekEnd};
  };
  let controlError=null,lastFlush=Date.now(),lastData=Date.now(),seekGrace=0;
  const dispatch=(action,candidate,command)=>{
    if(candidate!==key)return {error:'The source video is no longer available.'};
    if(action==='stop'){s.stop('Stopped.');return {ok:true,tracksStopped:mirrorTrack.readyState==='ended',sourcePlaying:!video.paused&&!video.ended&&(typeof video.srcObject?.getTracks!=='function'||video.srcObject.getTracks().every(t=>t.readyState==='live'))};}
    if(action!=='poll'&&action!=='control')return {error:'Unknown video operation.'};
    if(s.video.mediaKeys||s.video.disablePictureInPicture||!s.video.isConnected||s.video.ended)
      s.stop('The source video ended or no longer permits capture.');
    if(Date.now()-s.lease>8000)s.stop("The live preview lease expired.");
    if(s.error)return {error:s.error};
    s.lease=Date.now();
    if(action==='control'){
      controlError=null;
      try{
        switch(command?.action){
          case 'play': if(video.paused)seekGrace=Date.now()+2500;Promise.resolve(video.play()).catch(()=>{controlError='The source refused playback. Use its tab to resume.';});break;
          case 'pause': video.pause();break;
          case 'mute': if(typeof command.value!=='boolean')throw Error();video.muted=command.value;break;
          case 'volume': if(!Number.isFinite(command.value)||command.value<0||command.value>1)throw Error();video.volume=command.value;break;
          case 'seek': {
            const state=snapshot(),time=command.value;
            if(!Number.isFinite(time)||state.seekStart===null||time<state.seekStart||time>state.seekEnd)
              return {ok:false,reason:'That position is not seekable.',state};
            seekGrace=Date.now()+2500;video.currentTime=time;break;
          }
          default: return {ok:false,reason:'Unsupported source control.',state:snapshot()};
        }
      }catch{return {ok:false,reason:'The source rejected this media control.',state:snapshot()};}
      return {ok:true,state:snapshot()};
    }
    // A hidden source document may delay recorder timeslice timers.
    // An already-authorized native poll can prompt a bounded flush without
    // introducing a second timer or forcing new frames from protected media.
    const now=Date.now();
    if(!video.paused&&!mirrorTrack.muted&&recorder.state==='recording'&&
       !s.chunks.length&&now-lastData>160&&now-lastFlush>160){
      lastFlush=now;
      try{recorder.requestData?.();}catch{}
    }
    if(mirrorTrack.muted&&!video.paused&&now>seekGrace){
      s.stop('The source video no longer grants access to frames.');return {error:s.error};
    }
    const state=snapshot(),message=controlError;controlError=null;
    return {mime:s.mime,chunks:s.chunks.splice(0,4),paused:state.paused,state,controlError:message};
  };
  window[slot]=dispatch;
  let interval;
  const onEncrypted=()=>s.stop('Protected video cannot be mirrored.');
  const onHide=()=>s.stop('The source tab navigated.');
  const onResume=()=>{if(mirrorTrack.muted)seekGrace=Date.now()+2500;};
  s.stop=reason=>{
    if(s.error)return;
    s.error=reason;
    s.chunks.length=0;
    clearInterval(interval);
    video.removeEventListener('encrypted',onEncrypted);
    video.removeEventListener('play',onResume);
    window.removeEventListener('pagehide',onHide);
    try{if(recorder.state!=='inactive')recorder.stop();}catch{}
    mirrorTrack.stop();
  };
  video.addEventListener('encrypted',onEncrypted);
  video.addEventListener('play',onResume);
  window.addEventListener('pagehide',onHide,{once:true});
  mirrorTrack.addEventListener('ended',()=>s.stop('The source video ended.'));
  mirrorTrack.addEventListener('mute',()=>{
    // Explicit or tab-side seek may briefly mute the clone. Do not read
    // unavailable frames; allow only a short recovery interval, with the
    // existing encrypted/mediaKeys/disabled-PiP checks still authoritative.
    if(video.seeking&&!video.mediaKeys&&!video.disablePictureInPicture)seekGrace=Date.now()+2500;
    if(!video.paused&&Date.now()>seekGrace)s.stop('The source video no longer grants access to frames.');
  });
  recorder.addEventListener('error',()=>s.stop('The browser stopped live preview encoding.'));
  // Preserve exact WebM byte order. No discontinuity or silent chunk dropping.
  let chain=Promise.resolve();
  recorder.addEventListener('dataavailable',event=>{
    if(s.error||!event.data.size)return;
    lastData=Date.now();
    if(event.data.size>512*1024||s.chunks.length+s.pending>=8){
      s.stop('Live preview could not keep up. Reopen Stream to try again.');
      return;
    }
    s.pending++;
    chain=chain.then(async()=>{
      if(s.error)return;
      const bytes=new Uint8Array(await event.data.arrayBuffer());
      let encoded;
      if(typeof bytes.toBase64==='function')encoded=bytes.toBase64();
      else{
        let out='';
        for(let i=0;i<bytes.length;i+=16384)out+=String.fromCharCode(...bytes.subarray(i,i+16384));
        encoded=btoa(out);
      }
      if(!s.error)s.chunks.push(encoded);
    }).catch(()=>s.stop('Live preview encoding failed.')).finally(()=>s.pending--);
  });
  interval=setInterval(()=>{
    if(Date.now()-s.lease>8000||video.mediaKeys||video.disablePictureInPicture||!video.isConnected||video.ended)
      s.stop('The live preview closed or its source ended.');
  },500);
  try{recorder.start(100);}catch{ s.stop('The browser could not start live encoding.');return {error:s.error};}
  return {mime,width:video.videoWidth,height:video.videoHeight};
}
