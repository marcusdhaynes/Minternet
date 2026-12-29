'use strict';
// Fresh browser profile and fictional visits only; no live sites or user state.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),http=require('node:http');
const root=path.join(__dirname,'../ui');
const server=http.createServer((req,res)=>{
  const p=path.resolve(root,'.'+new URL(req.url,'http://localhost').pathname.replace(/^\/$/,'/index.html'));
  if(!p.startsWith(root+path.sep)){res.writeHead(403).end();return;}
  try{res.writeHead(200,{'Content-Type':({'.html':'text/html','.js':'application/javascript','.css':'text/css','.png':'image/png','.svg':'image/svg+xml','.mjs':'application/javascript'}[path.extname(p)]||'application/octet-stream')});res.end(fs.readFileSync(p));}
  catch{res.writeHead(404).end();}
});
(async()=>{
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 const base='http://127.0.0.1:'+server.address().port;
 const browser=await chromium.launch({headless:true,...(process.env.MINTERNET_TEST_CHROMIUM?{executablePath:process.env.MINTERNET_TEST_CHROMIUM}:{}),args:['--no-sandbox']});
 try{
  const page=await browser.newPage({viewport:{width:1200,height:850}});
  await page.route('**/*',route=>route.request().url().startsWith(base)?route.continue():route.abort());
  await page.addInitScript(()=>{
    const tab={id:1,title:'Example',url:'https://example.test/example-long-address',canBack:false,canForward:false};
    const state={tabs:[tab],activeId:1,extensionsCount:0};
    window.__historyProofCommands=[];
    window.__TAURI__={event:{listen:async()=>()=>{}},core:{invoke:async(n,a)=>{
      if(n==='browser_snapshot')return state;
      if(n!=='browser_action')return {ok:true};
      if(a.name==='history-search')return [{url:tab.url,title:'Example test'}];
      if(a.name==='address-suggestions-overlay'||a.name==='chrome-overlay')window.__historyProofCommands.push([a.name,a.value]);
      return {ok:true,viewportHeight:850};
    }}};
  });
  await page.goto(base,{waitUntil:'domcontentloaded'});
  const address=page.locator('#address');
  await page.waitForFunction(()=>document.querySelector('#address')?.value==='https://example.test/example-long-address');
  await page.evaluate(()=>{document.body.tabIndex=-1;document.body.focus();});
  const r=await address.boundingBox();await page.mouse.click(r.x+Math.min(50,r.width/3),r.y+r.height/2);
  assert(await address.evaluate(e=>e.selectionStart===0&&e.selectionEnd===e.value.length),'actual physical click selected whole committed address');
  await page.keyboard.type('example');
  assert.equal(await address.inputValue(),'example','whole address replaced on typing');
  const popup=page.locator('#addressSuggestions');
  await popup.waitFor({state:'visible'});
  const bounds=await popup.boundingBox();
  const saved=await page.evaluate(()=>window.__historyProofCommands.filter(a=>a[0]==='address-suggestions-overlay').at(-1));
  assert(saved[1]>=bounds.y+bounds.height&&saved[1]<450,'overlay request must end at dropdown bottom, not entire page '+JSON.stringify({bounds,saved}));
  await page.mouse.move(bounds.x+bounds.width/2,bounds.y+bounds.height/2);
  await page.evaluate(()=>{document.activeElement.blur();window.dispatchEvent(new Event('blur'));});
  await page.waitForTimeout(6050);
  assert(await popup.isVisible(),'still visible under pointer through native-style window blur');
  await page.evaluate(()=>document.getElementById('address').focus());
  assert(await popup.isVisible(),'refocus does not dismiss history');
  await page.mouse.move(30,750);await page.waitForTimeout(4500);
  assert(await popup.isVisible(),'still visible before five seconds off');
  await page.mouse.move(bounds.x+bounds.width/2,bounds.y+bounds.height/2);
  await page.waitForTimeout(1050);
  assert(await popup.isVisible(),'reentry cancels old timeout');
  await page.mouse.move(30,750);
  await page.waitForTimeout(4900);
  assert(await popup.isVisible(),'full restarted outside delay');
  await popup.waitFor({state:'detached',timeout:800});
  const tail=await page.evaluate(()=>window.__historyProofCommands.filter(a=>a[0]==='address-suggestions-overlay').at(-1));
  assert.equal(tail[1],0);
  console.log('PASS real Edge pointer click selected URL and replacement typing; hover survives window blur/refocus >6s; reentry cancels; 5s fade; exact bounded native overlay request '+saved[1]+'px and release.');
 }finally{await browser.close();server.close();}
})().catch(e=>{console.error(e);server.close();process.exitCode=1;});
