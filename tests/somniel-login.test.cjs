'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
const login=read('ui/somniel-login.js');
const html=read('ui/index.html');
const sections=read('ui/settings-sections.js');
const tauri=JSON.parse(read('native/desktop/src-tauri/tauri.conf.json'));

test('Somniel Login loads the canonical hosted modules live, always latest',()=>{
  assert.match(login,/https:\/\/marcusdhaynes\.github\.io\/Somniel\/somniel-login\/v1\/panel\.mjs/);
  assert.match(login,/https:\/\/marcusdhaynes\.github\.io\/Somniel\/somniel-login\/v1\/identity\.mjs/);
  assert.match(login,/https:\/\/marcusdhaynes\.github\.io\/Somniel\/somniel-login\/v1\/account-manager\.mjs/);
  assert.match(login,/\?load='\+Date\.now\(\)/);
  assert.doesNotMatch(login,/panel\.mjs\?v=/);
  assert.match(login,/mountSomnielLogin\(root,\{appName:'your Minternet workspace',compact:true,inlineAccount:true\}\)/);
  assert.match(login,/applyProviderAvailability/);
  assert.match(login,/showSomnielAccount/);
});

test('Somniel Login is in Settings Accounts & Sync and browsing stays ungated',()=>{
  assert.match(html,/id="somnielSettings"/);
  assert.match(html,/id="somnielLoginMount"/);
  assert.match(html,/<script src="\.\/somniel-login\.js" defer><\/script>/);
  assert.match(sections,/move\(accounts,'somnielSettings'\);\s*\n\s*move\(accounts,'googleSettings'\);/);
  assert.match(login,/Minternet keeps working as before/);
});

test('CSP permits exactly the canonical Somniel Login origin and panel styles',()=>{
  assert.match(html,/script-src 'self' https:\/\/marcusdhaynes\.github\.io;/);
  assert.match(html,/style-src 'self' 'unsafe-inline';/);
  assert.match(tauri.app.security.csp,/script-src 'self' https:\/\/marcusdhaynes\.github\.io;/);
  assert.match(tauri.app.security.csp,/style-src 'self' 'unsafe-inline';/);
  assert.match(tauri.app.security.csp,/frame-src 'none'/);
});

test('OAuth returns through the portal relay; native chrome never navigates away',()=>{
  assert.match(login,/minternet_oauth/);
  assert.match(login,/https:\/\/marcusdhaynes\.github\.io\/Somniel\/somniel-login\/account\//);
  assert.match(login,/command\('new-url',CALLBACK\)/);
  assert.match(login,/exchangeCode\(code,pending\.verifier\)/);
});


test('owner consent is strictly hosted and opt-in, without modifying native auth or CSP',()=>{
  assert.match(login,/const OWNER_CALLBACK='https:\/\/marcusdhaynes\.github\.io\/Minternet\/'/);
  assert.match(login,/location.origin\+location.pathname===OWNER_CALLBACK&&window.top===window/);
  assert.match(login,/if\(!ownerHere\(\)\)return Promise.resolve\(null\)/);
  assert.match(login,/takeIntent\(provider,event\)===true/);
  assert.match(login,/capture\(\{requested,provider,challenge\}\)===true/);
  assert.match(login,/if\(captured&&provider==='custom:telegram'\)params.set\('owner_consent','1'\)/);
  assert.ok(login.indexOf('await account.exchangeCode(code,pending.verifier)')<login.indexOf('await owner.afterPkce'));
  assert.match(login,/await owner\?\.completeOwnerReturn\(incoming\)/);
  assert.match(login,/if\(!config\)return null/);
  assert.match(html,/form-action 'none'/);
  assert.match(read('.github/workflows/pages.yml'),/form-action https:\/\/shellagram\.somniel\.com\/sso\/owner-from-app\/start/);
});
