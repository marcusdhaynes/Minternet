// An unchecked-by-default local request for official messaging authorization.
// This is NOT authentication, account proof, permission, or a remote-access code.
// The owner-authorization service must independently verify the authenticated
// Somniel session and the matching Telegram account's explicit official approval.
const KEY='somniel.shellagram.intent.v1';
const TELEGRAM='custom:telegram';
const PKCE=/^[A-Za-z0-9_-]{43}$/;
const TTL=10*60*1000;
function callbackURL(value,origin){
 try{
  const u=new URL(value);
  if(u.origin!==origin||u.protocol!=='https:'||u.username||u.password||u.hash)return null;
  return u.href;
 }catch{return null;}
}
/** Keep only non-authorizing intent in this tab; never a token, account ID or verifier.
 * The host records on a real checked Telegram click with its actual PKCE challenge.
 * It consumes only after its normal authenticated PKCE callback succeeds. */
export function createShellagramConsentIntents({storage,origin,now=Date.now}){
 if(!storage||typeof storage.getItem!=='function'||typeof storage.setItem!=='function'||typeof storage.removeItem!=='function')throw TypeError('Tab-local storage required');
 if(typeof origin!=='string'||!callbackURL(origin,origin))throw TypeError('Exact secure app origin required');
 function clear(){try{storage.removeItem(KEY);}catch{}}
 function record({requested,provider,challenge,callback}){
  clear();const target=callbackURL(callback,origin);
  if(requested!==true||provider!==TELEGRAM||typeof challenge!=='string'||!PKCE.test(challenge)||!target)return false;
  const t=now();if(!Number.isSafeInteger(t)||t<0)return false;
  try{storage.setItem(KEY,JSON.stringify({challenge,callback:target,createdAt:t}));return true;}catch{return false;}
 }
 function consume({provider,challenge,callback,verifiedSignIn}){
  let value=null;
  try{value=JSON.parse(storage.getItem(KEY)||'null');}catch{}
  clear();const target=callbackURL(callback,origin),t=now();
  return verifiedSignIn===true&&provider===TELEGRAM&&typeof challenge==='string'&&PKCE.test(challenge)&&
    !!target&&value?.challenge===challenge&&value.callback===target&&Number.isSafeInteger(t)&&
    Number.isSafeInteger(value.createdAt)&&t>=value.createdAt&&t-value.createdAt<TTL;
 }
 return Object.freeze({record,consume,clear});
}
