// Dedicated TLS listener, no browser profile, no access to existing app services.
import https from 'node:https';
import { readFileSync } from 'node:fs';
import { Readable } from 'node:stream';
import { randomBytes, createHash } from 'node:crypto';
import worker, { PilotRelay } from './worker.mjs';
const exact='https://minternet-relay.somniel.com:8443';
export function makeServer({env, tls, now=Date.now()}) {
  const deadline=Number(env.PILOT_EXPIRES_MS);
  if(env.PILOT_ORIGIN!==exact||!Number.isSafeInteger(deadline)||deadline<=now||deadline-now>3600000) throw Error('Invalid pilot origin or expiry');
    // A separately requested, in-process synthetic inspection fixture is
    // used ONLY for the connector interoperability test. It does not access
    // the browser or accept actual browser content from anywhere.
    const fixture=env.PILOT_LOCAL_FIXTURE==='1';
    let deviceKey;
    if(fixture){deviceKey=randomBytes(32).toString('base64url');env.DEVICE_DIGEST=createHash('sha256').update(deviceKey).digest('hex');}
  const relay=new PilotRelay({},env);
  env.PILOT_RELAY={getByName(){return relay;}};
  const server=https.createServer({...tls,minVersion:'TLSv1.2',maxHeaderSize:8192,requestTimeout:12000,headersTimeout:6000,keepAliveTimeout:1000}, async(req,res)=>{
    const reply=(status,body)=>{if(!res.headersSent&&!res.destroyed){res.writeHead(status,{'content-type':'application/json','cache-control':'no-store','x-content-type-options':'nosniff'});res.end(JSON.stringify(body));}};
    try {
      if(req.headers.host!=='minternet-relay.somniel.com:8443'||!req.url?.startsWith('/')||req.url.startsWith('//')||req.headers.origin!==undefined) return reply(403,{error:'Request not authorized'});
      if(!['GET','POST'].includes(req.method)||((env.PILOT_LOCAL_FIXTURE==='1')&&req.url.startsWith('/v1/device/')))return reply(404,{error:'Not found'});
      const request=new Request(exact+req.url,{method:req.method,headers:req.headers,...(req.method==='POST'?{body:Readable.toWeb(req),duplex:'half'}:{})});
      const result=await worker.fetch(request,env);if(res.destroyed)return;res.writeHead(result.status,Object.fromEntries(result.headers));res.end(await result.text());
    } catch {reply(400,{error:'Invalid request'});}
  });
  server.maxConnections=32;
  const stop=()=>{relay.pairing?.revoke();server.close();server.closeAllConnections?.();};
  const timer=setTimeout(stop,deadline-now);timer.unref();server.once('close',()=>{clearTimeout(timer);relay.pairing?.revoke();});
    if(fixture){
      const post=(p,b)=>worker.fetch(new Request(exact+p,{method:'POST',headers:{authorization:'Bearer '+deviceKey,'content-type':'application/json'},body:JSON.stringify(b)}),env);
      let timer,lease;
      const arm=async()=>{let res=await post('/v1/device/arm',{});if(res.ok)lease=(await res.json()).leaseId;};
      const start=async()=>{await arm();timer=setInterval(async()=>{try{if(!lease)return;let r=await post('/v1/device/poll',{leaseId:lease});if(r.status===401){await arm();return;}if(!r.ok)return;let job=(await r.json()).request;if(!job)return;const inspect=job.kind==='execute'&&job.operation?.op==='inspect';await post('/v1/device/result',{leaseId:lease,id:job.id,ok:inspect,result:inspect?{elements:[{id:1,role:'button',name:'Synthetic test'},{id:2,role:'textbox',name:'Ordinary fixture input'}]}:undefined});}catch{}},550);timer.unref();};
      // Do not enable device HTTP routes in this fixture mode; the local
      // synthetic device uses the in-process worker exclusively.
      server.once('listening',()=>{start().catch(stop);});server.once('close',()=>clearInterval(timer));
    }
  return {server,stop};
}
if(process.argv[1]&&import.meta.url===new URL(process.argv[1],'file:').href){
  try {
    const env={...process.env};
    const {server,stop}=makeServer({env,tls:{cert:readFileSync('/tls/fullchain.pem'),key:readFileSync('/tls/privkey.pem')}});
    process.once('SIGINT',stop);process.once('SIGTERM',stop);server.listen(8443,'0.0.0.0');
  } catch {process.stderr.write('Pilot configuration invalid\n');process.exitCode=1;}
}
