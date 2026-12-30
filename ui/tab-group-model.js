'use strict';
// Tiny, dependency-free tab-group model. Stable native sync IDs survive browser restart;
// transient native IDs, private/Tor/Secret tabs never enter persistent membership.
(function (root, factory) {
  const result = factory();
  if (typeof module === 'object' && module.exports) module.exports = result;
  if (root) root.MinternetGroupModel = result;
})(typeof window !== 'undefined' ? window : null, () => {
  const MAX_GROUPS = 40;
  const colors = ['red','orange','yellow','green','blue','purple','pink','white','black','violet','teal','amber','slate'];
  const makeId = () => typeof crypto !== 'undefined' && crypto.randomUUID
    ? crypto.randomUUID() : 'group-' + Math.random().toString(36).slice(2) + Date.now().toString(36);
  const name = value => typeof value === 'string' ? value.trim().slice(0, 42) : '';
  const color = value => typeof value === 'string' && (/^#[0-9a-f]{6}$/i.test(value) || colors.includes(value)) ? value : 'violet';
  const blank = () => ({ version: 1, groups: [], assignments: Object.create(null), order: [] });
  function hydrate(json) {
    let raw;
    try { raw = typeof json === 'string' ? JSON.parse(json) : json; }
    catch { return blank(); }
    const state = blank();
    if (!Array.isArray(raw?.groups)) return state;
    const seen = new Set();
    for (const g of raw.groups) {
      if (!g || typeof g !== 'object' || state.groups.length >= MAX_GROUPS) continue;
      const id = typeof g.id === 'string' && /^[a-z0-9-]{1,90}$/i.test(g.id) ? g.id : makeId();
      if (seen.has(id)) continue;
      seen.add(id);
      state.groups.push({ id, name: name(g.name), color: color(g.color), visible: g.visible !== false,
        collapsed: g.collapsed === true });
    }
    // Assignments are restored separately against the native session's ordered tabs.
    state.restoredSlots=Array.isArray(raw.slots)?raw.slots.slice(0,100).map(x=>typeof x==='string'?x:null):null;
    state.restoredOrder=Array.isArray(raw.visualOrder)?raw.visualOrder.filter(n=>Number.isSafeInteger(n)&&n>=0&&n<100):null;
    state.restoredTabState=raw.version===3&&Array.isArray(raw.tabState)?raw.tabState.slice(0,10000):null;
    return state;
  }
  const serialize = state => JSON.stringify({ version: 2, groups: state.groups, slots: state.order.map(id=>state.assignments[String(id)]||null) });
  const get = (state, id) => state.groups.find(g => g.id === id);
  const findTab = (state, tabId) => get(state, state.assignments[String(tabId)]);
  function create(state, attrs = {}) {
    if (state.groups.length >= MAX_GROUPS) return null;
    const g = { id: makeId(), name: name(attrs.name), color: color(attrs.color),
      visible: true, collapsed: false };
    state.groups.push(g);
    return g;
  }
  function update(state, id, attrs={}) {
    const g=get(state,id);
    if (!g) return false;
    if (Object.hasOwn(attrs,'name')) g.name=name(attrs.name);
    if (Object.hasOwn(attrs,'color')) g.color=color(attrs.color);
    if (Object.hasOwn(attrs,'visible')) g.visible=Boolean(attrs.visible);
    if (Object.hasOwn(attrs,'collapsed')) g.collapsed=Boolean(attrs.collapsed);
    return true;
  }
  function moveGroupRelative(state,movingId,targetId,after=false){
    if(movingId===targetId)return false;
    const moving=get(state,movingId),target=get(state,targetId);
    if(!moving||!target)return false;
    const next=state.groups.filter(group=>group.id!==movingId);
    next.splice(next.indexOf(target)+(after?1:0),0,moving);
    if(next.every((group,index)=>group===state.groups[index]))return false;
    state.groups=next;
    return true;
  }
  function remove(state,id) {
    const index=state.groups.findIndex(g=>g.id===id);
    if(index<0)return false;
    state.groups.splice(index,1);
    for(const key of Object.keys(state.assignments)) {
      if(state.assignments[key]===id)delete state.assignments[key];
    }
    return true;
  }
  function assign(state, tabId, id) {
    if(!Number.isSafeInteger(tabId)||tabId<1)return false;
    if(id==null){delete state.assignments[String(tabId)];return true;}
    if(!get(state,id))return false;
    state.assignments[String(tabId)]=id;
    return true;
  }
  // Move or group all panes of a supertab as one atomic visual unit.
  function assignMany(state,tabIds,id) {
    if(!Array.isArray(tabIds)||!tabIds.length||
       tabIds.some(tabId=>!Number.isSafeInteger(tabId)||tabId<1)||
       new Set(tabIds).size!==tabIds.length||
       (id!=null&&!get(state,id)))return false;
    for(const tabId of tabIds)assign(state,tabId,id);
    return true;
  }
  function moveBlockRelative(state,movingIds,targetId,after=false) {
    if(!Array.isArray(movingIds)||!movingIds.length||
       new Set(movingIds).size!==movingIds.length||
       movingIds.includes(targetId)||!state.order.includes(targetId))return false;
    const moving=new Set(movingIds);
    const block=state.order.filter(id=>moving.has(id));
    if(block.length!==moving.size)return false;
    const next=state.order.filter(id=>!moving.has(id));
    const target=next.indexOf(targetId);
    if(target<0)return false;
    next.splice(target+(after?1:0),0,...block);
    state.order=next;
    return true;
  }
  function prune(state,tabIds) {
    const valid=new Set(tabIds.map(String));
    for(const key of Object.keys(state.assignments)) {
      if(!valid.has(key)||!get(state,state.assignments[key]))delete state.assignments[key];
    }
    state.order=state.order.filter(id=>valid.has(String(id)));
    for(const id of tabIds)if(!state.order.includes(id))state.order.push(id);
  }
  const persistentTab=t=>t&&!t.private&&!t.tor&&!t.isTor&&!t.secretTab&&!t.secretPending;
  const stableId=t=>persistentTab(t)&&typeof t.syncId==='string'&&/^[a-f0-9]{32}$/i.test(t.syncId)?t.syncId.toLowerCase():null;
  function persistentSnapshot(state,tabs){
    const normal=tabs.filter(persistentTab);
    const eligible=new Set(normal.map(t=>t.id));
    const protectedGroups=new Set(tabs.filter(t=>!persistentTab(t)).map(t=>state.assignments[String(t.id)]).filter(Boolean));
    const ordinaryGroups=new Set(normal.map(t=>state.assignments[String(t.id)]).filter(Boolean));
    const groups=state.groups.filter(g=>!protectedGroups.has(g.id)||ordinaryGroups.has(g.id));
    const allowed=new Set(groups.map(g=>g.id));
    const map=new Map(normal.map(t=>[t.id,t]));
    const ids=[...new Set([...state.order.filter(id=>eligible.has(id)),...normal.map(t=>t.id)])];
    if(normal.length&&normal.some(t=>!stableId(t))){
      // Older chrome engines without persistent IDs retain conservative v2 compatibility.
      const positions=new Map(normal.map((t,i)=>[t.id,i]));
      return {version:2,groups,slots:normal.map(t=>!t.pinned&&allowed.has(state.assignments[String(t.id)])?state.assignments[String(t.id)]:null),visualOrder:ids.map(id=>positions.get(id)).filter(i=>i!==undefined)};
    }
    const seen=new Set(),tabState=[];
    for(const id of ids){
      const t=map.get(id),syncId=stableId(t);
      if(!syncId||seen.has(syncId))continue;
      seen.add(syncId);
      const groupId=state.assignments[String(id)];
      tabState.push({syncId,groupId:!t.pinned&&allowed.has(groupId)?groupId:null});
    }
    return {version:3,groups,tabState};
  }
  // Recover an interrupted chrome-to-native commit by stable identity. The
  // pending local snapshot is newer than the native copy for its own tabs;
  // newly recovered secondary-window tabs must retain their native groups.
  function reconcilePending(native,pending){
    if(pending?.version!==3)return native;
    if(native?.version!==3)return pending;
    const localRecords=Array.isArray(pending.tabState)?pending.tabState:[];
    const localIds=new Set(localRecords.map(t=>t?.syncId?.toLowerCase()));
    const otherRecords=(native.tabState||[]).filter(t=>!localIds.has(t?.syncId?.toLowerCase()));
    const otherGroups=new Set(otherRecords.map(t=>t.groupId).filter(Boolean));
    const groups=[...(pending.groups||[])];
    const known=new Set(groups.map(g=>g.id));
    for(const g of native.groups||[])if(otherGroups.has(g.id)&&!known.has(g.id)){
      groups.push(g);known.add(g.id);
    }
    return {version:3,groups,tabState:[...localRecords,...otherRecords]};
  }
  function restorePersistent(state,tabs){
    if(!tabs.length)return false;
    if(state.restoredTabState!==null&&state.restoredTabState!==undefined){
      const map=new Map(),ambiguous=new Set();
      for(const t of tabs){const key=stableId(t);if(!key)continue;if(map.has(key)){ambiguous.add(key);map.delete(key);}else if(!ambiguous.has(key))map.set(key,t);}
      const restored=[],used=new Set();
      for(const record of state.restoredTabState){
        const key=typeof record?.syncId==='string'?record.syncId.toLowerCase():'';
        const t=map.get(key);
        if(!t||used.has(t.id))continue;
        used.add(t.id);restored.push(t.id);
        if(!t.pinned&&get(state,record.groupId))assign(state,t.id,record.groupId);
      }
      state.order=[...restored,...tabs.map(t=>t.id).filter(id=>!used.has(id))];
      state.restoredTabState=null;state.restoredSlots=null;state.restoredOrder=null;
      return true;
    }
    // Legacy slots excluded only private tabs and had no identity. Never
    // guess when the record counts differ, since the wrong tab could be hidden.
    if(state.restoredSlots&&tabs.every(persistentTab)&&state.restoredSlots.length===tabs.length){
      tabs.forEach((t,i)=>{if(!t.pinned&&get(state,state.restoredSlots[i]))assign(state,t.id,state.restoredSlots[i]);});
      if(state.restoredOrder)state.order=[...new Set([...state.restoredOrder.map(i=>tabs[i]?.id).filter(Boolean),...tabs.map(t=>t.id)])];
    }
    state.restoredSlots=null;state.restoredOrder=null;
    return true;
  }
  function sortedTabs(state,tabs) {
    const pos=new Map(state.order.map((id,i)=>[id,i]));
    return [...tabs].sort((a,b)=>(pos.get(a.id)??Infinity)-(pos.get(b.id)??Infinity));
  }
  function insertAfter(state,newId,openerId) {
    if (!Number.isSafeInteger(newId)||!Number.isSafeInteger(openerId)||
        newId===openerId||!state.order.includes(openerId))return false;
    const without=state.order.filter(id=>id!==newId);
    without.splice(without.indexOf(openerId)+1,0,newId);
    state.order=without;
    return true;
  }
  function moveRelative(state,movingId,targetId,after=false) {
    if(movingId===targetId||!state.order.includes(movingId)||!state.order.includes(targetId))return false;
    const next=state.order.filter(id=>id!==movingId);
    const at=next.indexOf(targetId);
    if(at<0)return false;
    next.splice(at+(after?1:0),0,movingId);
    state.order=next;
    return true;
  }
  function tabsIn(state,gid,tabs) {
    return sortedTabs(state,tabs).filter(t=>state.assignments[String(t.id)]===gid);
  }
  function isVisibleTab(state,tabId) {
    const g=findTab(state,tabId);
    return !g||(g.visible&&!g.collapsed);
  }
  function visibleFallback(state,tabs,excludeId) {
    // A pinned tab takes priority over every regular group when a group is
    // hidden. If everything is grouped/hidden, return null for the real home.
    const others=tabs.filter(t=>t.id!==excludeId);
    return others.find(t=>t.pinned)?.id ??
      others.find(t=>isVisibleTab(state,t.id))?.id ?? null;
  }
  return { colors, MAX_GROUPS, blank, hydrate, serialize, get, findTab, create, update, remove,
    assign, assignMany, prune, sortedTabs, insertAfter, moveRelative, moveBlockRelative, moveGroupRelative,
    tabsIn, isVisibleTab, visibleFallback, persistentSnapshot, reconcilePending, restorePersistent };
});
