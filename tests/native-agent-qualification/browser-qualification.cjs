'use strict';
const assert=require('node:assert/strict');
const {AgentSession}=require('../../src/core/agent-session.cjs');
const {AgentCdpAdapter}=require('../../src/core/agent-cdp-adapter.cjs');
const {chromium}=require(process.env.MINTERNET_PLAYWRIGHT_MODULE||'playwright');
const http=require('node:http');
(async()=>{
 const server=http.createServer((req,res)=>{res.writeHead(200,{'Content-Type':'text/html'});res.end('<h1>Agent proof</h1><label for="ordinary">Ordinary input</label><input id="ordinary"><label for="secret">Password</label><input id="secret" type="password" value="synthetic-secret"><button id="apply" onclick="document.querySelector(\'#out\').textContent=document.querySelector(\'#ordinary\').value+\':\'+event.isTrusted">Apply</button><div id="out">waiting</div><div style="height:2000px">Long page</div>');});
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 let browser;
 try{
  browser=await chromium.launch({...(process.env.MINTERNET_CHROMIUM?{executablePath:process.env.MINTERNET_CHROMIUM}:{}),headless:true});
  const page=await browser.newPage(),other=await browser.newPage();
  const url='http://127.0.0.1:'+server.address().port;
  await page.goto(url);await other.goto(url);
  // Secure origin metadata is synthetic for this local fixture. In actual
  // native integration the host derives it directly from WebView2, never
  // from the agent or this proof harness.
  let target={id:'fixture-a',controller:'view-a',generation:1,origin:'https://synthetic.example',mode:'normal'};
  const cdp=await page.context().newCDPSession(page);
  const adapter=new AgentCdpAdapter({currentTarget:async()=>({...target}),callForTarget:async(t,m,p)=>{
    assert.deepEqual(t,target);return cdp.send(m,p);
  }});
  const gate=new AgentSession(adapter),id=gate.grant(target,'interact');
  let inspection=await gate.execute(id,{op:'inspect'});
  assert(!JSON.stringify(inspection).includes('synthetic-secret'));assert(!inspection.elements.some(x=>x.name==='Password'));
  const input=inspection.elements.find(x=>x.name==='Ordinary input');
  assert(input);
  const typing={op:'type',element:input.id,text:'agent proof'};
  await gate.execute(id,typing,gate.approve(id,target,typing));
  assert.equal(await page.locator('#ordinary').inputValue(),'agent proof');
  inspection=await gate.execute(id,{op:'inspect'});
  const button=inspection.elements.find(x=>x.name==='Apply');
  assert(button);
  const click={op:'click',element:button.id};
  await gate.execute(id,click,gate.approve(id,target,click));
  assert.equal(await page.locator('#out').textContent(),'agent proof:true');
  assert.equal(await other.locator('#out').textContent(),'waiting');
  await gate.execute(id,{op:'scroll',deltaY:500});
  await page.waitForFunction(()=>scrollY>0);
  target={...target,generation:2};
  await assert.rejects(gate.execute(id,{op:'inspect'}),/sharing ended/);
  console.log('PASS: live Chromium semantic inspection, secret omission, trusted text and click, independent target, scroll, navigation revocation.');
 }finally{if(browser)await browser.close();server.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
