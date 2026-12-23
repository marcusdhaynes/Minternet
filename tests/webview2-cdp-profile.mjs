// Read only the explicitly scoped disposable WebView2 user data directory.
// Dynamic ports let independent WebView2 environments preserve isolation.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
export function profileEndpoint(root){
 for(const relative of ['DevToolsActivePort',join('EBWebView','DevToolsActivePort')]){
  let first;
  try{first=readFileSync(join(root,relative),'utf8').split(/\r?\n/,1)[0].trim();}catch{continue;}
  if(/^[1-9]\d{0,4}$/.test(first)&&Number(first)<=65535)return 'http://127.0.0.1:'+first;
 }
 return null;
}
export async function waitForProfileEndpoint(root,{timeout=45000}={}){
 const deadline=Date.now()+timeout;
 while(Date.now()<deadline){
  const endpoint=profileEndpoint(root);
  if(endpoint)try{
   const response=await fetch(endpoint+'/json/version',{signal:AbortSignal.timeout(2000),redirect:'error'});
   const info=response.ok?await response.json():null;
   if(info?.webSocketDebuggerUrl){
    const socket=new URL(info.webSocketDebuggerUrl);
    if(socket.protocol==='ws:'&&['127.0.0.1','localhost'].includes(socket.hostname)&&socket.port===new URL(endpoint).port)return endpoint;
   }
  }catch{}
  await new Promise(r=>setTimeout(r,250));
 }
 throw Error('Actual isolated WebView2 CDP endpoint unavailable');
}
