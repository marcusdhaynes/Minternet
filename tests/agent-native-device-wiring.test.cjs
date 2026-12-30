'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
test('device client only uses build-pinned HTTPS origin and fixed outbound API paths',()=>{
 const s=read('native/desktop/src-tauri/src/agent_device.rs');
 assert.match(s,/option_env!\("MINTERNET_AGENT_RELAY_ORIGIN"\)/);
 assert.match(s,/parsed\.scheme\(\)!="https"/);
 assert.match(s,/\.redirects\(0\)/);
 assert.match(s,/start\.device_key\.filter/);assert.match(s,/device_secrets::write\("agent-relay"/);assert.match(s,/saved.origin!=origin/);
 assert.match(s,/agent_control::validate_session/);
 assert.match(s,/agent_control::revoke\(app\)/);
 assert.doesNotMatch(s,/TcpListener|Runtime\.evaluate|Command::new|std::fs::write/);
});
test('device lifecycle and owner approval are trusted chrome and lab-only',()=>{
 const rust=read('native/desktop/src-tauri/src/main.rs'),ui=read('ui/agent-access-ui.js'),protocol=read('native/desktop/src-tauri/src/agent_device_protocol.rs');
 assert.match(rust,/cfg\(all\(windows,feature="lightweight-agent-lab"\)\)/);
 assert.match(rust,/Device commands belong to trusted local chrome/);
 assert.match(ui,/window\.__minternetAgentLab!==true/);
 assert.match(ui,/if\(!e\.isTrusted/);
 assert.match(ui,/agent-device-decide/);
 assert.match(protocol,/Kind::Execute=>[^\n]+Operation::Inspect\{\}\|Operation::Scroll/);
 assert.match(protocol,/nonce!=self\.local_nonce/);
 assert.doesNotMatch(ui,/innerHTML|localStorage|sessionStorage|fetch\(/);
});
test('paired native actions are denied while local overlay or fullscreen is present',()=>{
 const rust=read('native/desktop/src-tauri/src/main.rs'),control=read('native/desktop/src-tauri/src/agent_control.rs');
 assert.match(rust,/fn agent_pointer_clear[\s\S]{0,180}!s\.any_overlay_open\(\)/);
 assert.match(control,/!crate::agent_pointer_clear\(&app2\)/);
});
