'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
test('native extensions are installed, explicitly authorized, supervised, and not application-specific',()=>{
 const main=read('native/desktop/src-tauri/src/main.rs'),host=read('native/desktop/src-tauri/src/extension_companion.rs'),ui=read('ui/native-extension-ui.js'),html=read('ui/index.html');
 assert.doesNotMatch(main,/mod screen_access|confluence_host_probe|screen-access-connect-web/);
 assert.doesNotMatch(html,/screenAccessIndicator|screen-access-ui/);
 assert.doesNotMatch(ui,/Confluence|Supabase|marcusdhaynes/);
 assert.match(host,/verify_file\(d\)/);
 assert.match(host,/MessageDialogButtons::YesNo/);
 assert.match(host,/JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE/);
 assert.match(host,/AssignProcessToJobObject/);
 assert.match(host,/running\.call\("start"\)/);
 assert.match(host,/if !in_scope\(&url,&d.scope\)/);
 assert.match(main,/if webview.label\(\)!="chrome"\{return Err\("Native extension commands/);
 assert.match(main,/extension_companion::stop\(&app,source,id,true\)/);
});
