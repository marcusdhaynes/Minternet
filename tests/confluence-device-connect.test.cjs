'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
test('Confluence connection is one action, with no duplicate persistence checkbox',()=>{
 const ui=read('ui/screen-access-ui.js');
 assert.doesNotMatch(ui,/type="checkbox"|screenAccessEnabled/);
 assert.match(ui,/Connect &amp; Authorize/);
 assert.match(ui,/desktop and system audio access for friends you approve/);
 assert.match(ui,/consentVersion:3/);
 assert.match(ui,/screen-access-sign-in/);
 assert.match(ui,/Stop & Pause/);
 assert.match(ui,/screen-access-sign-out/);
});
test('native host connection enables only after verified account authentication',()=>{
 const rs=read('native/desktop/src-tauri/src/screen_access.rs');
 const signIn=rs.slice(rs.indexOf('"screen-access-sign-in"=>'),rs.indexOf('"screen-access-sign-out"=>'));
 assert.match(signIn,/consentVersion/);
 assert.ok(signIn.indexOf('store_tokens(app,&payload,generation,true)?')<signIn.indexOf('inner.enabled=true'));
 assert.match(signIn,/if let Err\(e\)=save_config\(app\)/);
 assert.match(rs,/stored_consent\(&value\)&&signed_in\(\)/);
 assert.match(rs,/has_grant\(&contacts,contact\)/);
 assert.match(rs,/local_authorized\(app,generation\)/);
 const main=read('native/desktop/src-tauri/src/main.rs');
 assert.match(main,/if webview.label\(\)!="chrome"\{return Err\("Screen access/);
});
