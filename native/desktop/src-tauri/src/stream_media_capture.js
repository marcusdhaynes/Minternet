// Executed only via trusted native browser commands, in the explicitly selected
// normal tab. No URL or cookie is sent to the receiver; no saved file or network.
(operation, key, expectedUrl, embedded) => {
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
    return out.filter(v=>!v.paused&&!v.ended&&v.readyState>=2&&v.videoWidth>0&&v.videoHeight>0)
      .sort((a,b)=>b.videoWidth*b.videoHeight-a.videoWidth*a.videoHeight);
  };
  const allowed=v=>!v.mediaKeys&&!v.disablePictureInPicture&&typeof v.captureStream==='function';
  if(operation==='probe'){
    const selected=videos().find(allowed);
    if (!selected) return {playing:false};
    // A start on an embedded document must be preceded by an exact one-use
    // native probe on that same document. No frame URL leaves the native
    // bridge except this explicitly selected probe response.
    if(embedded&&key){
      let used=false;const issued=Date.now(),original=location.href;
      window[probeSlot]=candidate=>{
        if(used||candidate!==key||location.href!==original||Date.now()-issued>4000)return false;
        used=true;return true;
      };
      return {playing:true,area:selected.videoWidth*selected.videoHeight,url:location.href};
    }
    return {playing:true,area:selected.videoWidth*selected.videoHeight};
  }
  if(operation==='stop'||operation==='poll'){
    return typeof window[slot]==='function' ? window[slot](operation,key) : {error:'The source video is no longer available.'};
  }
  if(operation!=='start')return {error:'Unknown stream operation.'};
  if(embedded&&(typeof window[probeSlot]!=='function'||!window[probeSlot](key)))
    return {error:'Embedded video selection expired; choose Stream again.'};
  const video=videos().find(allowed);
  if(!video)return {error:'No capturable playing video in this tab. Protected or unsupported video cannot be mirrored.'};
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
    recorder=new MediaRecorder(new MediaStream([mirrorTrack]),{mimeType:mime,videoBitsPerSecond:1800000});
  }catch(error){
    mirrorTrack?.stop();
    return {error:'The browser refused video capture: '+String(error.message||error).slice(0,180)};
  }
  const s={video,mime,chunks:[],pending:0,error:null,lease:Date.now(),stop:null};
  // The session token and encoded bytes stay in closure state, never a DOM
  // attribute or publicly-readable window object. The source page receives
  // no native IPC rights and cannot select another tab.
  const dispatch=(action,candidate)=>{
    if(candidate!==key)return {error:'The source video is no longer available.'};
    if(action==='stop'){s.stop('Stopped.');return {ok:true,tracksStopped:mirrorTrack.readyState==='ended',sourcePlaying:!video.paused&&!video.ended&&(typeof video.srcObject?.getTracks!=='function'||video.srcObject.getTracks().every(t=>t.readyState==='live'))};}
    if(action!=='poll')return {error:'Unknown video operation.'};
    if(s.video.mediaKeys||s.video.disablePictureInPicture||!s.video.isConnected||s.video.ended)
      s.stop('The source video ended or no longer permits capture.');
    if(Date.now()-s.lease>8000)s.stop("The live preview lease expired.");
    if(s.error)return {error:s.error};
    s.lease=Date.now();
    return {mime:s.mime,chunks:s.chunks.splice(0,4),paused:video.paused};
  };
  window[slot]=dispatch;
  let interval;
  const onEncrypted=()=>s.stop('Protected video cannot be mirrored.');
  const onHide=()=>s.stop('The source tab navigated.');
  s.stop=reason=>{
    if(s.error)return;
    s.error=reason;
    s.chunks.length=0;
    clearInterval(interval);
    video.removeEventListener('encrypted',onEncrypted);
    window.removeEventListener('pagehide',onHide);
    try{if(recorder.state!=='inactive')recorder.stop();}catch{}
    mirrorTrack.stop();
  };
  video.addEventListener('encrypted',onEncrypted);
  window.addEventListener('pagehide',onHide,{once:true});
  mirrorTrack.addEventListener('ended',()=>s.stop('The source video ended.'));
  mirrorTrack.addEventListener('mute',()=>{if(!video.paused)s.stop('The source video no longer grants access to frames.');});
  recorder.addEventListener('error',()=>s.stop('The browser stopped live preview encoding.'));
  // Preserve exact WebM byte order. No discontinuity or silent chunk dropping.
  let chain=Promise.resolve();
  recorder.addEventListener('dataavailable',event=>{
    if(s.error||!event.data.size)return;
    if(event.data.size>512*1024||s.chunks.length+s.pending>=8){
      s.stop('Live preview could not keep up. Reopen Stream to try again.');
      return;
    }
    s.pending++;
    chain=chain.then(async()=>{
      if(s.error)return;
      const bytes=new Uint8Array(await event.data.arrayBuffer());
      let out='';
      for(let i=0;i<bytes.length;i+=16384)out+=String.fromCharCode(...bytes.subarray(i,i+16384));
      if(!s.error)s.chunks.push(btoa(out));
    }).catch(()=>s.stop('Live preview encoding failed.')).finally(()=>s.pending--);
  });
  interval=setInterval(()=>{
    if(Date.now()-s.lease>8000||video.mediaKeys||video.disablePictureInPicture||!video.isConnected||video.ended)
      s.stop('The live preview closed or its source ended.');
  },500);
  try{recorder.start(200);}catch{ s.stop('The browser could not start live encoding.');return {error:s.error};}
  return {mime,width:video.videoWidth,height:video.videoHeight};
}
