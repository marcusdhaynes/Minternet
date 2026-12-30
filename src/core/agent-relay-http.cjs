'use strict';
// Lab HTTP boundary for a private OpenAPI connector. The caller creates
// the HTTPS server (or isolated loopback test); this module opens no socket.
// The production reverse-proxy/TLS integration requires separate review.
const {TOOLS}=require('./agent-connector-contract.cjs');
const ROUTES=Object.freeze({
 '/v1/inspect':'inspect_shared_page',
 '/v1/scroll':'scroll_shared_page',
 '/v1/click-requests':'request_page_click',
 '/v1/text-requests':'request_page_text',
 '/v1/request-status':'check_page_request'
});
const DEVICE=Object.freeze({
 '/v1/device/arm':'arm','/v1/device/poll':'poll','/v1/device/result':'complete',
 '/v1/device/outcome':'outcome','/v1/device/revoke':'deviceRevoke'
});
const own=(o,k)=>Object.prototype.hasOwnProperty.call(o,k);
const loopback=ip=>['127.0.0.1','::1','::ffff:127.0.0.1'].includes(ip);
const reply=(res,status,value)=>{
 if(res.destroyed||res.writableEnded)return;
 res.writeHead(status,{'Content-Type':'application/json;charset=utf-8','Cache-Control':'no-store','X-Content-Type-Options':'nosniff'});
 res.end(JSON.stringify(value));
};
function readJson(req){
 return new Promise((resolve,reject)=>{
  const chunks=[];let bytes=0,failed=false;
  req.on('data',chunk=>{
   if(failed)return;
   bytes+=chunk.length;
   if(bytes>8192){failed=true;chunks.length=0;reject(Error('oversize'));return;}
   chunks.push(chunk);
  });
  req.on('end',()=>{if(failed)return;try{
   const value=JSON.parse(Buffer.concat(chunks).toString('utf8'));
   if(!value||typeof value!=='object'||Array.isArray(value))throw Error('invalid');
   resolve(value);
  }catch{reject(Error('invalid'));}});
  req.on('error',()=>reject(Error('invalid')));
 });
}
function createRelayHandler(pairing,{loopbackFixture=false,trustedUnixSocket=false,clock=Date.now}={}){
 const recent={connector:[],device:[]};
 return async(req,res)=>{
  if(!req.socket.encrypted&&!(loopbackFixture&&loopback(req.socket.remoteAddress))&&!(trustedUnixSocket&&req.socket.remoteAddress===undefined&&req.headers['x-forwarded-proto']==='https'))return reply(res,403,{error:'HTTPS required'});
  if(req.headers.origin!==undefined)return reply(res,403,{error:'Browser-origin requests are not accepted'});
  const path=req.url;
  if(req.method!=='POST'||(!own(ROUTES,path)&&!own(DEVICE,path)))return reply(res,404,{error:'Not found'});
  const role=own(ROUTES,path)?'connector':'device';
  const m=/^Bearer ([A-Za-z0-9_-]{43})$/.exec(req.headers.authorization||'');
  if(!m||!pairing.authenticate(role,m[1]))return reply(res,401,{error:'Not authorized'});
  const now=clock();recent[role]=recent[role].filter(t=>now-t<60000);
  if(recent[role].length>=(role==='connector'?30:180))return reply(res,429,{error:'Rate limited'});
  recent[role].push(now);
  if(!/^application\/json(?:\s*;[^;]*)?$/i.test(req.headers['content-type']||''))return reply(res,415,{error:'JSON required'});
  let args;
  try{args=await readJson(req);}catch(e){return reply(res,e.message==='oversize'?413:400,{error:'Invalid request body'});}
  try{
   if(role==='connector'){
    const result=await pairing.invoke(m[1],ROUTES[path],args);
    if(!result)return reply(res,401,{error:'Not authorized'});
    const value=JSON.parse(result.content[0].text);
    return reply(res,result.isError?409:200,value);
   }
   if(typeof pairing[DEVICE[path]]!=='function')return reply(res,404,{error:'Not found'});
   if(path==='/v1/device/arm'&&Object.keys(args).length)return reply(res,400,{error:'Invalid request body'});
   if(path==='/v1/device/poll'||path==='/v1/device/revoke'){
    const keys=Object.keys(args);
    if(pairing.requiresLease?(keys.length!==1||keys[0]!=='leaseId'):(keys.length!==0))return reply(res,400,{error:'Invalid request body'});
   }
   const result=pairing[DEVICE[path]](m[1],args);
   return result?reply(res,200,result):reply(res,401,{error:'Not authorized'});
  }catch{return reply(res,500,{error:'Request unavailable'});}
 };
}
function openApiContract(){
 const paths={};
 for(const [path,name] of Object.entries(ROUTES)){
  const t=TOOLS.find(t=>t.name===name);
  paths[path]={post:{operationId:name,description:t.description,security:[{connectorBearer:[]}],
   requestBody:{required:true,content:{'application/json':{schema:t.inputSchema}}},
   responses:{200:{description:'Confirmed result or pending owner approval',content:{'application/json':{schema:{type:'object'}}}},
    401:{description:'Unauthorized or expired pairing'},409:{description:'Operation unavailable or approval required'}}}};
 }
 return {openapi:'3.1.0',info:{title:'Minternet Private Browser Connector',version:'0.1.0-lab'},
   components:{securitySchemes:{connectorBearer:{type:'http',scheme:'bearer'}}},paths};
}
module.exports={createRelayHandler,openApiContract};
