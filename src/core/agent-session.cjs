'use strict';
/*
 * Local browser agent capability gate. It is deliberately transport-neutral:
 * this module does not open a socket, supply an eval command, or communicate
 * with a provider. A native host must supply exact controller identity and
 * navigation generation, and expose grant/approve/revoke only to owner UI.
 */
const {randomBytes,timingSafeEqual}=require('node:crypto');
const MAX_AGE=5*60*1000, APPROVAL_AGE=15*1000;
const OPS=Object.freeze({
  inspect:{write:false,keys:[]},
  click:{write:true,keys:['element']},
  type:{write:true,keys:['element','text']},
  scroll:{write:false,keys:['deltaY']},
});
const token=()=>randomBytes(32).toString('base64url');
const same=(a,b)=>{if(typeof a!=='string'||typeof b!=='string')return false;const x=Buffer.from(a),y=Buffer.from(b);return x.length===y.length&&timingSafeEqual(x,y);};
const validTarget=t=>!!t&&typeof t.id==='string'&&typeof t.controller==='string'&&
  Number.isSafeInteger(t.generation)&&t.generation>=0&&t.mode==='normal'&&
  !t.locked&&!t.loading&&typeof t.origin==='string'&&(() => {
    try { const u=new URL(t.origin);return u.protocol==='https:'&&u.origin===t.origin&&
      !u.username&&!u.password&&u.hostname!=='tauri.localhost'&&!u.hostname.endsWith('.onion'); }
    catch {return false;}
  })();
const identity=t=>JSON.stringify([t.id,t.controller,t.generation,t.origin]);
function parseOperation(input){
  if(!input||typeof input!=='object'||Array.isArray(input))throw Error('Invalid operation');
  if(!Object.hasOwn(OPS,input.op))throw Error('Unsupported operation');
  const spec=OPS[input.op];
  const keys=Object.keys(input).sort().join(',');
  if(keys!==['op',...spec.keys].sort().join(','))throw Error('Unexpected arguments');
  if(spec.keys.includes('element')&&(!Number.isSafeInteger(input.element)||input.element<1))throw Error('Invalid element');
  if(input.op==='type'&&(typeof input.text!=='string'||input.text.length>2048||/\p{Cc}/u.test(input.text)))throw Error('Invalid text');
  if(input.op==='scroll'&&(!Number.isSafeInteger(input.deltaY)||Math.abs(input.deltaY)>1200||!input.deltaY))throw Error('Invalid scroll');
  // Fixed ordering for exact approval comparison.
  return {op:input.op,...Object.fromEntries(spec.keys.map(k=>[k,input[k]]))};
}
class AgentSession {
  #session=null;#approval=null;#busy=false;#elements=new Set();
  constructor(adapter,clock=Date.now){this.adapter=adapter;this.clock=clock;}
  grant(ownerSelectedTarget,mode='read'){
    if(this.#busy)throw Error('Wait until current operation finishes');
    if(!validTarget(ownerSelectedTarget)||!['read','interact'].includes(mode))throw Error('This tab cannot be shared');
    this.revoke();
    const id=token();
    this.#session={id,target:identity(ownerSelectedTarget),mode,expires:this.clock()+MAX_AGE};
    return id;
  }
  revoke(){this.#session=null;this.#approval=null;this.#elements.clear();}
  #check(id,target){
    const s=this.#session;
    if(!s||!same(id,s.id))throw Error('No active permission');
    if(this.clock()>=s.expires||!validTarget(target)||identity(target)!==s.target){
      this.revoke();throw Error('Tab or document changed; sharing ended');
    }
    return s;
  }
  // Must be invoked through trusted local owner controls, never through the
  // external tool dispatcher. Content can request but cannot mint approval.
  approve(id,target,operation){
    const s=this.#check(id,target);const op=parseOperation(operation);
    if(!OPS[op.op].write||s.mode!=='interact'||!this.#elements.has(op.element))throw Error('Action not eligible for approval');
    const nonce=token();
    this.#approval={nonce,operation:JSON.stringify(op),expires:this.clock()+APPROVAL_AGE};
    return nonce;
  }
  async execute(id,operation,approval){
    if(this.#busy)throw Error('Another operation in progress');
    this.#busy=true;
    try{
      const target=await this.adapter.currentTarget();
      const s=this.#check(id,target),op=parseOperation(operation);
      const spec=OPS[op.op];
      if(op.op==='scroll'&&s.mode!=='interact')throw Error('Interaction not granted');
      if(spec.write){
        const a=this.#approval;this.#approval=null;
        if(s.mode!=='interact'||!this.#elements.has(op.element)||!a||
          !same(approval,a.nonce)||this.clock()>=a.expires||a.operation!==JSON.stringify(op))throw Error('Exact local approval required');
      }
      // Every adapter operation must itself revalidate the native controller,
      // generation, scope and element just before touching it; never dispatch
      // by current active tab after an await. No raw CDP or JS is exposed.
      const result=await this.adapter.execute(target,op);
      this.#check(id,await this.adapter.currentTarget());
      if(op.op==='inspect'){
        this.#elements=new Set((result.elements||[]).filter(e=>Number.isSafeInteger(e.id)&&e.id>0&&e.safe===true).map(e=>e.id));
        // A fresh snapshot invalidates old approval and element references.
        this.#approval=null;
      }
      if(spec.write||op.op==='scroll')this.#elements.clear();
      return result;
    }finally{this.#busy=false;}
  }
}
module.exports={AgentSession,parseOperation,validTarget};
