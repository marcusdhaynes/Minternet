'use strict';
// Isolated, short-lived synthetic pilot. No account database or persistent
// authentication state, no browser profile, no shared app changes.
const https=require('node:https');
const http=require('node:http');
const fs=require('node:fs');
const {OwnerPairing}=require('../../src/core/agent-relay-pairing.cjs');
const {createRelayHandler,openApiContract}=require('../../src/core/agent-relay-http.cjs');
const HEADER_LIMIT=8192;
function originValue(value){const u=new URL(value);if(u.protocol!=='https:'||u.username||u.password||u.pathname!=='/'||u.search||u.hash)throw Error('Exact HTTPS origin required');return u;}
function makePilot({origin,connectorDigest,deviceDigest,tls,unixSocket=false,clock=Date.now,ttlMs=60*60*1000}){
 const u=originValue(origin);
 if(Boolean(tls)===Boolean(unixSocket))throw Error('Select direct TLS or protected Unix socket');
 if(!Number.isSafeInteger(ttlMs)||ttlMs<60000||ttlMs>60*60*1000)throw Error('Pilot lifetime must be between one minute and one hour');
 const pairing=new OwnerPairing({connectorDigest,deviceDigest,clock});
 const deadline=clock()+ttlMs;
 const relay=createRelayHandler(pairing,{trustedUnixSocket:unixSocket,clock});
 const spec=openApiContract();spec.servers=[{url:u.origin}];spec.info.version='0.1.0-synthetic-pilot';
 const handle=(req,res)=>{
  const json=(code,data)=>{res.writeHead(code,{'Content-Type':'application/json;charset=utf-8','Cache-Control':'no-store','X-Content-Type-Options':'nosniff'});res.end(JSON.stringify(data));};
  if(req.headers.host!==u.host||req.headers.origin!==undefined)return json(403,{error:'Request not authorized'});
  if(clock()>=deadline){pairing.revoke();return json(410,{error:'Pilot expired'});}
  if(unixSocket&&(req.socket.remoteAddress!==undefined||req.headers['x-forwarded-proto']!=='https'))return json(403,{error:'HTTPS required'});
  if(req.method==='GET'&&req.url==='/health')return json(200,{status:'ok',scope:'synthetic-pilot'});
  if(req.method==='GET'&&req.url==='/openapi.json')return json(200,spec);
  return relay(req,res);
 };
 const config={maxHeaderSize:HEADER_LIMIT,requestTimeout:12000,headersTimeout:6000,keepAliveTimeout:1000};
 const server=tls?https.createServer({...config,...tls,minVersion:'TLSv1.2'},handle):http.createServer(config,handle);
 server.maxConnections=32;
 const retire=()=>{pairing.revoke();server.close();server.closeAllConnections?.();};
 const timer=setTimeout(retire,ttlMs);timer.unref();server.once('close',()=>{clearTimeout(timer);pairing.revoke();});
 return {server,retire};
}
function digest(name){const s=process.env[name];if(!/^[0-9a-f]{64}$/.test(s||''))throw Error('Missing credential digest');return Buffer.from(s,'hex');}
if(require.main===module){
 const socket=process.env.MINTERNET_AGENT_SOCKET;
 try{
  const {server,retire}=makePilot({origin:process.env.MINTERNET_AGENT_ORIGIN,connectorDigest:digest('MINTERNET_AGENT_CONNECTOR_DIGEST'),deviceDigest:digest('MINTERNET_AGENT_DEVICE_DIGEST'),unixSocket:!!socket,tls:socket?undefined:{key:fs.readFileSync(process.env.MINTERNET_AGENT_TLS_KEY),cert:fs.readFileSync(process.env.MINTERNET_AGENT_TLS_CERT)}});
  process.once('SIGTERM',retire);process.once('SIGINT',retire);
  server.on('error',()=>{process.exitCode=1;retire();});
  if(socket){if(!socket.startsWith('/run/minternet-agent/'))throw Error('App-specific socket required');process.umask(0o007);server.listen(socket,()=>{fs.chmodSync(socket,0o660);});}
  else{const port=Number(process.env.MINTERNET_AGENT_PORT||8443);if(!Number.isInteger(port)||port<1024||port>65535)throw Error('Invalid dedicated port');server.listen(port,process.env.MINTERNET_AGENT_BIND||'127.0.0.1');}
 }catch{process.stderr.write('Minternet synthetic pilot configuration invalid\n');process.exitCode=1;}
}
module.exports={makePilot};
