'use strict';
// Transport-neutral private MCP contract. This module is not a server, has no
// listener, and is never bundled into the native browser. The authenticated
// relay host must supply an owner-bound function to route to the device.
const {randomBytes}=require('node:crypto');
const TTL=60_000, MAX_PENDING=8;
const schema=(properties={},required=[])=>({type:'object',additionalProperties:false,properties,required});
const element={type:'integer',minimum:1,maximum:Number.MAX_SAFE_INTEGER};
const tool=(name,description,inputSchema,readOnly,destructive)=>({
 name,description,inputSchema,annotations:{readOnlyHint:readOnly,destructiveHint:destructive,openWorldHint:true}
});
const TOOLS=Object.freeze([
 tool('inspect_shared_page','Read labels and roles from the currently authorized ordinary browser page. Never returns stored passwords, cookies, or hidden field values.',schema(),true,false),
 tool('scroll_shared_page','Scroll the already authorized ordinary page. A local interaction grant is required.',schema({deltaY:{type:'integer',minimum:-1200,maximum:1200}},['deltaY']),false,false),
 tool('request_page_click','Request a click on an inspected element. The browser owner reviews the exact target before execution.',schema({element},['element']),false,true),
 tool('request_page_text','Request entering ordinary non-secret text into an inspected field. The browser owner approves the exact target and text before execution.',schema({element,text:{type:'string',minLength:1,maxLength:2048}},['element','text']),false,true),
 tool('check_page_request','Check the outcome of an earlier request in this same pairing. A request is not completed until the device confirms the result.',schema({requestId:{type:'string',minLength:43,maxLength:43}},['requestId']),true,false)
]);
const ownKeys=(o,keys)=>o&&typeof o==='object'&&!Array.isArray(o)&&Object.keys(o).sort().join(',')===keys.slice().sort().join(',');
const validId=id=>Number.isSafeInteger(id)&&id>0;
const token=()=>randomBytes(32).toString('base64url');
const reply=v=>({content:[{type:'text',text:JSON.stringify(v)}]});
const error=message=>({isError:true,content:[{type:'text',text:JSON.stringify({error:message})}]});
class ConnectorContract{
 #pending=new Map();#closed=false;#busy=false;#epoch=0;
 constructor(device,clock=Date.now){this.device=device;this.clock=clock;}
 #prune(){for(const [id,p] of this.#pending)if(this.clock()>=p.expires){this.#pending.delete(id);if(p.status==='awaiting_owner')this.device.cancelOwnerRequest(id);}}
 // The transport host must authenticate each call and select the matching
 // per-owner contract instance. No tool accepts a user identifier, token,
 // target URL, native tab id or arbitrary command from the model.
 listTools(){return this.#closed?[]:JSON.parse(JSON.stringify(TOOLS));}
 revoke(){
  this.#closed=true;this.#epoch++;this.#pending.clear();
  // Device must invalidate pre-dispatch grants synchronously, independent of
  // the relay; a network timeout does not authorize continued operations.
  this.device.revoke();
 }
 async call(name,args){
  if(this.#closed)return error('Pairing revoked.');
  if(this.#busy)return error('Another page request is in progress.');
  this.#prune();this.#busy=true;
  const epoch=this.#epoch;
  try{
   if(name==='check_page_request'){
    if(!ownKeys(args,['requestId'])||typeof args.requestId!=='string'||!/^[A-Za-z0-9_-]{43}$/.test(args.requestId))return error('Invalid request.');
    const p=this.#pending.get(args.requestId);
    if(!p)return error('Request not found or expired.');
    return reply({requestId:args.requestId,status:p.status});
   }
   if(name==='inspect_shared_page'||name==='scroll_shared_page'){
    const inspect=name==='inspect_shared_page';
    if(inspect?!ownKeys(args,[]):(!ownKeys(args,['deltaY'])||!Number.isSafeInteger(args.deltaY)||!args.deltaY||Math.abs(args.deltaY)>1200))return error('Invalid arguments.');
    const result=await this.device.execute(inspect?{op:'inspect'}:{op:'scroll',deltaY:args.deltaY});
    if(this.#closed||epoch!==this.#epoch)return error('Pairing revoked.');
    if(!inspect)return result?.ok===true?reply({ok:true}):error('Scroll not confirmed.');
    if(!Array.isArray(result?.elements))return error('Page inspection not confirmed.');
    const elements=result.elements.filter(e=>validId(e?.id)&&typeof e.role==='string'&&typeof e.name==='string'&&e.role.length<=32&&e.name.length<=160).slice(0,200).map(({id,role,name})=>({id,role,name}));
    return reply({elements});
   }
   if(!['request_page_click','request_page_text'].includes(name))return error('Unknown tool.');
   const typing=name==='request_page_text';
   if(!ownKeys(args,typing?['element','text']:['element'])||!validId(args.element)||
      (typing&&(typeof args.text!=='string'||!args.text.length||args.text.length>2048||/\p{Cc}/u.test(args.text))))return error('Invalid arguments.');
   if(this.#pending.size>=MAX_PENDING)return error('Too many pending requests.');
   const requestId=token(),op=typing?{op:'type',element:args.element,text:args.text}:{op:'click',element:args.element};
   // Request metadata travels only to the authenticated local device. The
   // device presents verified current label/role in trusted chrome and
   // records exact approval; the provider cannot approve for the owner.
   this.#pending.set(requestId,{status:'awaiting_owner',expires:this.clock()+TTL});
   let accepted;
   try{accepted=await this.device.requestOwnerApproval(requestId,op,TTL);}catch{this.#pending.delete(requestId);this.device.cancelOwnerRequest(requestId);return error('Local approval request unavailable.');}
   if(this.#closed||epoch!==this.#epoch)return error('Pairing revoked.');
   if(!accepted){this.#pending.delete(requestId);return error('The current page or element is not eligible.');}
   this.#prune();
   const pending=this.#pending.get(requestId);
   return pending?reply({requestId,status:pending.status}):error('Request expired.');
  }catch{return error('Browser operation unavailable; re-inspect the authorized page.');}
  finally{this.#busy=false;}
 }
 // Called only by the authenticated device channel. Never registered as MCP
 // tool. The local gate must have checked, consumed approval and confirmed
 // the exact operation. Do not accept claimed success from the provider.
 recordDeviceOutcome(requestId,status){
  this.#prune();const p=this.#pending.get(requestId);
  if(this.#closed||!p||p.status!=='awaiting_owner'||!['completed','denied','failed','revoked'].includes(status))return false;
  p.status=status;return true;
 }
}
module.exports={ConnectorContract,TOOLS};
