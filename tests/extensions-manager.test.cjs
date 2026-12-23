'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
const html=read('ui/index.html');
const manager=read('ui/extensions-ui.js');
const styles=read('ui/styles.css');
const native=read('native/desktop/src-tauri/src/main.rs');
const backend=read('native/desktop/src-tauri/src/extensions.rs');
const archive=read('native/desktop/src-tauri/src/extension_archive.rs');

test('Extensions has a dedicated toolbar control immediately before Downloads',()=>{
  assert.match(html,/id="extensionsButton"/);
  assert.ok(html.indexOf('id="extensionsButton"')<html.indexOf('id="downloadsButton"'));
  assert.match(html,/src="\.\/extensions-ui\.js"/);
  assert.match(html,/id="extensionsPanel"/);
  assert.doesNotMatch(html,/class="extension-settings"/);
});
test('Minternet owns one full card; Firefox and Chrome have equal split source cards',()=>{
  assert.match(html,/extensions-minternet-card/);
  assert.equal((html.match(/extensions-split-card/g)||[]).length,2);
  assert.equal((html.match(/extensions-import-half/g)||[]).length,2);
  assert.equal((html.match(/extensions-store-half/g)||[]).length,2);
  assert.ok(html.indexOf('extensions-minternet-card')<html.indexOf('id="firefoxExtensionStore"'));
  assert.ok(html.indexOf('id="firefoxExtensionStore"')<html.indexOf('id="chromeExtensionStore"'));
  assert.match(styles,/\.extensions-source-card\s*\{[\s\S]*?aspect-ratio:1/);
  assert.match(styles,/\.extensions-card-half\s*\{[\s\S]*?flex:1 1 50%/);
  for(const source of ['minternet','firefox','chrome']){
    assert.match(html,new RegExp('data-extension-import="'+source+'"'));
  }
});
test('Import uses trusted native commands and awaits live WebView2 activation',()=>{
  assert.match(manager,/extensions-import/);
  assert.match(manager,/extensions-list/);
  assert.match(manager,/extensions-toggle/);
  assert.match(manager,/extensions-remove/);
  assert.match(manager,/window\.addEventListener\?\.\('blur'/);
  assert.match(native,/mod extensions;/);
  assert.match(native,/extension_archive::import\(/);
  assert.match(archive,/pub fn import\(/);
  assert.match(archive,/MAX_DEPTH/);
  assert.match(archive,/MAX_EXPANDED/);
  assert.match(native,/extensions::set_enabled/);
  assert.match(native,/extensions::remove/);
  assert.match(native,/browser_extensions_enabled\(true\)/);
  assert.match(native,/extensions::isolated_site_dir/);
  assert.match(native,/extensions::active_dir/);
  assert.match(backend,/MAX_COMPRESSED/);
  assert.match(backend,/MAX_TOTAL/);
  assert.match(backend,/enclosed_name/);
  assert.match(backend,/extension_id_ok/);
  assert.match(backend,/manifest\.json/);
});
test('Store actions do not misrepresent unsupported one-click installation',()=>{
  assert.match(manager,/https:\/\/addons\.mozilla\.org\/en-US\/firefox\//);
  assert.match(manager,/https:\/\/chromewebstore\.google\.com\//);
  assert.match(html,/not currently supported/);
  assert.match(html,/Firefox-only APIs may not work/);
});

test('live import awaits WebView2 completion and isolates private, Tor and secret tabs',()=>{
  assert.match(native,/activate_imported_extensions\(&app,&result,first\)\.await/);
  assert.match(native,/ProfileAddBrowserExtensionCompletedHandler::create/);
  assert.match(native,/rx\.recv_timeout/);
  assert.match(native,/!t\.private&&!t\.tor&&t\.secret_id\.is_none\(\)/);
  assert.match(manager,/result\.activationError/);
  assert.match(manager,/result\.activateOnNavigation/);
});

test('installed Marmaladeum has a dedicated toolbar action immediately left of Downloads',()=>{const toolbar=read('ui/marmalade-toolbar.js');assert.match(backend,/marmaladeToolbar/);assert.match(backend,/"Marmaladeum"\|"Marmalade Library"/);assert.match(html,/id="marmaladeExtensionButtons"[\s\S]*?<button id="downloadsButton"/);assert.match(html,/src="\.\/marmalade-toolbar\.js"/);assert.match(manager,/minternetMarmaladeToolbar\?\.sync\(extensions\)/);assert.match(toolbar,/e\?\.enabled&&e\.marmaladeToolbar===true/);assert.match(toolbar,/!t\.private&&!t\.tor&&!t\.secretTab/);assert.match(toolbar,/e\.isTrusted&&enabled/);assert.match(toolbar,/https:\/\/marmaladeum\.com\//);assert.match(toolbar,/api.command\('marmalade-watch'\)/);assert.match(read('ui/marmalade-toolbar.svg'),/<svg/);});

test('Marmalade toolbar waits for its DOM and does not mount twice',()=>{const js=read('ui/marmalade-toolbar.js');assert.match(html,/<script src="\.\/marmalade-toolbar\.js" defer><\/script>/);assert.match(js,/document\.readyState==='loading'/);assert.match(js,/addEventListener\('DOMContentLoaded',mountMarmaladeToolbar,\{once:true\}\)/);assert.match(js,/\|\|window\.minternetMarmaladeToolbar\)return/);});

test('Watch Together attaches a selected native tab instead of only opening a URL',()=>{const toolbar=read('ui/marmalade-toolbar.js'),watch=read('native/desktop/src-tauri/src/marmalade_watch.rs');assert.match(toolbar,/api.command\('marmalade-watch'\)/);assert.match(native,/Watch Together requires trusted browser chrome/);assert.match(watch,/WatchState\(Mutex<HashMap<u32,Link>>\)/);assert.match(watch,/t.url==link.url/);assert.match(watch,/view.eval_with_callback/);assert.match(watch,/!t.private&&!t.tor&&t.secret_id.is_none/);assert.match(watch,/m\["expectedUrl"\]/);});

test('native mirror is scoped to the selected source, acknowledged room, and local media signaling',()=>{const watch=read('native/desktop/src-tauri/src/marmalade_watch.rs'),mirror=read('native/desktop/src-tauri/src/marmalade_local_mirror.js');assert.match(watch,/l.session==session&&l.acknowledged/);assert.match(watch,/fn local_sdp/);assert.match(watch,/mirror-result/);assert.match(mirror,/new RTCPeerConnection\(\{iceServers:\[\]\}\)/);assert.match(mirror,/if\(video.mediaKeys\)throw/);assert.match(mirror,/capture.call\(video\)/);assert.match(mirror,/mutedByUs/);});

test('Watch Together uses string IPC and an explicit browser acknowledgement',()=>{const w=read('native/desktop/src-tauri/src/marmalade_watch.rs'),m=read('native/desktop/src-tauri/src/media_devices.rs');assert.match(w,/"type":"selection-ready"/);assert.match(w,/"protocol":2/);assert.match(w,/postMessage\(JSON.stringify/);assert.match(w,/Value::String\(s\)=>serde_json::from_str::<Value>\(&s\)/);assert.match(w,/top.as_deref\(\)==Some\(from.as_str\(\)\)/);assert.doesNotMatch(m,/marmalade_watch::message\(/);assert.match(m,/message.get\("minternetMedia"\)/);assert.equal((native.match(/marmalade_watch::attach\(app,id,&created\)/g)||[]).length,1);});
