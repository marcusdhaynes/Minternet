(query, backward, advance) => {
  const KEY='minternet-find-match', ACTIVE='minternet-find-active';
  const state=window.__minternetFindState||(window.__minternetFindState={query:'',ranges:[],index:-1,docs:[],sheets:[]});
  function clear(){
    for(const doc of state.docs){try{doc.defaultView.CSS.highlights.delete(KEY);doc.defaultView.CSS.highlights.delete(ACTIVE);doc.getElementById('minternet-find-styles')?.remove();}catch{}}
    for(const [doc,sheet] of state.sheets||[]){try{doc.adoptedStyleSheets=doc.adoptedStyleSheets.filter(s=>s!==sheet);}catch{}}
    state.sheets=[];state.docs=[];state.ranges=[];state.index=-1;state.query='';
  }
  if(!query){clear();return {count:0,index:0};}
  if(!window.CSS?.highlights||typeof Highlight!=='function'){
    const found=typeof window.find==='function'&&window.find(query,false,backward,true,false,false,false);
    return {count:found?1:0,index:found?1:0,limited:true};
  }
  const prior=state.query===query?state.ranges[state.index]:null,priorIndex=state.index;
  clear();
  const MAX=10000,visited=new Set();
  const special=new Set(['.','*','+','?','^','$','{','}','(',')','|','[',']','\\']);
  const pattern=new RegExp(Array.from(query,c=>special.has(c)?'\\'+c:c).join(''),'giu');
  function scan(doc){
    if(!doc?.body||visited.has(doc)||state.ranges.length>=MAX)return;
    visited.add(doc);state.docs.push(doc);
    const rules='::highlight('+KEY+'){background:#f3d36b;color:#15151c} ::highlight('+ACTIVE+'){background:#ff9447;color:#17121a}';
    try{
      const sheet=new doc.defaultView.CSSStyleSheet();sheet.replaceSync(rules);doc.adoptedStyleSheets=[...doc.adoptedStyleSheets,sheet];state.sheets.push([doc,sheet]);
    }catch{
      const style=doc.createElement('style');style.id='minternet-find-styles';style.textContent=rules;(doc.head||doc.documentElement).append(style);
    }
    const win=doc.defaultView,walker=doc.createTreeWalker(doc.body,NodeFilter.SHOW_TEXT);
    let groups=[],group=[],lastBlock=null,offset=0;
    const styles=new WeakMap();
    function getStyle(el){let s=styles.get(el);if(!s){s=win.getComputedStyle(el);styles.set(el,s);}return s;}
    function container(el){
      for(let p=el;p&&p!==doc.body;p=p.parentElement){if(!['inline','contents','ruby','ruby-text'].includes(getStyle(p).display))return p;}
      return doc.body;
    }
    function eligible(node){
      if(!node.nodeValue||!node.parentElement||node.parentElement.closest('script,style,noscript,template,textarea,select,[hidden],[inert]'))return false;
      for(let p=node.parentElement;p;p=p.parentElement){const s=getStyle(p);if(s.display==='none'||s.visibility==='hidden'||s.visibility==='collapse'||s.contentVisibility==='hidden')return false;if(p===doc.body)break;}
      return true;
    }
    for(let node=walker.nextNode();node;node=walker.nextNode()){
      if(!eligible(node))continue;
      const block=container(node.parentElement);
      if(lastBlock!==block){if(group.length)groups.push(group);group=[];offset=0;lastBlock=block;}
      const raw=node.nodeValue;group.push({node,start:offset,end:offset+raw.length,text:raw});offset+=raw.length;
    }
    if(group.length)groups.push(group);
    const ranges=[];
    for(const parts of groups){
      const str=parts.map(p=>p.text).join('');pattern.lastIndex=0;
      let match,first=0,last=0;
      while((match=pattern.exec(str))&&state.ranges.length<MAX){
        const start=match.index,end=start+match[0].length;
        while(first+1<parts.length&&parts[first].end<=start)first++;
        last=Math.max(last,first);while(last+1<parts.length&&parts[last].end<end)last++;
        try{const range=doc.createRange();range.setStart(parts[first].node,start-parts[first].start);range.setEnd(parts[last].node,end-parts[last].start);
          if(range.getClientRects().length){ranges.push(range);state.ranges.push(range);}
        }catch{}
      }
      if(state.ranges.length>=MAX)break;
    }
    try{win.CSS.highlights.set(KEY,new win.Highlight(...ranges));}catch{}
    for(const frame of doc.querySelectorAll('iframe,frame')){try{scan(frame.contentDocument);}catch{}}
  }
  scan(document);state.query=query;
  const count=state.ranges.length;
  if(!count)return {count:0,index:0};
  let same=prior?state.ranges.findIndex(r=>r.startContainer===prior.startContainer&&r.startOffset===prior.startOffset&&r.endContainer===prior.endContainer&&r.endOffset===prior.endOffset):-1;
  if(same<0&&prior)same=Math.min(priorIndex,count-1);
  state.index=same<0?(backward?count-1:0):advance?(same+(backward?-1:1)+count)%count:same;
  const range=state.ranges[state.index],doc=range.startContainer.ownerDocument;
  try{
    const win=doc.defaultView,highlight=new win.Highlight(range);highlight.priority=1;win.CSS.highlights.set(ACTIVE,highlight);
    range.startContainer.parentElement?.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'});
    const rect=range.getBoundingClientRect();
    if(rect.top<0||rect.bottom>win.innerHeight)win.scrollBy({top:rect.top-win.innerHeight/2,behavior:'instant'});
    for(let frame=win.frameElement;frame;frame=frame.ownerDocument.defaultView.frameElement)frame.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'});
  }catch{}
  return {count,index:state.index+1,capped:count>=MAX};
}