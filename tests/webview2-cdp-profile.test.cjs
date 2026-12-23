'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const http=require('node:http');
const {pathToFileURL}=require('node:url');
const load=()=>import(pathToFileURL(path.join(__dirname,'webview2-cdp-profile.mjs')).href);
test('WebView2 CI discovery keeps default and extension environment endpoints separate',async()=>{
 const {profileEndpoint}=await load();
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'webview2-profiles-test-'));
 try{
  const ext=path.join(root,'extension-sites');fs.mkdirSync(path.join(ext,'EBWebView'),{recursive:true});
  fs.writeFileSync(path.join(root,'DevToolsActivePort'),'19226\r\n/devtools/browser/fixture');
  fs.writeFileSync(path.join(ext,'EBWebView','DevToolsActivePort'),'19227\n/devtools/browser/other');
  assert.equal(profileEndpoint(root),'http://127.0.0.1:19226');
  assert.equal(profileEndpoint(ext),'http://127.0.0.1:19227');
  fs.writeFileSync(path.join(ext,'EBWebView','DevToolsActivePort'),'https://example.test');
  assert.equal(profileEndpoint(ext),null);
  fs.writeFileSync(path.join(ext,'EBWebView','DevToolsActivePort'),'65536');
  assert.equal(profileEndpoint(ext),null);
 }finally{fs.rmSync(root,{recursive:true,force:true});}
});
test('WebView2 endpoint discovery confirms loopback json/version and matching socket port',async()=>{
 const {waitForProfileEndpoint}=await load();
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'webview2-cdp-test-'));
 const server=http.createServer((req,res)=>{
  if(req.url!=='/json/version'){res.writeHead(404);res.end();return;}
  res.writeHead(200,{'Content-Type':'application/json'});
  res.end(JSON.stringify({webSocketDebuggerUrl:'ws://127.0.0.1:'+server.address().port+'/devtools/browser/fixture'}));
 });
 try{
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const port=server.address().port;
  fs.writeFileSync(path.join(root,'DevToolsActivePort'),String(port)+'\n/devtools/browser/fixture');
  assert.equal(await waitForProfileEndpoint(root,{timeout:2000}),'http://127.0.0.1:'+port);
 }finally{await new Promise(resolve=>server.close(resolve));fs.rmSync(root,{recursive:true,force:true});}
});
test('native CI keeps real HEVC and Watch Together acceptance; no global user data override or profile merging',()=>{
 const read=p=>fs.readFileSync(path.join(__dirname,'..',p),'utf8');
 const workflow=read('.github/workflows/native-windows.yml'),watch=read('tests/webview2-marmalade-watch.mjs');
 assert.doesNotMatch(workflow,/\$env:WEBVIEW2_USER_DATA_FOLDER\s*=/);
 assert.match(workflow,/RUNNER_ENVIRONMENT -ne 'github-hosted'/);
 assert.match(workflow,/\$codecProfile = Join-Path \$env:LOCALAPPDATA 'app.minternet.browser'/);
 assert.match(workflow,/\bMove-Item -LiteralPath \$codecProfile -Destination \$profileBackup/);
 assert.match(workflow,/\bMove-Item -LiteralPath \$profileBackup -Destination \$codecProfile/);
 assert.match(workflow,/--remote-debugging-port=0 --remote-debugging-address=127\.0\.0\.1/);
 assert.match(watch,/waitForProfileEndpoint\(join\(process\.env\.MINTERNET_CODEC_PROFILE_ROOT,'extension-sites'\)\)/);
 assert.match(watch,/assert.notEqual\(roomCdp,process.env.MINTERNET_CODEC_CDP/);
 assert.match(watch,/roomBrowser=await chromium.connectOverCDP/);
 assert.match(watch,/selection-ready'&&e.protocol===2/);
 assert.match(watch,/assert\(report.changed>100/);
 assert.match(watch,/assert.equal\(report.audio,1\)/);
 assert.match(watch,/assert.equal\(state.rooms,1\)/);
 assert.match(watch,/internetStopMirror/);
 assert.match(workflow,/node tests\/webview2-marmalade-codec\.mjs/);
});
