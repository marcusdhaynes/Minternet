// Original silent synthetic video only, generated deterministically by FFmpeg.
'use strict';
const {spawnSync}=require('node:child_process');
const out=process.argv[2];
if(!out)throw Error('Provide an output file in the disposable fixture directory');
const width=320,height=180,frameSize=width*height*3,fps=12,frameCount=fps*40;
const pixels=Buffer.alloc(frameSize*frameCount);
for(let f=0;f<frameCount;f++){
 const offset=f*frameSize,red=f%8<4,stamp=f%256;
 for(let y=0;y<height;y++)for(let x=0;x<width;x++){
  const i=offset+(y*width+x)*3;
  if(y<100){pixels[i]=red?255:0;pixels[i+2]=red?0:255;}
  else{const bit=(stamp>>Math.floor(x/40))&1;pixels[i]=pixels[i+1]=pixels[i+2]=bit?255:0;}
 }
}
const result=spawnSync('ffmpeg',['-nostdin','-hide_banner','-loglevel','error','-y','-f','rawvideo','-pixel_format','rgb24','-video_size',width+'x'+height,'-framerate',String(fps),'-i','pipe:0','-an','-c:v','libvpx-vp9','-deadline','realtime','-cpu-used','5','-b:v','180k','-g','12','-pix_fmt','yuv420p',out],{input:pixels,windowsHide:true});
if(result.status!==0)throw Error('Generated fixture failed: '+String(result.stderr||result.error));
