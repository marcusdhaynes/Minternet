// Candidate-only Minternet SUR theme contract. No browser runtime hooks,
// credentials, cookies, or history reads. The native renderer will consume
// only normalized primitive tokens and apply them through bundled UI code.
import { verify, createPublicKey } from 'node:crypto';
const keys=(o,k)=>o&&typeof o==='object'&&!Array.isArray(o)&&Object.keys(o).sort().join(',')===[...k].sort().join(',');
const safeInt=(x,min,max)=>Number.isSafeInteger(x)&&x>=min&&x<=max;
const color=x=>typeof x==='string'&&/^#[a-fA-F0-9]{6}$/.test(x);
const DAY=86400000;
const payloadKeys=['schemaVersion','appId','channel','keyId','sequence','minNativeCode','maxNativeCode','issuedMs','expiresMs','theme'];
function canonical(o) {
  if(Array.isArray(o)) throw Error('arrays unsupported');
  if(o&&typeof o==='object') return '{'+Object.keys(o).sort().map(k=>JSON.stringify(k)+':'+canonical(o[k])).join(',')+'}';
  if(typeof o==='string'||typeof o==='boolean'||Number.isSafeInteger(o))return JSON.stringify(o);
  throw Error('unsupported primitive');
}
export {canonical};
export function verifyTheme(raw, trust) {
  try {
    if(typeof raw!=='string'||Buffer.byteLength(raw)>4096)throw Error('size');
    const envelope=JSON.parse(raw);
    if(!keys(envelope,['payload','signature'])||raw!==canonical(envelope))throw Error('canonical envelope');
    const p=envelope.payload;
    if(!keys(p,payloadKeys)||p.schemaVersion!==1||p.appId!=='minternet'||p.channel!=='ui-theme'||p.keyId!==trust.keyId)throw Error('scope');
    if(!safeInt(trust.nativeCode,1,2100000000)||!safeInt(trust.currentSequence,0,Number.MAX_SAFE_INTEGER)||!safeInt(trust.nowMs,1,Number.MAX_SAFE_INTEGER))throw Error('trust');
    if(!safeInt(p.sequence,trust.currentSequence+1,Number.MAX_SAFE_INTEGER)||!safeInt(p.minNativeCode,1,trust.nativeCode)||!safeInt(p.maxNativeCode,trust.nativeCode,2100000000))throw Error('version');
    if(!safeInt(p.issuedMs,1,trust.nowMs)||!safeInt(p.expiresMs,trust.nowMs+1,p.issuedMs+30*DAY))throw Error('time');
    const t=p.theme;
    if(!keys(t,['palette','metrics'])||!keys(t.palette,['accent','background','surface','text'])||!keys(t.metrics,['headerDp','iconDp','radiusDp']))throw Error('theme shape');
    if(!Object.values(t.palette).every(color)||!safeInt(t.metrics.headerDp,40,96)||!safeInt(t.metrics.iconDp,18,32)||!safeInt(t.metrics.radiusDp,0,24))throw Error('theme values');
    if(typeof envelope.signature!=='string'||envelope.signature.length>100)throw Error('signature');
    const sig=Buffer.from(envelope.signature,'base64');
    if(sig.toString('base64')!==envelope.signature||sig.length<8||sig.length>72)throw Error('signature encoding');
    const pub=trust.publicKey?.type==='public'?trust.publicKey:createPublicKey(trust.publicKey);
    if(pub.asymmetricKeyType!=='ec'||pub.asymmetricKeyDetails?.namedCurve!=='prime256v1')throw Error('key type');
    if(!verify('sha256',Buffer.from(canonical(p)),{key:pub,dsaEncoding:'der'},sig))throw Error('untrusted signature');
    return Object.freeze({sequence:p.sequence, palette:Object.freeze({...t.palette}),metrics:Object.freeze({...t.metrics})});
  } catch {return null;}
}
