'use strict';
// Narrow, internal CDP implementation. Never register "callForTarget" as a
// connector tool. The browser host owns the actual native controller binding.
const {validTarget}=require('./agent-session.cjs');
const roles=new Set(['button','link','textbox','searchbox','checkbox','radio','combobox','slider','switch','tab','menuitem','option']);
const keyOf=t=>JSON.stringify([t.id,t.controller,t.generation,t.origin]);
const sensitive=/password|passcode|pin\b|one.time|otp\b|verification.code|credit.card|card.number|cvv|cvc|security.code|social.security|secret|token/i;
const attr=n=>Object.fromEntries(Array.from({length:(n.attributes||[]).length/2},(_,i)=>[n.attributes[2*i],n.attributes[2*i+1]]));
class AgentCdpAdapter {
  #nodes=new Map();#key='';
  constructor(host){this.host=host;}
  currentTarget(){return this.host.currentTarget();}
  async #call(target,method,params={}){
    const current=await this.currentTarget();
    if(!validTarget(current)||!validTarget(target)||keyOf(current)!==keyOf(target))throw Error('Document changed');
    // The native host must also enforce the mode, exact reference and
    // navigation generation immediately before dispatch.
    return this.host.callForTarget(target,method,params);
  }
  async #safeNode(target,id,kind){
    if(this.#key!==keyOf(target)||!this.#nodes.has(id))throw Error('Refresh the page inspection');
    const n=(await this.#call(target,'DOM.describeNode',{backendNodeId:id})).node;
    if(!n||n.backendNodeId!==id)throw Error('Element changed');
    const a=attr(n),type=(a.type||'text').toLowerCase();
    if(a.disabled!==undefined||a.hidden!==undefined||a.inert!==undefined||a['aria-hidden']==='true'||a['aria-disabled']==='true'||
      sensitive.test([a.type,a.autocomplete,a.name,a.id,a['aria-label'],this.#nodes.get(id).name].join(' ')))throw Error('Element not eligible');
    if(kind==='type'&&(!['INPUT','TEXTAREA'].includes(n.nodeName)||!['text','search'].includes(type)||a.readonly!==undefined))throw Error('Text field not eligible');
    return n;
  }
  async execute(target,op){
    if(op.op==='inspect'){
      const response=await this.#call(target,'Accessibility.getFullAXTree');
      const elements=[];
      this.#nodes.clear();this.#key=keyOf(target);
      for(const n of response.nodes||[]){
        const role=n.role?.value,id=n.backendDOMNodeId,name=String(n.name?.value||'').trim().slice(0,160);
        if(n.ignored||!roles.has(role)||!name||sensitive.test(name)||!Number.isSafeInteger(id)||id<1||
          elements.length>=200)continue;
        if((n.properties||[]).some(p=>['disabled','hidden','protected'].includes(p.name)&&p.value?.value===true))continue;
        // Backend IDs belong to the native renderer, not CSS supplied by the
        // outside agent. Do not return AX "value", DOM attributes or cookies.
        const element={id,role,name,safe:true};
        this.#nodes.set(id,element);elements.push(element);
      }
      return {elements};
    }
    if(op.op==='scroll'){
      this.#nodes.clear();
      const {cssVisualViewport:v}=await this.#call(target,'Page.getLayoutMetrics');
      if(!v||v.clientWidth<=0||v.clientHeight<=0)throw Error('No visible page');
      await this.#call(target,'Input.dispatchMouseEvent',{type:'mouseWheel',x:Math.floor(v.clientWidth/2),y:Math.floor(v.clientHeight/2),deltaX:0,deltaY:op.deltaY});
      return {ok:true};
    }
    if(!['click','type'].includes(op.op))throw Error('Unsupported browser action');
    try{
      await this.#safeNode(target,op.element,op.op);
      if(op.op==='type'){
        await this.#call(target,'DOM.focus',{backendNodeId:op.element});
        await this.#safeNode(target,op.element,'type');
        await this.#call(target,'Input.insertText',{text:op.text});
        return {ok:true};
      }
      const {model}=await this.#call(target,'DOM.getBoxModel',{backendNodeId:op.element});
      const q=model?.content;
      if(!Array.isArray(q)||q.length!==8||!q.every(Number.isFinite))throw Error('Element has no visible bounds');
      const x=Math.floor((q[0]+q[4])/2),y=Math.floor((q[1]+q[5])/2);
      const {cssVisualViewport:v}=await this.#call(target,'Page.getLayoutMetrics');
      if(!v||x<0||y<0||x>=v.clientWidth||y>=v.clientHeight)throw Error('Element outside viewport; scroll first');
      const hit=await this.#call(target,'DOM.getNodeForLocation',{x,y,includeUserAgentShadowDOM:false,ignorePointerEventsNone:false});
      if(hit.backendNodeId!==op.element)throw Error('Element no longer owns this pointer location');
      await this.#call(target,'Input.dispatchMouseEvent',{type:'mousePressed',x,y,button:'left',buttons:1,clickCount:1});
      await this.#call(target,'Input.dispatchMouseEvent',{type:'mouseReleased',x,y,button:'left',buttons:0,clickCount:1});
      return {ok:true};
    }finally{this.#nodes.clear();}
  }
}
module.exports={AgentCdpAdapter};
