'use strict';
(()=>{
  const $=id=>document.getElementById(id);
  const tauri=window.__TAURI__;
  const win=tauri?.window?.getCurrentWindow?.();
  const mediaElements={video:$('localVideo'),audio:$('localAudio')};
  const error=$('mediaError');
  const controls=$('playerControls'),toggle=$('togglePlayback'),scrubber=$('playbackPosition');
  const close=$('playerClose'),drag=$('dragZone'),playbackIcon=$('playbackIcon');
  const currentTime=$('currentTime'),durationTime=$('durationTime');
  const subtitleToggle=$('subtitleToggle'),subtitlePanel=$('subtitlePanel');
  const subtitlePick=$('subtitlePick'),subtitleOff=$('subtitleOff');
  const subtitleOverlay=$('subtitleOverlay'),subtitleName=$('subtitleName');
  const fullscreenToggle=$('fullscreenToggle');
  let subtitleCues=[],subtitleEnabled=false,stopHoldTimer=null,holdFired=false,fullscreenActive=false;
  const volume={level:100,muted:false};
  let current=null,url=null,sourceGeneration=0,normalizing=false,normalizingGeneration=0,usedCodecFallback=false;
  let streamSession=null,streamKey=null;
  const liveBadge=$('liveStreamBadge'),streamMute=$('streamMute'),streamVolume=$('streamVolume'),
    streamMuteWaves=$('streamMuteWaves');
  let streamState=null,streamBusy=false,seekEditing=false,volumeEditing=false;
  function streamControls(state){
    if(!state||streamKey===null)return;
    streamState=state;
    const seekable=Number.isFinite(state.seekStart)&&Number.isFinite(state.seekEnd)&&state.seekEnd>state.seekStart;
    document.body.classList.toggle('stream-nonseekable',!seekable);
    playbackIcon.innerHTML=state.paused?'<path d="m8.5 5.5 10.5 6.5-10.5 6.5V5.5Z"/>':'<path d="M8 5.5v13m8-13v13"/>';
    toggle.title=state.paused?'Play source':'Pause source';
    toggle.setAttribute('aria-label',toggle.title);
    toggle.disabled=streamBusy;
    streamMute.title=state.muted?'Unmute source':'Mute source';
    streamMute.setAttribute('aria-label',streamMute.title);
    streamMute.setAttribute('aria-pressed',String(state.muted));
    streamMuteWaves.setAttribute('d',state.muted?'M16 9l5 6m0-6-5 6':'M16 9q4 3 0 6m2-8q6 5 0 10');
    streamMute.disabled=streamBusy;streamVolume.disabled=streamBusy;
    if(!volumeEditing)streamVolume.value=String(Math.round(state.volume*100));
    streamVolume.setAttribute('aria-valuetext',Math.round(state.volume*100)+'%');
    scrubber.disabled=!seekable||streamBusy;
    if(seekable){
      if(!seekEditing){
        const progress=(state.currentTime-state.seekStart)/(state.seekEnd-state.seekStart);
        scrubber.value=String(Math.round(Math.max(0,Math.min(1,progress))*1000));
        currentTime.textContent=clock(state.currentTime);
      }
      durationTime.textContent=clock(state.seekEnd);
    }
    liveBadge.textContent=state.paused?'Paused':seekable?'Stream':'LIVE';
  }
  async function controlStream(action,value){
    if(streamKey===null||!streamSession||!streamState||streamBusy)return;
    const session=streamSession;
    streamBusy=true;streamControls(streamState);
    try{await session.control(action,value);}
    finally{
      if(streamSession===session){streamBusy=false;streamControls(streamState);showControls();}
    }
  }
  const HIDE_DELAY=5000,DRAG_THRESHOLD=5,MIN_VIDEO_WIDTH=80;
  let controlsDelay=HIDE_DELAY;
  const geometry=window.MinternetMediaGeometry;
  let controlsTimer=null,lastVideoRatio=16/9,gesture=null;
  let pendingVideoSize=null,resizingVideo=false,metadataSizedGeneration=0;
  function showControls(){
    if(current!=='video')return;
    document.body.classList.remove('controls-idle');
    clearTimeout(controlsTimer);
    if(controlsDelay>0){
      controlsTimer=setTimeout(()=>{
        if(!gesture)document.body.classList.add('controls-idle');
      },controlsDelay);
    }
  }
  function setFadeSeconds(seconds){
    if(!Number.isInteger(seconds)||seconds<0||seconds>300)return;
    controlsDelay=seconds*1000;
    showControls();
  }
  function videoRatio(){
    const v=mediaElements.video;
    return v.videoWidth>0&&v.videoHeight>0?v.videoWidth/v.videoHeight:lastVideoRatio;
  }
  async function sizeToVideo(width,anchoredPosition=null){
    if(!win||current!=='video')return;
    const dims=geometry.aspectSize(width,videoRatio(),MIN_VIDEO_WIDTH,45);
    pendingVideoSize={...dims,anchoredPosition};
    if(resizingVideo)return;
    resizingVideo=true;
    try{
      while(pendingVideoSize&&current==='video'){
        const size=pendingVideoSize;
        pendingVideoSize=null;
        await win.setSize(new tauri.window.LogicalSize(size.width,size.height));
        if(size.anchoredPosition){
          await win.setPosition(new tauri.window.PhysicalPosition(
            size.anchoredPosition.x,size.anchoredPosition.y));
        }
      }
    }catch{/* Window may have closed during resize. */}
    finally{
      resizingVideo=false;
      // Drain a pointer event that arrived during an unsuccessful size request.
      if(pendingVideoSize&&current==='video'){
        const pending=pendingVideoSize;
        pendingVideoSize=null;
        void sizeToVideo(pending.width,pending.anchoredPosition);
      }
    }
  }
  const active=()=>current&&mediaElements[current];
  // The scoped Tauri asset protocol supplies Access-Control-Allow-Origin.
  // CORS mode is set before assigning src; the shared graph waits for metadata.
  // Use native attenuation below unity and peak-protected loudness gain above unity.
  function applyVolume(){
    const ratio=Math.max(0,Math.min(6,volume.level/100));
    const level=volume.muted?0:Math.min(1,ratio);
    for(const media of Object.values(mediaElements)){
      media.muted=volume.muted;
      if(streamKey!==null)media.muted=true;
      media.volume=level;
    }
    window.__minternetAudioGain?.setLevel(Math.max(1,ratio));
  }
  async function codecFallback(generation,quiet=false){
    if(streamKey!==null||generation!==sourceGeneration||normalizing||usedCodecFallback)return false;
    if(!tauri?.core?.invoke)return false;
    normalizing=true;
    normalizingGeneration=generation;
    const media=active();
    if(!quiet){
      error.textContent='Preparing this format with the local codec engine (first use may download codecs)…';
      error.hidden=false;
    }
    try{
      const result=await tauri.core.invoke('browser_action',
        {name:'media-player-transcode',value:{kind:current}});
      if(generation!==sourceGeneration)return false;
      if(typeof result?.url!=='string')throw Error('Codec engine returned no playable media');
      usedCodecFallback=true;
      media.pause();
      media.src=result.url;
      media.load();
      error.hidden=true;
      try{await media.play();}catch{/* User can play explicitly. */}
      updateControls();
      return true;
    }catch(e){
      if(generation===sourceGeneration&&!quiet){
        fail('This codec could not be decoded: '+String(e?.message||e));
      }
      return false;
    }finally{
      if(normalizingGeneration===generation)normalizing=false;
    }
  }
  async function maybeNormalize(selection,generation){
    const name=(selection.name||'').toLowerCase();
    // Probe audio streams when the decoder is installed. This also detects
    // AC-3/E-AC-3/DTS in otherwise supported MP4 video, where Chromium can
    // render video but silently omit the incompatible audio track.
    const unusual=/\.(mkv|mka|avi|wmv|wma|flv|ape|ac3|eac3|dts|amr|aif|aiff)$/i.test(name);
    try{
      const available=await tauri?.core?.invoke('browser_action',
        {name:'media-player-codec-available',value:null});
      if(available?.ok&&(unusual||available.needsNormalization)&&generation===sourceGeneration){
        await codecFallback(generation,false);
      }
    }catch{/* Native playback still works for supported tracks. */}
  }
  function fail(message){
    error.textContent=message;error.hidden=false;
  }
  function clock(seconds){
    if(!Number.isFinite(seconds)||seconds<0)return '0:00';
    const s=Math.floor(seconds),m=Math.floor(s/60),h=Math.floor(m/60);
    return (h?h+':'+String(m%60).padStart(2,'0'):String(m))+
      ':'+String(s%60).padStart(2,'0');
  }
  function renderCaptions(){
    const media=active(),t=media?.currentTime||0;
    const cue=subtitleEnabled&&current==='video'
      ?subtitleCues.find(c=>c.start<=t&&c.end>=t):null;
    subtitleOverlay.textContent=cue?.text||'';
    subtitleOverlay.hidden=!cue;
  }
  function updateControls(){
    const media=active();if(!media||streamKey!==null)return;
    playbackIcon.innerHTML=media.paused
      ?'<path d="m8.5 5.5 10.5 6.5-10.5 6.5V5.5Z"/>'
      :'<path d="M8 5.5v13m8-13v13"/>';
    toggle.setAttribute('aria-label',media.paused?'Play · Hold to Stop':'Pause · Hold to Stop');
    scrubber.value=Number.isFinite(media.duration)&&media.duration>0?
      String(Math.round(media.currentTime/media.duration*1000)):'0';
    scrubber.disabled=!Number.isFinite(media.duration)||media.duration<=0;
    currentTime.textContent=clock(media.currentTime);
    durationTime.textContent=clock(media.duration);
    renderCaptions();
  }
  function kindFor(file){
    const ext=(file.name.split('.').pop()||'').toLowerCase();
    if(file.type.startsWith('audio/')||
       /^(mp3|aac|m4a|wav|flac|ogg|oga|opus|aiff|aif|wma|mid|midi|ape|ac3|eac3|dts|amr|mka|alac|caf|wv|tta|tak)$/.test(ext))return 'audio';
    return 'video';
  }
  async function resizeWindow(mode){
    if(!win)return;
    if(mode==='video')return sizeToVideo(410);
    try{await win.setSize(new tauri.window.LogicalSize(358,76));}catch{}
  }
  function stopStream(){
    streamSession?.stop();streamSession=null;streamKey=null;
    document.body.classList.remove('live-stream','stream-nonseekable');liveBadge.hidden=true;
    streamState=null;streamBusy=false;seekEditing=false;volumeEditing=false;
    streamMute.hidden=true;streamVolume.hidden=true;
    toggle.disabled=false;scrubber.disabled=false;
    toggle.title='Play / Pause · Hold to Stop';
  }
  function streamSmokeStage(selection,stage,metrics={}){
    if(selection?.streamSmoke===true)void tauri?.core?.invoke('browser_action',{name:'stream-media-smoke-stage',value:{stage,...metrics}}).catch(()=>{});
  }
  async function streamSmokeControls(video,finite){
    const wait=async check=>{
      const until=Date.now()+8000;
      while(Date.now()<until){
        if(check())return;
        await new Promise(resolve=>setTimeout(resolve,100));
      }
      throw Error('Source media control did not reach expected state.');
    };
    await wait(()=>!streamBusy&&streamState&&!streamState.paused);
    const nonseekable=document.body.classList.contains('stream-nonseekable');
    if(toggle.disabled||streamMute.hidden||streamVolume.hidden||
      (finite?(nonseekable||scrubber.disabled):(!nonseekable||!scrubber.disabled)))
      throw Error('Live source controls are not correctly available.');
    // Drive the actual floating player's buttons/sliders. The resulting
    // state comes back from the original selected video via native frame
    // execution, not from the muted receiver or optimistic UI toggles.
    toggle.click();await wait(()=>!streamBusy&&streamState.paused);
    const originalMute=streamState.muted,originalVolume=streamState.volume;
    streamMute.click();await wait(()=>!streamBusy&&streamState.muted!==originalMute);
    streamVolume.value='35';streamVolume.dispatchEvent(new Event('change'));
    await wait(()=>!streamBusy&&Math.abs(streamState.volume-.35)<.001);
    streamVolume.value=String(Math.round(originalVolume*100));
    streamVolume.dispatchEvent(new Event('change'));
    await wait(()=>!streamBusy&&Math.abs(streamState.volume-originalVolume)<.01);
    streamMute.click();await wait(()=>!streamBusy&&streamState.muted===originalMute);
    if(finite){
      const target=streamState.seekStart+(streamState.seekEnd-streamState.seekStart)*.4;
      if(!Number.isFinite(target)||streamState.seekEnd-streamState.seekStart<20)throw Error('Finite source timeline unavailable');
      scrubber.value='400';scrubber.dispatchEvent(new Event('change'));
      await wait(()=>!streamBusy&&streamState.paused&&Math.abs(streamState.currentTime-target)<.5);
    }
    toggle.click();await wait(()=>!streamBusy&&!streamState.paused&&video.muted);
  }
  function streamSmokeFrame(selection,video){
    if(!selection.streamSmoke)return ()=>{};
    // This fixture-only path reads pixels from the generated test video.
    // Production streams never sample or persist frames.
    const canvas=document.createElement('canvas');canvas.width=320;canvas.height=180;
    const ctx=canvas.getContext('2d',{willReadFrequently:true});
    const finite=['url','mse','blob'].includes(selection.streamSmokeFormat);
    const stamps=new Set(),colors=new Set();
    let frames=0,maxLagMs=0,reported=false,controlsChecked=false,controlsStarted=false;
    let firstAt=0,lastDistinctAt=0,lastStamp=null,maxFrameGapMs=0;
    const distinctLags=[];
    return ()=>{
      if(reported||!ctx||(controlsStarted&&!controlsChecked))return;
      try{
        ctx.drawImage(video,0,0,320,180);
        let stamp=0;
        for(let i=0;i<8;i++){
          const p=ctx.getImageData(i*40+20,140,1,1).data;
          if(p[0]+p[1]+p[2]>400)stamp|=1<<i;
        }
        const color=ctx.getImageData(20,20,1,1).data;
        if(Math.abs(color[0]-color[2])<80)return;
        const now=Date.now(),lag=(Math.floor(now/100)%256-stamp+256)%256*100;
        if(stamp!==lastStamp){
          if(lastDistinctAt)maxFrameGapMs=Math.max(maxFrameGapMs,now-lastDistinctAt);
          else firstAt=now;
          lastDistinctAt=now;lastStamp=stamp;distinctLags.push(lag);
        }
        // The watermark is a real source-wall-clock stamp, not the decoder's
        // media timeline. Black/old pixels fail these distinct-frame checks.
        maxLagMs=Math.max(maxLagMs,lag);
        stamps.add(stamp);colors.add(color[0]>color[2]?'red':'blue');frames++;
        if(frames===1||frames%8===0)streamSmokeStage(selection,'player-proof-candidate',{frames,stamps:stamps.size,colors:colors.size,lag:maxLagMs});
        if(frames>=12&&stamps.size>=10&&colors.size===2&&lastDistinctAt-firstAt>=4000){
          if(!controlsStarted){
            controlsStarted=true;
            void streamSmokeControls(video,finite).then(()=>{
              // Require fresh moving decoded frames after resume, too.
              controlsChecked=true;frames=0;stamps.clear();colors.clear();maxLagMs=0;
              firstAt=0;lastDistinctAt=0;lastStamp=null;maxFrameGapMs=0;distinctLags.length=0;
            }).catch(e=>{reported=true;streamSmokeStage(selection,'player-proof-rejected');fail(String(e));});
            return;
          }
          reported=true;
          const ordered=distinctLags.slice().sort((a,b)=>a-b);
          const p50LagMs=ordered[Math.floor(ordered.length*.5)],p95LagMs=ordered[Math.floor(ordered.length*.95)];
          void tauri.core.invoke('browser_action',{name:'stream-media-smoke-proof',
            value:{frames,distinct:stamps.size,colors:colors.size,maxLagMs,p50LagMs,p95LagMs,maxFrameGapMs,sustainedMs:lastDistinctAt-firstAt,muted:video.muted,controlsChecked,seekChecked:finite&&controlsChecked}})
            .then(()=>{streamSmokeStage(selection,'player-proof-accepted');close.click();}).catch(e=>{streamSmokeStage(selection,'player-proof-rejected');fail(String(e));});
        }
      }catch{streamSmokeStage(selection,'player-pixel-read-failed');}
    };
  }
  async function selectStream(selection){
    if(selection.key===streamKey)return;
    streamSmokeStage(selection,'player-selection-received');
    stopStream();
    ++sourceGeneration;
    const generation=sourceGeneration;
    streamKey=selection.key;
    for(const media of Object.values(mediaElements)){
      media.pause();media.removeAttribute('src');media.hidden=true;media.load();
    }
    current='video';document.body.dataset.mode='video';
    document.body.classList.add('live-stream','stream-nonseekable');
    toggle.disabled=true;streamMute.hidden=false;streamVolume.hidden=false;
    streamMute.disabled=true;streamVolume.disabled=true;scrubber.disabled=true;
    controls.hidden=false;liveBadge.hidden=false;
    liveBadge.textContent='Connecting…';
    subtitlePanel.hidden=true;subtitleOverlay.hidden=true;subtitleEnabled=false;subtitleCues=[];
    metadataSizedGeneration=0;
    error.hidden=true;
    mediaElements.video.hidden=false;
    if(selection.width>0&&selection.height>0)lastVideoRatio=selection.width/selection.height;
    try{
      streamSession=window.MinternetStreamPreview.start(mediaElements.video,selection,{
        command:(name,value)=>tauri.core.invoke('browser_action',{name,value}),
        onStatus:message=>{
          if(sourceGeneration!==generation)return;
          if(message){streamSmokeStage(selection,'player-status-waiting');liveBadge.textContent='Stream waiting';fail(message);}
          else{if(streamState)streamControls(streamState);error.hidden=true;}
        },
        onState:state=>{if(sourceGeneration===generation)streamControls(state);},
        onControlError:message=>{if(sourceGeneration===generation)fail(message);},
        onFrame:streamSmokeFrame(selection,mediaElements.video),
        onStage:stage=>streamSmokeStage(selection,stage)
      });
      await resizeWindow('video');
      showControls();await win?.show();
    }catch(e){
      streamSmokeStage(selection,'player-selection-failed');
      fail(String(e.message||e));
      void tauri?.core?.invoke('browser_action',{name:'stream-media-stop',value:{key:selection.key}}).catch(()=>{});
    }
  }
  async function selectSource(selection){
    if(selection?.stream===true)return selectStream(selection);

    if(!selection || typeof selection.url!=='string' ||
       !(['http://asset.localhost/','https://asset.localhost/','asset://localhost/']
            .some(prefix=>selection.url.startsWith(prefix)))){
      fail('Cannot open the selected local file.');
      return;
    }
    stopStream();
    // Only a native OS-selected local file is accessible via Tauri's
    // single-file scoped, byte-range streaming asset protocol.
    for(const media of Object.values(mediaElements)){
      media.pause();media.removeAttribute('src');media.hidden=true;media.load();
    }
    url=selection.url;
    const generation=++sourceGeneration;
    usedCodecFallback=false;
    normalizing=false;
    normalizingGeneration=0;
    error.hidden=true;
    current=kindFor({name:selection.name||'',type:selection.mime||''});
    document.body.dataset.mode=current;
    controls.hidden=false;
    subtitlePanel.hidden=true;
    subtitleOverlay.hidden=true;
    subtitleCues=[];subtitleEnabled=false;
    subtitleName.textContent='Off';
    subtitleToggle.setAttribute('aria-pressed','false');
    subtitleToggle.setAttribute('aria-expanded','false');
    document.body.classList.remove('controls-idle');
    clearTimeout(controlsTimer);
    metadataSizedGeneration=0;
    const media=active();
    media.hidden=false;
    if(selection.smoke){
      media.addEventListener('loadedmetadata',()=>{
        void tauri?.core?.invoke('browser_action',{
          name:'media-player-smoke-proof',value:{duration:media.duration}
        }).catch(()=>{});
      },{once:true});
    }
    media.src=url;media.load();
    // Native attenuation and CORS-authorized gain share a single output path.
    applyVolume();
    await resizeWindow(current);
    if(current==='video')showControls();
    await win?.show(); // the native file picker has already finished
    updateControls();
    try{await media.play();}catch{/* A codec fallback may still succeed. */}
    updateControls();
    void maybeNormalize(selection,generation);
  }
  // Query the latest selection after initial load, eliminating the race
  // where the window opens before the event listener is installed.
  async function startSelectedMedia(){
    try{
      const selected=await tauri?.core?.invoke('browser_action',
        {name:'media-player-current',value:null});
      if(selected?.url||selected?.stream===true)await selectSource(selected);
      else await win?.close();
    }catch{await win?.close();}
  }
  if(tauri?.event){
    void tauri.event.listen('minternet:media-selected',event=>{
      void selectSource(event.payload);
    }).catch(()=>{});
  }
  void startSelectedMedia();
  // Marmalade-style play/pause; a deliberate hold stops and rewinds without
  // opening Explorer or discarding the current selected media file.
  function stopPlayback(){
    const media=active();if(!media)return;
    media.pause();
    try{media.currentTime=0;}catch{}
    updateControls();
    showControls();
  }
  toggle.addEventListener('pointerdown',event=>{
    if(event.button!==0||streamKey!==null)return;
    holdFired=false;
    clearTimeout(stopHoldTimer);
    stopHoldTimer=setTimeout(()=>{holdFired=true;stopPlayback();},600);
  });
  for(const type of ['pointerup','pointercancel','pointerleave'])
    toggle.addEventListener(type,()=>clearTimeout(stopHoldTimer));
  toggle.addEventListener('click',async()=>{
    if(streamKey!==null){if(streamState)void controlStream(streamState.paused?'play':'pause');return;}
    if(holdFired){holdFired=false;return;}
    const media=active();if(!media)return;
    if(media.paused){
      try{await media.play();}catch(e){
        if(e?.name==='NotSupportedError')void codecFallback(sourceGeneration);
        else if(e?.name!=='NotAllowedError')fail('Playback failed: '+String(e?.message||e));
      }
    }else media.pause();
    updateControls();
  });
  subtitleToggle.addEventListener('click',()=>{
    if(current!=='video'||streamKey!==null)return;
    subtitlePanel.hidden=!subtitlePanel.hidden;
    subtitleToggle.setAttribute('aria-expanded',String(!subtitlePanel.hidden));
    showControls();
  });
  subtitlePick.addEventListener('click',async()=>{
    if(!tauri?.core?.invoke)return;
    try{
      const chosen=await tauri.core.invoke('browser_action',
        {name:'media-player-subtitle-pick',value:null});
      if(chosen?.cancelled)return;
      const parsed=window.MinternetSubtitles.parse(chosen.content||'',chosen.name||'');
      if(!parsed.length){fail('No valid subtitle cues found in this file.');return;}
      subtitleCues=parsed;subtitleEnabled=true;
      subtitleName.textContent=chosen.name;
      subtitleToggle.setAttribute('aria-pressed','true');
      subtitlePanel.hidden=true;
      subtitleToggle.setAttribute('aria-expanded','false');
      error.hidden=true;
      renderCaptions();showControls();
    }catch(e){fail('Could not load subtitles: '+String(e?.message||e));}
  });
  subtitleOff.addEventListener('click',()=>{
    subtitleEnabled=false;subtitleCues=[];
    subtitleOverlay.textContent='';subtitleOverlay.hidden=true;
    subtitleName.textContent='Off';
    subtitleToggle.setAttribute('aria-pressed','false');
    subtitleToggle.setAttribute('aria-expanded','false');
    subtitlePanel.hidden=true;showControls();
  });
  fullscreenToggle.addEventListener('click',async()=>{
    if(!win||current!=='video')return;
    try{
      const full=await win.isFullscreen();
      await win.setFullscreen(!full);
      fullscreenActive=!full;
      fullscreenToggle.setAttribute('aria-pressed',String(!full));
      fullscreenToggle.title=full?'Full Screen':'Exit Full Screen';
      showControls();
    }catch(e){fail('Full screen failed: '+String(e?.message||e));}
  });
  streamMute.addEventListener('click',()=>{if(streamState)void controlStream('mute',!streamState.muted);});
  streamVolume.addEventListener('input',()=>{volumeEditing=true;});
  streamVolume.addEventListener('change',()=>{
    volumeEditing=false;void controlStream('volume',Number(streamVolume.value)/100);
  });
  streamVolume.addEventListener('blur',()=>{volumeEditing=false;});
  scrubber.addEventListener('change',()=>{
    if(streamKey!==null&&streamState&&Number.isFinite(streamState.seekStart)&&Number.isFinite(streamState.seekEnd)){
      seekEditing=false;
      void controlStream('seek',streamState.seekStart+(streamState.seekEnd-streamState.seekStart)*Number(scrubber.value)/1000);
    }
  });
  scrubber.addEventListener('blur',()=>{seekEditing=false;});
  scrubber.addEventListener('input',()=>{
    if(streamKey!==null){
      if(streamState&&Number.isFinite(streamState.seekStart)&&Number.isFinite(streamState.seekEnd)){
        seekEditing=true;currentTime.textContent=clock(streamState.seekStart+(streamState.seekEnd-streamState.seekStart)*Number(scrubber.value)/1000);
      }
      return;
    }
    const media=active();
    if(media&&Number.isFinite(media.duration)&&media.duration>0){
      media.currentTime=media.duration*Number(scrubber.value)/1000;
    }
  });
  for(const media of Object.values(mediaElements)){
    for(const name of ['durationchange','loadedmetadata','timeupdate','play','pause','ended','seeked'])
      media.addEventListener(name,updateControls);
    media.addEventListener('error',()=>{
      if(media!==active()||streamKey!==null)return;
      if(usedCodecFallback){
        fail('The local codec engine could not play this file.');
      }else if(!normalizing){
        void codecFallback(sourceGeneration);
      }
    });
  }
  mediaElements.video.addEventListener('loadedmetadata',()=>{
    const ratio=videoRatio();
    if(Number.isFinite(ratio)&&ratio>0)lastVideoRatio=ratio;
    const first=metadataSizedGeneration!==sourceGeneration;
    metadataSizedGeneration=sourceGeneration;
    // Codec fallback may fire loadedmetadata a second time. Keep chosen size.
    void sizeToVideo(first?Math.round(258*lastVideoRatio):window.innerWidth);
  });
  const root=document.querySelector('.player-root');
  root.addEventListener('pointermove',showControls);
  root.addEventListener('pointerenter',showControls);
  root.addEventListener('pointerdown',showControls);
  controls.addEventListener('focusin',showControls);
  controls.addEventListener('input',showControls);
  // All four edges and all corners resize. In addition, Shift+drag or
  // right-drag anywhere in the video resizes without sacrificing left-drag
  // to move, or a click to toggle playback.
  const EDGE_HIT=13;
  function edgeAt(event){
    const bounds=root.getBoundingClientRect();
    const x=event.clientX-bounds.left,y=event.clientY-bounds.top;
    return (x<=EDGE_HIT?'l':x>=bounds.width-EDGE_HIT?'r':'')+
           (y<=EDGE_HIT?'t':y>=bounds.height-EDGE_HIT?'b':'');
  }
  function edgeCursor(edges){
    if(edges==='lt'||edges==='rb')return 'nwse-resize';
    if(edges==='rt'||edges==='lb')return 'nesw-resize';
    if(edges==='l'||edges==='r')return 'ew-resize';
    if(edges==='t'||edges==='b')return 'ns-resize';
    return 'grab';
  }
  function startGesture(event){
    if(!win||current!=='video'||(event.button!==0&&event.button!==2))return;
    if(event.target.closest?.('.player-controls,.player-close,.subtitle-popover,#mediaError'))
      return;
    const edges=edgeAt(event);
    const isResize=Boolean(edges)||event.shiftKey||event.button===2;
    // Arbitrary-surface resizes anchor at the lower-right corner.
    const anchor=edges||'rb';
    event.preventDefault();
    event.stopPropagation();
    const g={x:event.screenX,y:event.screenY,resize:isResize,edges:anchor,
      width:window.innerWidth,height:window.innerHeight,
      dragged:false,requestedWidth:window.innerWidth,
      initialPosition:null,scale:1,desiredPosition:null};
    gesture=g;
    root.setPointerCapture?.(event.pointerId);
    if(isResize){
      void Promise.all([win.outerPosition(),win.scaleFactor()]).then(([position,scale])=>{
        g.initialPosition=position;
        g.scale=Number.isFinite(scale)&&scale>0?scale:1;
        if(g.dragged)applyResizeGesture(g);
      }).catch(()=>{});
    }
    showControls();
  }
  function applyResizeGesture(g){
    if(!g.initialPosition)return;
    const ratio=videoRatio(),dx=g.deltaX||0,dy=g.deltaY||0;
    const side=g.edges;
    const xWidth=side.includes('l')?-dx:dx;
    const yWidth=(side.includes('t')?-dy:dy)*ratio;
    let change;
    if(side.length===2){
      change=Math.abs(xWidth)>=Math.abs(yWidth)?xWidth:yWidth;
    }else if(side.includes('l')||side.includes('r'))change=xWidth;
    else change=yWidth;
    const dims=geometry.aspectSize(g.width+change,ratio,MIN_VIDEO_WIDTH,45);
    g.requestedWidth=dims.width;
    const pos={
      x:Math.round(g.initialPosition.x+
        (side.includes('l')?(g.width-dims.width)*g.scale:0)),
      y:Math.round(g.initialPosition.y+
        (side.includes('t')?(g.height-dims.height)*g.scale:0))
    };
    g.desiredPosition=pos;
    void sizeToVideo(g.requestedWidth,pos);
  }
  function moveGesture(event){
    if(!gesture)return;
    const g=gesture;
    g.deltaX=event.screenX-g.x;
    g.deltaY=event.screenY-g.y;
    if(!g.dragged&&Math.hypot(g.deltaX,g.deltaY)<DRAG_THRESHOLD)return;
    g.dragged=true;
    if(g.resize)applyResizeGesture(g);
    else{
      gesture=null;
      // startDragging may enter the native Windows modal move loop. Snap on
      // its release as well as onMoved; relying on debounced onMoved alone
      // misses the final position on some WebView2 runtimes.
      void win.startDragging().then(()=>{
        void snapToEdge();
        setTimeout(()=>{void snapToEdge();},140);
      }).catch(()=>{});

    }
  }
  function endGesture(event){
    if(!gesture)return;
    const g=gesture;gesture=null;
    if(g.resize&&g.dragged){
      applyResizeGesture(g);
      setTimeout(()=>{void snapToEdge();},140);
    }
    if(!g.dragged&&!g.resize&&event.type==='pointerup')toggle.click();
    showControls();
  }
  root.addEventListener('pointerdown',startGesture,true);
  mediaElements.video.addEventListener('pointermove',event=>{
    if(!gesture&&current==='video')mediaElements.video.style.cursor=
      edgeCursor(edgeAt(event));
  });
  root.addEventListener('contextmenu',event=>{
    if(current==='video')event.preventDefault();
  });
  window.addEventListener('pointermove',moveGesture);
  window.addEventListener('pointerup',endGesture);
  window.addEventListener('pointercancel',()=>{gesture=null;});
  // Audio-only mini-player remains movable through its unobtrusive title strip.
  drag.addEventListener('pointerdown',event=>{
    if(current!=='audio'||event.button!==0||!win)return;
    event.preventDefault();
    void win.startDragging().then(()=>{
      void snapToEdge();setTimeout(()=>{void snapToEdge();},140);
    }).catch(()=>{});
  });
  close.addEventListener('click',()=>{
    stopStream();
    for(const media of Object.values(mediaElements))media.pause();
    // Native scope grants live only for the media selected in this session.
    void win?.close();
  });
  // Resizing is managed above to preserve the selected video's aspect ratio.
  // Snap flush to the browser's inner content edges (not just the outer
  // desktop corners) and to the monitor work area, which excludes taskbars.
  // Every coordinate in snapPosition is a physical pixel for DPI correctness.
  const SNAP=40; // Physical pixels: usable even at 125–200% display scaling.
  let snapTimer=null,snapping=false;
  async function snapToEdge(){
    if(!win||snapping||fullscreenActive||gesture?.resize||resizingVideo)return;
    snapping=true;
    try{
      const [monitor,position,size,targets]=await Promise.all([
        win.currentMonitor(),win.outerPosition(),win.outerSize(),
        tauri?.core?.invoke('browser_action',
          {name:'media-player-snap-targets',value:null}).catch(()=>null)
      ]);
      if(!monitor)return;
      const area=monitor.workArea||{position:monitor.position,size:monitor.size};
      const workArea={
        left:area.position.x,top:area.position.y,
        right:area.position.x+area.size.width,
        bottom:area.position.y+area.size.height
      };
      const next=geometry.snapPosition(position,size,targets?.viewport,workArea,SNAP);
      if(next.x!==position.x||next.y!==position.y){
        await win.setPosition(new tauri.window.PhysicalPosition(next.x,next.y));
      }
    }catch{}finally{snapping=false;}
  }
  if(win){
    void win.onMoved(()=>{
      if(snapping||fullscreenActive)return;
      if(snapTimer!==null)clearTimeout(snapTimer);
      snapTimer=setTimeout(()=>{snapTimer=null;void snapToEdge();},175);
    }).catch(()=>{});
  }
  if(tauri?.event){
    void tauri.event.listen('minternet:miniplayer-settings',event=>{
      setFadeSeconds(event.payload?.fadeSeconds);
    }).catch(()=>{});
  }
  if(tauri?.core){
    void tauri.core.invoke('browser_action',
      {name:'media-player-settings-get',value:null})
      .then(preferences=>setFadeSeconds(preferences?.fadeSeconds)).catch(()=>{});
  }
  if(tauri?.event){
    void tauri.event.listen('minternet:media-volume',event=>{
      const v=event.payload||{};
      if(Number.isFinite(v.level))volume.level=v.level;
      if(typeof v.muted==='boolean')volume.muted=v.muted;
      void applyVolume();
    }).catch(()=>{});
  }
  if(tauri?.core){
    void tauri.core.invoke('browser_action',{name:'volume-get',value:null})
      .then(v=>{
        if(Number.isFinite(v?.level))volume.level=v.level;
        if(typeof v?.muted==='boolean')volume.muted=v.muted;
        return applyVolume();
      }).catch(()=>{});
  }
  window.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&!subtitlePanel.hidden){
      subtitlePanel.hidden=true;subtitleToggle.setAttribute('aria-expanded','false');return;
    }
    if(event.key==='Escape'&&current){
      void win?.isFullscreen().then(full=>{
        if(full){
          fullscreenActive=false;
          void win.setFullscreen(false);
          fullscreenToggle.setAttribute('aria-pressed','false');
        }
        else close.click();
      }).catch(()=>close.click());return;
    }
    if(event.key===' '&&current&&event.target!==scrubber&&event.target!==streamVolume&&!event.target.closest?.('button')){
      event.preventDefault();toggle.click();
    }
  });
})();
