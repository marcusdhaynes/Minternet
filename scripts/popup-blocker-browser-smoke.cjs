// Run deliberately against a fresh local Chromium test profile. Native Windows
// authorization and popup creation are separately qualified by native-windows CI.
'use strict';
const {chromium}=require('playwright'),fs=require('node:fs'),path=require('node:path'),http=require('node:http'),assert=require('node:assert/strict');
const blocker=fs.readFileSync(path.join(__dirname,'../ui/site-popup-blocker.js'),'utf8').replace('__MINTERNET_POPUP_NONCE__','a'.repeat(64));
const html=`<!doctype html><meta charset="utf-8"><title>Synthetic popup test</title>
<style>#surface {position:relative;width:320px;height:180px}video{width:320px;height:180px}#trap{position:absolute;inset:0;opacity:0;z-index:2}
#visible{position:absolute;right:0;top:0;opacity:1;background:white;z-index:3}</style>
<div id="surface"><video id="film" muted controls></video>
<a id="trap" href="https://unrelated.invalid/" target="_blank"></a>
<a id="visible" href="https://consent.invalid/" target="_blank" aria-label="Consent">Consent</a></div>
<button id="play">Play video</button><button id="login">Sign in</button>
<a id="link" href="https://expected.invalid/article" target="_blank">Read article</a>
<div style="opacity:0"><a id="hiddenLink" href="https://hidden.invalid/" target="_blank">Read hidden article</a></div>
<div style="opacity:.1"><div style="opacity:.2"><button id="hiddenAuth">Sign in</button></div></div>
<script>
const canvas=document.createElement('canvas'); canvas.width=320;canvas.height=180;
const ctx=canvas.getContext('2d');let n=0;function draw(){ctx.fillStyle='navy';ctx.fillRect(0,0,320,180);
ctx.fillStyle='white';ctx.fillRect(n++%300,20,20,20);requestAnimationFrame(draw);}draw();
film.srcObject=canvas.captureStream(20);
play.addEventListener('click',()=>{window.open('https://unrelated.invalid/media','_blank');film.play();});
login.addEventListener('click',()=>window.open('about:blank','auth'));
link.addEventListener('click',event=>{event.preventDefault();window.open(link.href,'_blank');});
hiddenLink.addEventListener('click',event=>{event.preventDefault();window.open(hiddenLink.href,'_blank');});
hiddenAuth.addEventListener('click',()=>window.open('about:blank','auth'));
setTimeout(()=>window.open('https://unrelated.invalid/timer','_blank'),250);
</script>`;
(async()=>{
  const server=http.createServer((_req,res)=>{res.setHeader('content-type','text/html');res.end(html);});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  let browser;
  try{
    browser=await chromium.launch({headless:true,executablePath:process.env.MINTERNET_TEST_CHROMIUM||'/usr/bin/chromium'});
    const context=await browser.newContext();
    const page=await context.newPage();
    await page.addInitScript({content:`
      window.testMessages=[];window.testOpens=[];window.testObserverCount=0;window.testActiveObservers=0;
      const Observ=window.MutationObserver;window.MutationObserver=class extends Observ{
        constructor(fn){super(fn);this.on=false;}
        observe(...args){const filter=args[1]?.attributeFilter;
          if(!this.on&&filter?.includes('aria-controls')&&filter?.includes('target')){
            this.on=true;window.testObserverCount++;window.testActiveObservers++;
          }return super.observe(...args);}
        disconnect(){if(this.on){this.on=false;window.testActiveObservers--;}return super.disconnect();}
      };
      window.chrome=window.chrome||{};window.chrome.webview={postMessage:data=>{if(typeof data!=='string')throw Error('Wry requires string');if(!data.startsWith('minternet-popup-intent-v1:'))throw Error('missing dedicated prefix');window.testMessages.push(JSON.parse(data.slice('minternet-popup-intent-v1:'.length)));}};
      window.open=(...args)=>{window.testOpens.push(args);return null;};
    `+blocker});
    await page.goto('http://127.0.0.1:'+server.address().port);
    // Start with no media and exercise a burst of ordinary editor mutations.
    await page.evaluate(()=>{window.detachedFilm=film;film.remove();window.__minternetPopupOverlayGuard(true);
      for(let i=0;i<100;i++){const p=document.createElement('p');p.textContent='editor';document.body.append(p);p.remove();}
    });
    await page.waitForTimeout(400);
    assert.equal(await page.evaluate(()=>testObserverCount),0,'ordinary no-video page must have no observer');
    await page.evaluate(()=>surface.prepend(detachedFilm));
    await page.waitForFunction(()=>testOpens.some(a=>a[0]==='https://unrelated.invalid/timer'));
    assert.equal(await page.evaluate(()=>testMessages.length),0);
    // A real Playwright pointer click is issued to a document control, not a
    // synthesized DOM MouseEvent or script calling the play handler directly.
    await page.locator('#play').click();
    await page.waitForFunction(()=>!film.paused&&film.currentTime>0.1);
    await page.waitForFunction(()=>getComputedStyle(trap).pointerEvents==='none');
    assert.equal(await page.evaluate(()=>testActiveObservers),1,'only one live observer for playable media');
    assert.equal(await page.evaluate(()=>testMessages.length),0);
    assert.equal(await page.evaluate(()=>document.elementFromPoint(150,80)===film),true);
    assert.equal(await page.locator('#visible').evaluate(a=>getComputedStyle(a).pointerEvents),'auto');
    await page.evaluate(()=>window.__minternetPopupOverlayGuard(false));
    assert.equal(await page.evaluate(()=>testActiveObservers),0);
    assert.equal(await page.locator('#trap').evaluate(a=>getComputedStyle(a).pointerEvents),'auto');
    await page.evaluate(()=>window.__minternetPopupOverlayGuard(true));
    await page.waitForFunction(()=>getComputedStyle(trap).pointerEvents==='none');
    // A visually hidden control can still receive trusted pointer input;
    // the browser must not authorize a popup on its behalf. Do not alter
    // the hidden control or input dispatch itself.
    const beforeHidden=await page.evaluate(()=>testOpens.length);
    await page.locator('#hiddenLink').click();
    await page.locator('#hiddenAuth').click();
    assert.equal(await page.evaluate(()=>testMessages.length),0);
    assert.equal(await page.evaluate(()=>testOpens.length),beforeHidden+2,'site handlers still receive their clicks');
    assert.equal(await page.locator('#hiddenLink').evaluate(a=>getComputedStyle(a.parentElement).opacity),'0');
    await page.locator('#login').click();
    await page.locator('#link').click();
    const report=await page.evaluate(()=>({messages:testMessages.map(m=>({kind:m.k,target:m.t})),opens:testOpens.map(a=>a[0]),
      playable:!film.paused&&film.currentTime>0,visibleConsent:getComputedStyle(visible).pointerEvents}));
    assert.deepEqual(report.messages,[{kind:'auth',target:'about:blank'},{kind:'link',target:'https://expected.invalid/article'}]);
    assert.equal(report.playable,true);assert.equal(report.visibleConsent,'auto');
    await page.evaluate(()=>film.remove());
    await page.waitForFunction(()=>testActiveObservers===0);
    assert.equal(await page.locator('#trap').evaluate(a=>getComputedStyle(a).pointerEvents),'auto','last video removal restores style and disconnects');
    console.log(JSON.stringify({pass:true,...report}));
  }finally{await browser?.close();await new Promise(resolve=>server.close(resolve));}
})().catch(e=>{console.error(e);process.exitCode=1;});
