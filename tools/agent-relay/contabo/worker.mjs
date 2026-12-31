// Temporary synthetic VPS pilot only. State is deliberately memory-only;
// no private browser profiles, database, persistence, real accounts or logs.
import {createHash,timingSafeEqual} from 'node:crypto';
import relayPkg from '../../../src/core/agent-relay-pairing.cjs';
import apiPkg from '../../../src/core/agent-relay-http.cjs';
const {OwnerPairing}=relayPkg,{openApiContract}=apiPkg;
const routes=Object.freeze({'/v1/inspect':'inspect_shared_page','/v1/scroll':'scroll_shared_page','/v1/click-requests':'request_page_click','/v1/text-requests':'request_page_text','/v1/request-status':'check_page_request'});
const device=Object.freeze({'/v1/device/arm':'arm','/v1/device/poll':'poll','/v1/device/result':'complete','/v1/device/outcome':'outcome','/v1/device/revoke':'deviceRevoke','/v1/device/proof':'proof'});
const SYNTHETIC_NAMES=new Set(['Ordinary fixture input','Apply fixture','Synthetic test']);
const SYNTHETIC_TEXT=new Set(['REMOTE-LIGHTWEIGHT-OK','ARLO-MINTERNET-PILOT']);
const own=(o,k)=>Object.prototype.hasOwnProperty.call(o,k);
const reply=(code,data)=>new Response(JSON.stringify(data),{status:code,headers:{'content-type':'application/json;charset=utf-8','cache-control':'no-store','x-content-type-options':'nosniff'}});
const dig=s=>createHash('sha256').update(s).digest();
const keyDigest=s=>/^[a-f0-9]{64}$/.test(s||'')?Buffer.from(s,'hex'):null;
function config(env,now=Date.now()){
 try{const u=new URL(env.PILOT_ORIGIN),expires=Number(env.PILOT_EXPIRES_MS),c=keyDigest(env.CONNECTOR_DIGEST),d=keyDigest(env.DEVICE_DIGEST);
  if(u.protocol!=='https:'||u.origin!==env.PILOT_ORIGIN||u.hostname!=='minternet-relay.somniel.com'||u.port!=='8443'||!Number.isSafeInteger(expires)||expires<=now||expires-now>3600000||!c||!d||timingSafeEqual(c,d))return null;
  return {origin:u.origin,expires,c,d};}catch{return null;}
}
function validate(req,env,now=Date.now()){
 const cfg=config(env,now);if(!cfg)return {error:reply(410,{error:'Pilot unavailable or expired'})};
 const u=new URL(req.url);if(u.origin!==cfg.origin||u.search||req.headers.has('origin'))return {error:reply(403,{error:'Request not authorized'})};
 const p=u.pathname;if(req.method==='GET'&&p==='/health')return {response:reply(200,{status:'ok',scope:'synthetic-pilot'})};
 if(req.method==='GET'&&p==='/openapi.json'){const spec=openApiContract();spec.servers=[{url:cfg.origin}];spec.info.version='0.1.0-synthetic-pilot';if(env.PILOT_COMBINED_READ_ONLY==='1')spec.paths={'/v1/inspect':spec.paths['/v1/inspect']};return {response:reply(200,spec)};}
 if(req.method!=='POST'||(!own(routes,p)&&!own(device,p))||(env.PILOT_COMBINED_READ_ONLY==='1'&&own(routes,p)&&p!=='/v1/inspect')||(env.PILOT_COMBINED_READ_ONLY!=='1'&&p==='/v1/device/proof'))return {error:reply(404,{error:'Not found'})};
 const role=own(routes,p)?'connector':'device',m=/^Bearer ([A-Za-z0-9_-]{43})$/.exec(req.headers.get('authorization')||'');
 if(!m||!timingSafeEqual(dig(m[1]),role==='connector'?cfg.c:cfg.d))return {error:reply(401,{error:'Not authorized'})};
 if(!/^application\/json(?:\s*;[^;]*)?$/i.test(req.headers.get('content-type')||''))return {error:reply(415,{error:'JSON required'})};
 return {cfg,p,role,key:m[1]};
}
async function readBody(req){
 const reader=req.body?.getReader();if(!reader)throw Error('invalid');const chunks=[];let n=0;
 try{for(;;){const {value,done}=await reader.read();if(done)break;n+=value.byteLength;if(n>8192){await reader.cancel();throw Error('oversize');}chunks.push(value);}const o=JSON.parse(Buffer.concat(chunks).toString('utf8'));if(!o||typeof o!=='object'||Array.isArray(o))throw Error('invalid');return o;}finally{reader.releaseLock();}
}
export class PilotRelay {
 constructor(_state,env){this.env=env;this.pairing=null;this.recent={connector:[],device:[]};this.proven=0;}
 async fetch(req){
  const v=validate(req,this.env);if(v.error||v.response){if(!config(this.env))this.pairing?.revoke();return v.error||v.response;}
  if(!this.pairing)this.pairing=new OwnerPairing({connectorDigest:v.cfg.c,deviceDigest:v.cfg.d});
  const now=Date.now(),role=v.role;this.recent[role]=this.recent[role].filter(t=>now-t<60000);if(this.recent[role].length>=(role==='connector'?30:180))return reply(429,{error:'Rate limited'});this.recent[role].push(now);
  let body;try{body=await readBody(req);}catch(e){return reply(e.message==='oversize'?413:400,{error:'Invalid request body'});}
  if(!config(this.env)){this.pairing.revoke();return reply(410,{error:'Pilot expired'});}
  try{
   if(role==='connector'){
    if(v.p==='/v1/text-requests'&&!SYNTHETIC_TEXT.has(body.text))return reply(400,{error:'Synthetic pilot accepts only its test phrase'});
    const r=await this.pairing.invoke(v.key,routes[v.p],body);if(!config(this.env)){this.pairing.revoke();return reply(410,{error:'Pilot expired'});}if(!r)return reply(401,{error:'Not authorized'});const projected=JSON.parse(r.content[0].text);if(this.env.PILOT_COMBINED_READ_ONLY==='1'&&!r.isError&&v.p==='/v1/inspect'&&projected.elements?.length===3&&SYNTHETIC_NAMES.size===new Set(projected.elements.map(e=>e.name)).size&&projected.elements.every(e=>SYNTHETIC_NAMES.has(e.name)))this.proven++;return reply(r.isError?409:200,projected);
   }
   const keys=Object.keys(body);if(v.p==='/v1/device/proof')return keys.length?reply(400,{error:'Invalid request body'}):reply(200,{successfulFixtureInspections:this.proven});if(v.p==='/v1/device/arm'&&keys.length)return reply(400,{error:'Invalid request body'});
   if(['/v1/device/poll','/v1/device/revoke'].includes(v.p)&&(keys.length!==1||keys[0]!=='leaseId'))return reply(400,{error:'Invalid request body'});
   if(v.p==='/v1/device/result'&&Array.isArray(body.result?.elements))body.result={elements:body.result.elements.filter(e=>SYNTHETIC_NAMES.has(e?.name)).map(({id,role,name})=>({id,role,name}))};
   const result=this.pairing[device[v.p]](v.key,body);return result?reply(200,result):reply(401,{error:'Not authorized'});
  }catch{return reply(500,{error:'Request unavailable'});}
 }
}
export default {async fetch(req,env){const v=validate(req,env);if(v.error||v.response)return v.error||v.response;return env.PILOT_RELAY.getByName('single-isolated-synthetic-pilot').fetch(req);}};
