'use strict';
// Atomic encrypted digest-only record storage. No raw device/connector
// secret, leases, page results or user browsing content is persisted.
// Credential key is supplied by the host's protected secret store.
const fs=require('node:fs'),path=require('node:path');
const {randomBytes,createCipheriv,createDecipheriv}=require('node:crypto');
const MAGIC='minternet-muse-pairing-v1';
const validRecord=r=>r&&typeof r==='object'&&Object.keys(r).length===4&&/^[a-zA-Z0-9:_-]{8,128}$/.test(r.owner)&&/^[a-f0-9]{64}$/.test(r.deviceDigest)&&/^[a-f0-9]{64}$/.test(r.connectorDigest)&&r.deviceDigest!==r.connectorDigest&&typeof r.connectorConfirmed==='boolean';
function validate(records){
 if(!Array.isArray(records)||records.length>1000||!records.every(validRecord))throw Error('Invalid pairing store records');
 const owners=new Set(),roles=new Set();for(const r of records){if(owners.has(r.owner)||roles.has(r.deviceDigest)||roles.has(r.connectorDigest))throw Error('Invalid pairing store duplicate');owners.add(r.owner);roles.add(r.deviceDigest);roles.add(r.connectorDigest);}
 return records;
}
class DigestStore {
 #file;#key;
 constructor({file,key}){if(process.platform==="win32")throw Error("Linux POSIX server storage required");if(!path.isAbsolute(file)||!Buffer.isBuffer(key)||key.length!==32)throw Error('Protected storage path and 256-bit key required');this.#file=file;this.#key=Buffer.from(key);}
 read(){
  let st;try{st=fs.lstatSync(this.#file);}catch(e){if(e.code==='ENOENT')return [];throw e;}
  if(!st.isFile()||st.isSymbolicLink()||st.size>512000||(st.mode&0o077)!==0)throw Error('Unsafe pairing store');
  const blob=JSON.parse(fs.readFileSync(this.#file,'utf8'));if(blob.version!==MAGIC)throw Error('Pairing store version invalid');
  const iv=Buffer.from(blob.iv,'base64url'),tag=Buffer.from(blob.tag,'base64url'),ciphertext=Buffer.from(blob.ciphertext,'base64url');
  if(iv.length!==12||tag.length!==16)throw Error('Invalid pairing store envelope');
  const decipher=createDecipheriv('aes-256-gcm',this.#key,iv);decipher.setAAD(Buffer.from(MAGIC));decipher.setAuthTag(tag);
  const raw=Buffer.concat([decipher.update(ciphertext),decipher.final()]);try{return validate(JSON.parse(raw.toString('utf8')));}finally{raw.fill(0);}
 }
 write(records){
  validate(records);
  const iv=randomBytes(12),c=createCipheriv('aes-256-gcm',this.#key,iv);c.setAAD(Buffer.from(MAGIC));
  const raw=Buffer.from(JSON.stringify(records));let ciphertext;try{ciphertext=Buffer.concat([c.update(raw),c.final()]);}finally{raw.fill(0);}
  const body=JSON.stringify({version:MAGIC,iv:iv.toString('base64url'),tag:c.getAuthTag().toString('base64url'),ciphertext:ciphertext.toString('base64url')});
  const dir=path.dirname(this.#file),tmp=path.join(dir,'.minternet-pair-'+randomBytes(16).toString('hex'));
  const parent=fs.lstatSync(dir);if(!parent.isDirectory()||parent.isSymbolicLink()||(parent.mode&0o077)!==0)throw Error('Unsafe pairing directory');
  let fd;try{fd=fs.openSync(tmp,'wx',0o600);fs.writeFileSync(fd,body);fs.fsyncSync(fd);fs.closeSync(fd);fd=undefined;fs.renameSync(tmp,this.#file);const d=fs.openSync(dir,'r');try{fs.fsyncSync(d);}finally{fs.closeSync(d);}}
  finally{if(fd!==undefined)fs.closeSync(fd);try{fs.unlinkSync(tmp);}catch(e){if(e.code!=='ENOENT')throw e;}}
 }
}
module.exports={DigestStore};
