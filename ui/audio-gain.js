'use strict';
// No privileged IPC. Above unity, target perceived loudness rather than
// multiplying sample amplitude directly; use a shared compressor and peak guard.
(() => {
  if(window.__minternetAudioGain?.setLevel)return;
  const state={level:1,context:null,sources:new WeakMap(),fallback:new WeakMap(),graph:null,watcher:null,queued:false,resuming:false,observedRoots:new WeakSet(),eventRoots:new WeakSet()};
  // Exact app origin, with guest detection independent of the host's browser.
  const marmaladeGuest=()=>{
    const official=location.protocol==='https:'&&(['marmaladeum.com','www.marmaladeum.com'].includes(location.hostname)||(location.hostname==='marcusdhaynes.github.io'&&/^\/MarmaladePlayer(?:\/|$)/.test(location.pathname)));
    if(!official)return false;
    const state=window.MarmaladeAddonBridge?.state;
    return state?state.role==='guest':new URLSearchParams(location.search).has('room');
  };
  const allowed=media=>{
    if(media.mediaKeys)return false;
    if(media.srcObject)return true;
    // A successfully loaded CORS-enabled media element is eligible. Do not
    // attach before metadata: a CORS failure would otherwise silence it.
    if(typeof media.readyState==='number'&&media.readyState<1)return false;
    const address=media.currentSrc||media.src;
    if(!address)return false;
    try{
      const url=new URL(address,location.href);
      return url.origin===location.origin ||
        (media.crossOrigin!==null&&media.crossOrigin!==undefined);
    }catch{return false;}
  };
  function context(){
    if(state.context?.state==='closed')return null;
    try{
      const AudioContext=window.AudioContext||window.webkitAudioContext;
      if(!AudioContext)return null;
      if(!state.context)state.context=new AudioContext();
      return state.context;
    }catch{return null;}
  }
  // Approximate loudness doubling per +10 dB. This is a target, not
  // a guarantee: source crest factor, device headroom and hearing vary.
  const loudnessGain=ratio=>ratio<=1?ratio:Math.pow(ratio,10/(20*Math.log10(2)));
  const ceiling=Math.pow(10,-1.5/20),knee=0.65,scale=32;
  const threshold=-4,compressionRatio=20;
  // Web Audio's compressor has built-in makeup gain. Compensate its
  // nominal value so quiet samples retain the intended gain curve.
  const makeupCompensation=Math.pow(10,(threshold*(1-1/compressionRatio)*0.6)/20);
  function peakCurve(){
    // Scale the input before the waveshaper to leave room for peaks.
    // The curve is linear below the knee, monotonic and bounded; no hard
    // clipping at +/-1. Oversampling reduces distortion from the safety stage.
    const curve=new Float32Array(32769);
    for(let i=0;i<curve.length;i++){
      const x=(2*i/(curve.length-1)-1)*scale;
      const a=Math.abs(x);
      curve[i]=Math.sign(x)*(a<=knee?a:
        knee+(ceiling-knee)*(1-Math.exp(-(a-knee)/(ceiling-knee))));
    }
    return curve;
  }
  function updateGraph(graph,ratio){
    const boost=ratio>1;
    graph.dry.gain.value=boost?0:ratio;
    graph.drive.gain.value=boost?loudnessGain(ratio):1;
    graph.wet.gain.value=boost?1:0;
  }
  function graphFor(ctx){
    if(state.graph)return state.graph;
    const input=ctx.createGain(),dry=ctx.createGain(),drive=ctx.createGain();
    const compressor=ctx.createDynamicsCompressor(),pad=ctx.createGain();
    const peak=ctx.createWaveShaper(),wet=ctx.createGain();
    compressor.threshold.value=threshold;
    compressor.knee.value=0;
    compressor.ratio.value=compressionRatio;
    compressor.attack.value=0.003;
    compressor.release.value=0.12;
    pad.gain.value=makeupCompensation/scale;
    peak.curve=peakCurve();
    peak.oversample='4x';
    const graph={input,dry,drive,compressor,pad,peak,wet};
    updateGraph(graph,state.level);
    input.connect(dry).connect(ctx.destination);
    input.connect(drive).connect(compressor).connect(pad).connect(peak).connect(wet).connect(ctx.destination);
    state.graph=graph;
    return graph;
  }
  // Native element volume works even when Web Audio cannot safely own a
  // player (cross-origin without CORS, already-owned or DRM). Use its
  // available headroom only: never change CORS, DRM or the media source.
  // A player already at full volume cannot be boosted through this path.
  // Remember site volume/mute and restore the original volume at unity.
  function direct(media,ratio){
    if(typeof media.volume!=='number')return;
    let item=state.fallback.get(media);
    if(!item){if(ratio===1)return;item={base:media.volume,last:media.volume};state.fallback.set(media,item);}
    if(Math.abs(media.volume-item.last)>1e-5)item.base=media.volume;
    const next=Math.max(0,Math.min(1,item.base*loudnessGain(ratio)));
    item.last=next;
    if(Math.abs(media.volume-next)>1e-5){try{media.volume=next;}catch{}}
    if(ratio===1)state.fallback.delete(media);
  }
  function connect(media){
    if(state.sources.has(media))return;
    if(state.level===1){direct(media,1);return;}
    if(!allowed(media)){direct(media,state.level);return;}
    const ctx=context();
    // Preserve ordinary playback, including direct attenuation, until
    // Web Audio is actually runnable. Do not attach to a suspended graph.
    if(ctx?.state!=='running'){direct(media,state.level);return;}
    try{
      const graph=graphFor(ctx);
      direct(media,1);
      const source=ctx.createMediaElementSource(media);
      source.connect(graph.input);
      state.sources.set(media,source);
    }catch{direct(media,state.level);}
  }
  // Modern players often place their audio/video in an open shadow tree.
  // Never pierce closed roots or reach into an unrelated document; native
  // frame routing is responsible for the latter. Bound each search and
  // avoid creating another audio graph for an already-connected element.
  function scan(){
    state.queued=false;
    const roots=[document];
    for(let i=0;i<roots.length&&i<64;i++){
      const root=roots[i];
      for(const media of root.querySelectorAll('audio,video'))connect(media);
      const elements=root.querySelectorAll('*');
      for(const element of elements){
        const shadow=element.shadowRoot;
        if(shadow&&roots.length<64){
          roots.push(shadow);
          if(state.watcher&&!state.observedRoots.has(shadow)){
            state.observedRoots.add(shadow);
            state.watcher.observe(shadow,{childList:true,subtree:true});
            if(!state.eventRoots.has(shadow)){
              state.eventRoots.add(shadow);
              listenMediaEvents(shadow);
            }
          }
        }
      }
    }
  }
  function schedule(){
    if(state.queued||state.level===1)return;
    state.queued=true;
    requestAnimationFrame(scan);
  }
  function activate(event){
    if(marmaladeGuest()&&state.level===1&&!state.context)return;
    if(state.level===1&&!state.context&&
      !document.querySelectorAll('audio,video').length&&
      !event?.composedPath?.().some(node=>node?.matches?.('audio,video')||node?.shadowRoot))return;
    const ctx=context();
    if(!ctx)return;
    if(ctx.state==='running'){if(state.level!==1)scan();return;}
    // A pre-gesture resume may stay pending. A genuine in-page gesture
    // must still be permitted to resume the context; otherwise the
    // pending promise can permanently strand the browser volume slider.
    const trusted=event?.isTrusted===true&&
      (event.type==='pointerdown'||event.type==='keydown');
    if((state.resuming&&!trusted)||ctx.state==='closed')return;
    state.resuming=true;
    try{
      Promise.resolve(ctx.resume()).then(()=>{
        if(ctx.state==='running'&&state.level!==1)scan();
      }).catch(()=>{}).finally(()=>{state.resuming=false;});
    }catch{state.resuming=false;}
  }
  function observe(){
    if(state.watcher||!document.documentElement)return;
    state.watcher=new MutationObserver(records=>{
      if(state.level===1)return;
      if(!records||records.some(record=>[...record.addedNodes].some(node=>
        node.nodeType===1&&(node.matches?.('audio,video')||node.shadowRoot||
          node.querySelector?.('audio,video')||node.childElementCount>0))))schedule();
    });
    state.watcher.observe(document.documentElement,{childList:true,subtree:true});
  }
  // Warm the context during an ordinary playback gesture, even at 100%.
  // Later toolbar changes must not require a second gesture inside the site.
  document.addEventListener('pointerdown',activate,true);
  document.addEventListener('keydown',activate,true);
  function listenMediaEvents(root){
    for(const eventName of ['playing','loadedmetadata']){
      root.addEventListener(eventName,event=>{
        if(!event.target?.matches?.('audio,video'))return;
        if(state.level!==1){activate();connect(event.target);}
      },true);
    }
    root.addEventListener('volumechange',event=>{
      const media=event.target;
      if(state.fallback.has(media)&&!state.sources.has(media))direct(media,state.level);
    },true);
  }
  listenMediaEvents(document);
  document.addEventListener('DOMContentLoaded',()=>{observe();schedule();},{once:true});
  function setLevel(raw){
    const n=Number(raw);
    if(!Number.isFinite(n)||n<0||n>6)return;
    const previous=state.level;
    state.level=n;
    if(state.graph)updateGraph(state.graph,n);
    if(n!==1){observe();activate();scan();schedule();}
    else if(previous!==1){
      scan(); // restore any direct-volume fallback in every discovered root
      state.watcher?.disconnect?.();
      state.watcher=null;
      state.observedRoots=new WeakSet();
    }
    // At default 100%, new documents need neither a graph nor a DOM crawl.
    // Returning here also releases the mutation watcher after amplification.

  }
  window.__minternetAudioGain={setLevel};
})();
