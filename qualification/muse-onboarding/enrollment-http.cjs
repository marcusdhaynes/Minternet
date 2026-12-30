'use strict';
// Isolated qualification handler: no network listener by itself. Its
// approved host supplies an authenticated owner session adapter (including
// CSRF verification) and trusted edge rate-limit source. No cookie or
// shared service credential is read by this module.
const EXACT='https://minternet-relay.somniel.com';
const json=(s,v)=>new Response(JSON.stringify(v),{status:s,headers:{'content-type':'application/json;charset=utf-8','cache-control':'no-store','x-content-type-options':'nosniff'}});
const text=(s,v)=>new Response(v,{status:s,headers:{'content-type':'text/html;charset=utf-8','cache-control':'no-store','content-security-policy':"default-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'",'x-content-type-options':'nosniff'}});
const failure=(s=403)=>json(s,{error:'Enrollment not authorized'});
async function body(req){
 const reader=req.body?.getReader();if(!reader)throw Error('Missing body');let size=0;const chunks=[];
 try{for(;;){const {done,value}=await reader.read();if(done)break;size+=value.byteLength;if(size>2048){await reader.cancel();throw Error('Body too large');}chunks.push(value);}const data=JSON.parse(Buffer.concat(chunks).toString('utf8'));if(!data||typeof data!=='object'||Array.isArray(data))throw Error('Invalid body');return data;}finally{reader.releaseLock();}
}
const exact=(data,keys)=>Object.keys(data).sort().join(',')===[...keys].sort().join(',');
function createEnrollmentHandler({registry,enrollment,authenticateBrowser,edgeSource,deviceFirst=null,origin=EXACT}){
 if(origin!==EXACT||typeof authenticateBrowser!=='function'||typeof edgeSource!=='function')throw Error('Explicit trusted owner/edge adapters required');
 return async req=>{
  try{
   const u=new URL(req.url);if(u.origin!==origin||u.username||u.password||u.hash) return failure();
   const p=u.pathname;
   if(req.method==='GET'&&p==='/connect'){
    if(deviceFirst)return failure(404);
    const code=u.searchParams.get('code');
    if(!/^[A-Z0-9]{8}$/.test(code||'')||[...u.searchParams.keys()].length!==1)return failure(400);
    // This page returns only the non-secret enrollment code plus consent
    // scope. Real host must render the authenticated confirmation view.
    return text(200,'<!doctype html><title>Connect Minternet to Muse</title><h1>Connect Minternet to Muse</h1><p>Connection code: <strong>'+code+'</strong></p><p>Connecting does not share any browser tab. You must approve sharing in Minternet separately. The native device and connector use separate credentials.</p>');
   }
   if(req.method!=='POST'||u.search||!/^application\/json(?:\s*;[^;]*)?$/i.test(req.headers.get('content-type')||''))return failure(404);
   const ownerRoute=['/v1/enrollment/approve','/v1/enrollment/status','/v1/enrollment/disconnect'].includes(p);
   if(ownerRoute){
    if(deviceFirst)return failure(404);
    // A real host verifies Cookie via its own signed session AND exact CSRF
    // token; this callback returns an opaque verified assertion only.
    if(req.headers.get('origin')!==origin)return failure();
    const proof=await authenticateBrowser(req);
    if(!proof)return failure(401);
    const data=await body(req);
    if(p==='/v1/enrollment/approve'&&exact(data,['userCode','approved']))return json(200,await enrollment.approve(data,proof));
    if(p==='/v1/enrollment/status'&&exact(data,[]))return json(200,await registry.status(proof));
    if(p==='/v1/enrollment/disconnect'&&exact(data,[]))return json(200,await registry.disconnect(proof));
    return failure(400);
   }
   // Native-only requests cannot be made by browser-origin XHR; connector
   // confirmation uses only the role token, never a user/session cookie.
   if(req.headers.has('origin')||req.headers.has('cookie'))return failure();
   const data=await body(req);
   if(deviceFirst&&p==='/v1/enrollment/device-pair'&&exact(data,['connectorDigest'])){
    const m=/^Bearer ([A-Za-z0-9_-]{43})$/.exec(req.headers.get('authorization')||'');if(!m)return failure(401);
    return json(200,await deviceFirst.enroll(m[1],data,edgeSource(req)));
   }
   if(!deviceFirst&&p==='/v1/enrollment/start'&&exact(data,['deviceDigest','connectorDigest'])){
    return json(200,enrollment.start(data,edgeSource(req)));
   }
   if(!deviceFirst&&p==='/v1/enrollment/poll'&&exact(data,['deviceCode']))return json(200,enrollment.poll(data.deviceCode));
   if(['/v1/enrollment/device-status','/v1/enrollment/device-disconnect'].includes(p)&&exact(data,[])){
    const m=/^Bearer ([A-Za-z0-9_-]{43})$/.exec(req.headers.get('authorization')||'');
    const proof=m&&(p.endsWith('device-status')?(deviceFirst?deviceFirst.status(m[1]):registry.statusDevice(m[1])):(deviceFirst?deviceFirst.disconnect(m[1]):registry.disconnectDevice(m[1])));return proof?json(200,proof):failure(401);
   }
   if(p==='/v1/connector/confirm'&&exact(data,[])){
    const m=/^Bearer ([A-Za-z0-9_-]{43})$/.exec(req.headers.get('authorization')||'');
    const proof=m&&(deviceFirst?deviceFirst.confirm(m[1]):registry.confirmConnector(m[1]));return proof?json(200,proof):failure(401);
   }
   return failure(404);
  }catch(e){return failure(String(e.message).includes('Slow down')?429:400);}
 };
}
module.exports={createEnrollmentHandler,EXACT};
