// Draft adapter for DIRECT, existing Somniel Login OAuth consumers.
// The checked box is only an opt-in request, never a messaging grant.
// Raw Supabase credentials remain in the existing auth project's trust domain.
// The owner service receives only a one-use opaque launch via an HTTPS POST.
// Nothing is enabled until a real live-session authority is qualified.
import {createShellagramConsentIntents} from './shellagram-consent-intent.mjs';
const TELEGRAM='custom:telegram',PATH='/functions/v1/somniel-shellagram-owner-intent';
const OPAQUE=/^[A-Za-z0-9_-]{43}$/;
const KEY='somniel.shellagram.return.v1';
const TTL=10*60*1000;
const same=(keys,obj)=>!!obj&&!Array.isArray(obj)&&typeof obj==='object'&&Object.keys(obj).sort().join(',')===keys.slice().sort().join(',');
const exactHttps=x=>{const u=new URL(x);if(u.protocol!=='https:'||u.username||u.password||u.hash||u.href!==x)throw Error('Exact HTTPS URL required');return u;};
function base64url(bytes){return btoa(String.fromCharCode(...bytes)).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');}
const digest=async verifier=>base64url(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(verifier))));
const randomState=()=>base64url(crypto.getRandomValues(new Uint8Array(32)));
const safeReturn=kind=>Object.freeze({kind});
export function createDirectOwnerConsentAdapter({identity,storage,appId,callback,approvalURL,officialOwnerApprovalReady=false,postLaunch,now=Date.now}){
 // Availability must come from reviewed deployment configuration; not from URL/localStorage.
 // This is a client-side UI guard, not security evidence.
 if(officialOwnerApprovalReady!==true)return null;
 const target=exactHttps(callback), approval=exactHttps(approvalURL);
 if(target.search||approval.search||approval.pathname!=='/sso/owner-from-app/start'||typeof postLaunch!=='function'||
  typeof appId!=='string'||!/^[a-z][a-z0-9-]{0,63}$/.test(appId)||
  !identity||typeof identity.request!=='function'||typeof identity.authenticatedToken!=='function'||typeof identity.getUser!=='function'||typeof identity.exchangeCode!=='function')throw Error('Qualified direct adapter required');
 const intents=createShellagramConsentIntents({storage,origin:target.origin,now});
 const clearReturn=()=>{try{storage.removeItem(KEY);}catch{}};
 const clear=()=>{intents.clear();clearReturn();};
 function capture({requested,provider,challenge}){clearReturn();return intents.record({requested,provider,challenge,callback});}
 async function authority(op,fields){
  // Body contains no account ID, Telegram ID, session binding or credentials.
  // The server must verify the bearer against the current exact live session,
  // select the registered origin from its own registry, and bind owner identity.
  const token=await identity.authenticatedToken({forceRefresh:op==='finish'});
  return identity.request(PATH,{op,appId,callback,...fields},token);
 }
 function saveReturn(state){try{storage.setItem(KEY,JSON.stringify({state,appId,callback,createdAt:now()}));return true;}catch{return false;}}
 async function afterPkce({provider,verifier,verifiedSignIn}){
  // Only call from host after its existing PKCE exchange succeeds. A malformed or
  // unchecked intent performs absolutely no additional identity/provider request.
  if(typeof verifier!=='string'||!OPAQUE.test(verifier)||verifiedSignIn!==true){clear();return safeReturn('skipped');}
  try{
   const challenge=await digest(verifier);
   if(!intents.consume({provider,challenge,callback,verifiedSignIn:true})){clearReturn();return safeReturn('skipped');}
   const user=await identity.getUser();
   if(!user?.id||user.is_anonymous===true)throw Error('Verified identity required');
   const state=randomState(), v=await authority('begin',{state});
   if(same(['kind'],v)&&v.kind==='already-connected')return safeReturn('already-connected');
   if(!same(['kind','launch'],v)||v.kind!=='approval-required'||typeof v.launch!=='string'||!OPAQUE.test(v.launch))throw Error('Unqualified owner authority result');
   if(!saveReturn(state))throw Error('Tab binding unavailable');
   // A POST, not a URL token and not a provider grant. The trusted distinct
   // owner service renders its own explicit consent before official QR.
   postLaunch({action:approval.href,launch:v.launch});
   return safeReturn('approval-pending');
  }catch{clear();return safeReturn('unavailable');}
 }
 async function completeProviderLogin({code,verifier,provider}){
  // This is the original app login, exactly once. An optional owner-consent
  // failure never clears/replaces this successful identity session.
  try{await identity.exchangeCode(code,verifier);}catch(e){clear();throw e;}
  return afterPkce({provider,verifier,verifiedSignIn:true});
 }
 async function completeOwnerReturn(url){
  let pending=null;try{pending=JSON.parse(storage.getItem(KEY)||'null');}catch{}
  clearReturn();
  try{
   const u=new URL(url);if(u.origin+u.pathname!==callback||u.hash||u.username||u.password||[...u.searchParams.keys()].length!==2||
      u.searchParams.getAll('shellagram_result').length!==1||u.searchParams.getAll('shellagram_state').length!==1)throw Error('Unregistered return');
   const code=u.searchParams.get('shellagram_result'),state=u.searchParams.get('shellagram_state'),at=now();
   if(!same(['state','appId','callback','createdAt'],pending)||pending.appId!==appId||pending.callback!==callback||
      typeof code!=='string'||!OPAQUE.test(code)||typeof state!=='string'||!OPAQUE.test(state)||state!==pending.state||
      !Number.isSafeInteger(pending.createdAt)||at<pending.createdAt||at-pending.createdAt>=TTL)throw Error('Stale return');
   const user=await identity.getUser();if(!user?.id||user.is_anonymous===true)throw Error('Verified identity required');
   const v=await authority('finish',{state,code});
   if(!same(['kind'],v)||!['connected','cancelled','not-connected'].includes(v.kind))throw Error('Unqualified result');
   return safeReturn(v.kind);
  }catch{return safeReturn('unavailable');}
 }
 return Object.freeze({capture,afterPkce,completeProviderLogin,completeOwnerReturn,clear});
}
