import assert from 'node:assert/strict';
import test from 'node:test';
import {generateKeyPairSync,sign} from 'node:crypto';
import {canonical,verifyTheme} from './theme-contract.mjs';
const pair=generateKeyPairSync('ec',{namedCurve:'prime256v1'});
const wrong=generateKeyPairSync('ec',{namedCurve:'prime256v1'});
const now=Date.UTC(2026,11,23),trust={keyId:'fixture-not-production',publicKey:pair.publicKey,nativeCode:100000523,currentSequence:5,nowMs:now};
const baseline={schemaVersion:1,appId:'minternet',channel:'ui-theme',keyId:trust.keyId,sequence:6,minNativeCode:100000500,maxNativeCode:100000550,issuedMs:now-10000,expiresMs:now+60000,theme:{palette:{accent:'#00FF11',background:'#000000',surface:'#121212',text:'#EEEEEE'},metrics:{headerDp:52,iconDp:24,radiusDp:8}}};
function signed(p=baseline,key=pair.privateKey){return canonical({payload:p,signature:sign('sha256',Buffer.from(canonical(p)),{key,dsaEncoding:'der'}).toString('base64')});}
test('accept only signed compatible data and project normalized primitive tokens',()=>{const t=verifyTheme(signed(),trust);assert.equal(t.sequence,6);assert.equal(t.metrics.headerDp,52);assert.ok(Object.isFrozen(t.palette));assert.deepEqual(Object.keys(t).sort(),['metrics','palette','sequence']);});
test('reject payload tampering and wrong signer',()=>{assert.equal(verifyTheme(signed().replace('#00FF11','#FFFFFF'),trust),null);assert.equal(verifyTheme(signed(baseline,wrong.privateKey),trust),null);});
for(const [name,mutate] of Object.entries({
  'cross-app':p=>p.appId='iris',
  'cross-channel':p=>p.channel='stable',
  'unknown key':p=>p.keyId='other',
  'stale sequence':p=>p.sequence=5,
  'native incompatible':p=>p.minNativeCode=100000524,
  'expired':p=>p.expiresMs=now,
  'future':p=>p.issuedMs=now+1,
  'raw CSS':p=>p.theme.palette.accent='red; background:url(https://example.invalid)',
  'URL field':p=>p.theme.url='https://example.invalid',
  'script field':p=>p.theme.script='alert(1)',
  'unbounded size':p=>p.theme.metrics.headerDp=999,
  'unknown field':p=>p.extra=true
})){
 test('reject validly signed '+name,()=>{const p=structuredClone(baseline);mutate(p);assert.equal(verifyTheme(signed(p),trust),null);});
}
test('reject duplicate or noncanonical JSON and oversized manifest',()=>{assert.equal(verifyTheme(signed().replace('"appId":"minternet"','"appId":"minternet","appId":"minternet"'),trust),null);assert.equal(verifyTheme(' '+signed(),trust),null);assert.equal(verifyTheme('x'.repeat(4097),trust),null);});
