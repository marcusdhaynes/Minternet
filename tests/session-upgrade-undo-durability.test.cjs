'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const read=f=>fs.readFileSync(path.join(__dirname,'..',f),'utf8');
test('updater waits for actual old process exit before touching portable and confirms primary restored',()=>{
 const updater=read('native/desktop/src-tauri/src/portable_updater.rs');
 const helper=updater.slice(updater.indexOf('fn run_helper('),updater.indexOf('pub fn confirm_startup_when_ready('));
 assert(helper.indexOf('while super::session_lifecycle::is_running(old_pid)')>0);
 assert(helper.indexOf('while super::session_lifecycle::is_running(old_pid)')<helper.indexOf('fs::rename(target,&backup)'));
 assert.match(updater,/super::session_is_secondary\(&handle\)\|\|!super::session_restore_ready\(\)/);
 const main=read('native/desktop/src-tauri/src/main.rs');
 assert.match(main,/if file\.try_lock\(\)\.is_ok\(\)\{return Some\(file\);\}/);
 assert.match(main,/refusing startup confirmation/);
 assert.match(main,/archive_update_session/);
});
test('ordinary undo log and stable tab IDs are atomically checkpointed; protected and credential data excluded',()=>{
 const main=read('native/desktop/src-tauri/src/main.rs'),undo=read('native/desktop/src-tauri/src/session_undo.rs');
 assert.match(main,/"runtimeId":tab\.id/);
 assert.match(main,/data\["undoHistory"\]=session_undo::encode_history\(app\)/);
 assert.match(main,/data\["undoAudit"\]=session_undo::encode_audit\(app\)/);
 assert.match(main,/session_undo::decode\(&data\)/);
 assert.match(undo,/!t\.private&&!t\.tor&&t\.secret_id\.is_none\(\)/);
 assert.match(undo,/credential_url\(url\)/);
 assert.doesNotMatch(undo,/"pending_chatgpt"|"secret_id"|"password_vault"/);
 assert.match(undo,/durableSafe/);
 assert.match(undo,/if !entry\.persistable\{continue;\}/);
 assert.match(main,/session_undo::preserve_recovered_tabs/);
});
test('native undo gate always verifies real previous portable before normal release publish',()=>{
 const workflow=read('.github/workflows/native-windows.yml');
 const gate=workflow.indexOf('id: native_session_upgrade'),audio=workflow.indexOf('id: native_amplifier'),publish=workflow.indexOf('Publish verified portable EXE as a GitHub Release');
 assert(audio>0&&gate>audio&&publish>gate);
 const fixture=read('qualification/session-durability/verify.mjs');
 assert.match(fixture,/old updater race did not occur this run/i);
 assert.match(fixture,/Helper replaced EXE before old primary process went away/);
 assert.match(fixture,/Durable close and normal restart/i);
 assert.match(fixture,/Primary undo discarded recovered independent-window tab/);
 assert.match(fixture,/Private fixture URL leaked/);
 assert.match(fixture,/Native forward missing/);
});
