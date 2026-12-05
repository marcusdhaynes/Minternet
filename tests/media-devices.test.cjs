'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');

test('microphone and camera no longer have unconditional native Deny',()=>{
  const main=read('native/desktop/src-tauri/src/main.rs');
  const module=read('native/desktop/src-tauri/src/media_devices.rs');
  assert.match(main,/PermissionKind::Microphone \| PermissionKind::Camera\s*=>\s*PermissionResponse::Default/);
  assert.match(main,/media_devices::attach\(app,id,&created,private\)/);
  assert.match(main,/media_devices::MediaDeviceState::default\(\)/);
  assert.match(module,/args\.Uri\(&mut wide\)/);
  assert.match(module,/SetSavesInProfile\(false\)/);
  assert.match(module,/COREWEBVIEW2_PERMISSION_STATE_ALLOW/);
  assert.match(module,/COREWEBVIEW2_PERMISSION_STATE_DENY/);
  assert.match(module,/SetPermissionState\(kind,PCWSTR/);
  assert.match(module,/media-devices/);
  assert.match(module,/private/);
});
function uiHtml(){return read('ui/media-devices-ui.js');}
test('active-media icon is directly after Favorites and popover matches existing surface',()=>{
  const html=read('ui/index.html');
  const star=html.indexOf('id="bookmarkThisPage"');
  const icon=html.indexOf('id="mediaDevicesButton"');
  const end=html.indexOf('</form>',star);
  assert.ok(star>=0&&icon>star&&icon<end);
  assert.match(html,/media-devices-ui\.js/);
  assert.match(html,/mediaDevicesButton" class="media-devices-button" hidden/);
  const css=read('ui/styles.css');
  assert.match(css,/\.media-devices-popup/);
  assert.match(uiHtml(),/system-popup-root minternet-context-menu/);
});
test('all device dropdowns show Disabled first, then System Default',()=>{
  const ui=read('ui/media-devices-ui.js');
  const script=new vm.Script(ui,{filename:'ui/media-devices-ui.js'});
  assert.ok(script);
  const first=ui.indexOf("[['disabled','Disabled'],['default','System Default']]");
  assert.ok(first>0,'Disabled-first option order');
  for(const id of ['speakerDevice','microphoneDevice','cameraDevice']){
    assert.ok(ui.includes(id));
  }
  for(const permission of ['ask','once','session','allow','block']){
    assert.match(ui,new RegExp("'"+permission+"'"));
  }
});
test('media probes only report capture status to native host, never native methods',()=>{
  const script=read('ui/site-media-bridge.js');
  new vm.Script(script);
  assert.match(script,/window\.chrome\.webview\.postMessage/);
  assert.match(script,/media\.getUserMedia/);
  assert.match(script,/track\.stop=function/);
  assert.match(script,/deviceId=\{exact:/);
  assert.match(script,/element\.setSinkId/);
  assert.doesNotMatch(script,/window\.__TAURI__/);
});

test('native permission requests are deferred to themed trusted chrome and persist explicit choices',()=>{
 const main=read('native/desktop/src-tauri/src/main.rs'), native=read('native/desktop/src-tauri/src/media_devices.rs'),ui=uiHtml();
 assert.match(native,/GetDeferral\(\)/);
 assert.match(native,/deferral\.Complete\(\)/);
 assert.match(native,/p\.private\|\|persist\(app\)\.is_ok\(\)/);
 assert.match(native,/still_current\(app,&p\)/);
 assert.match(native,/top\.as_deref\(\)!=Some\(origin\.as_str\(\)\)/);
 assert.match(main,/site-media-prompt-answer/);
 assert.match(ui,/media-permission-prompt/);
 assert.match(ui,/Saved Site Permissions/);
 assert.match(ui,/site-media-revoke-saved/);
});

test('remembered permission and live capture are visually distinguished, navigation cancels pending grants',()=>{
 const n=read('native/desktop/src-tauri/src/media_devices.rs'),u=uiHtml(),css=read('ui/styles.css');
 assert.match(n,/prompts::cancel_tab\(&task,id\)/);
 assert.match(n,/let mut durable=store.saved.get/);
 assert.match(u,/trigger.dataset.capture=live\?'live':remembered\?'saved':'idle'/);
 assert.match(css,/data-capture="live"/);
});

test('site audio routing does not reopen the default sink on play, telemetry or DOM updates',async()=>{
 const calls=[],listeners=new Map(),mutations=[];
 const element={tagName:'VIDEO',sinkId:'',muted:false,paused:false,hasAttribute:()=>false,
   async setSinkId(id){calls.push(id);this.sinkId=id;}};
 const mediaDevices={getUserMedia:async()=>({getTracks:()=>[]}),enumerateDevices:async()=>[],addEventListener(){}};
 const document={documentElement:{},querySelectorAll:()=>[element],
   addEventListener:(name,fn)=>listeners.set(name,fn)};
 const window={chrome:{webview:{postMessage(){}}},addEventListener(){}};window.top=window;
 vm.runInNewContext(read('ui/site-media-bridge.js'),{window,document,navigator:{mediaDevices},
   location:{origin:'https://example.test'},MutationObserver:class{constructor(fn){mutations.push(fn);}observe(){}},
   queueMicrotask,setInterval:()=>0});
 listeners.get('DOMContentLoaded')();
 for(let i=0;i<10;i++){
   listeners.get('play')({target:element});
   mutations[0]([{addedNodes:[{nodeType:1,matches:()=>false,querySelector:()=>null}]}]);
 }
 assert.deepEqual(calls,[],'Default output must not be rebound');
 window.__minternetMediaApply({speakerDevice:'selected-device'});
 await new Promise(r=>setImmediate(r));
 assert.deepEqual(calls,['selected-device']);
 for(let i=0;i<10;i++)listeners.get('play')({target:element});
 assert.deepEqual(calls,['selected-device'],'Active output must not be rebound');
 window.__minternetMediaApply({speakerDevice:'default'});
 await new Promise(r=>setImmediate(r));
 assert.deepEqual(calls,['selected-device','']);
});
