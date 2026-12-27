(()=>{'use strict';
const r=__REQUEST__;
if(r.embedded){
  if(!['http:','https:'].includes(location.protocol)||self.origin==='null')return {error:'Embedded media document not eligible.'};
  if(r.action!=='probe'&&location.href!==r.url)return {error:'Original frame changed.'};
}else if(location.href!==r.url)return {error:'Original page changed.'};
const roots=[document],items=[];
for(let i=0;i<roots.length&&i<300;i++){
  const d=roots[i];
  for(const v of d.querySelectorAll('video,audio')){
    const b=v.getBoundingClientRect();
    if(v.readyState>0&&Number.isFinite(v.currentTime)&&b.width>0&&b.height>0){
      if(r.embedded&&(v.tagName!=='VIDEO'||v.mediaKeys||v.disablePictureInPicture||v.srcObject||!v.videoWidth))continue;
      if(r.action==='probe'&&(v.tagName!=='VIDEO'||v.mediaKeys||v.disablePictureInPicture||v.srcObject||!v.videoWidth||v.readyState<2))continue;
      items.push({v,score:b.width*b.height+(v.tagName==='VIDEO'?1e6:0)+(!v.paused?1e9:0)});
    }
  }
  for(const el of d.querySelectorAll('*')){
    if(el.shadowRoot)roots.push(el.shadowRoot);
    if(el.tagName==='IFRAME'){try{if(el.contentDocument)roots.push(el.contentDocument);}catch{}}
  }
}
items.sort((a,b)=>b.score-a.score);const v=items[0]?.v;
if(!v)return {error:'No accessible video player. Start playback on the original page.'};
if(r.action==='probe')return {ready:true,playing:!v.paused&&!v.ended,area:v.videoWidth*v.videoHeight,...(r.embedded?{url:location.href}:{})};
const ad=!!v.ownerDocument.querySelector('.ad-showing,.ad-interrupting,[data-ad-playing="true"]');
if(!ad){
  if(r.action==='play')void v.play().catch(()=>{});
  if(r.action==='pause')v.pause();
  if(r.action==='seek'&&(Number.isFinite(v.duration)||v.seekable.length))v.currentTime=r.time;
  if(r.action==='rate')v.playbackRate=r.rate;
}
return {time:v.currentTime,playing:!v.paused&&!v.ended,buffering:!v.paused&&v.readyState<3,seeking:v.seeking,ad,duration:Number.isFinite(v.duration)?v.duration:0,rate:v.playbackRate};
})()
