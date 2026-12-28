'use strict';
// Synthetic owner-flow contract. These snapshots are test-only copies of the
// canonical modules: adapter blob 3d140f27c554b4013fe9f4ed43520fe660cdf308,
// intent blob 35a1b9c59416fa57c60b90cfca402c3ae6ae934a.
// No network, real user or live authorization is accessed.
const fs=require('node:fs'),path=require('node:path');
const source=fs.readFileSync(path.join(__dirname,'../ui/somniel-login.js'),'utf8');
const fixtures=p=>fs.readFileSync(path.join(__dirname,'fixtures/somniel-owner-consent',p),'utf8');
const intent=fixtures('shellagram-consent-intent.mjs');
let adapterSource=fixtures('direct-owner-consent-client.mjs');
const data=s=>'data:text/javascript;base64,'+Buffer.from(s).toString('base64');
adapterSource=adapterSource.replace("'./shellagram-consent-intent.mjs'",JSON.stringify(data(intent)));
(async()=>{const actualAdapter=await import(data(adapterSource));

const {test}=require('node:test'), assert=require('node:assert/strict'), vm=require('node:vm'), {webcrypto}=require('node:crypto');
const CALLBACK='https://marcusdhaynes.github.io/Minternet/',PORTAL='https://marcusdhaynes.github.io/Somniel/somniel-login/account/',APP='minternet-pages';
const d64=bytes=>Buffer.from(bytes).toString('base64url');
const storage=()=>{const m=new Map;return {getItem:k=>m.get(k)||null,setItem:(k,v)=>m.set(k,String(v)),removeItem:k=>m.delete(k)}};
const store=()=>({session:storage(),local:storage()});
const launch='L'.repeat(43),returnCode='R'.repeat(43);
async function browser(url,shared,{registered=true,frame=false,already=false,badExchange=false}={}){
 const events=[],view={signedIn:already};const nav=[],native=[],forms=[],imports=[];
 const location={get href(){return url},get pathname(){return new URL(url).pathname},get origin(){return new URL(url).origin},assign:x=>nav.push(x)};
 const history={replaceState(_a,_b,v){url=new URL(v,url).href;events.push('clean')}};
 const buttons=['custom:telegram','google'].map(provider=>({dataset:{providerId:provider},disabled:false,addEventListener(_kind,f){this.click=f}}));
 const box={checked:false,addEventListener(){}}, state={}, status={};
 const root={dataset:{},querySelector:q=>q==='#keepSignedIn'?box:null,querySelectorAll:()=>buttons,replaceChildren(){},append(){}};
 let checkbox=false;
 const cls=class {
  constructor(){this.signedIn=view.signedIn}
  async restore(){this.signedIn=view.signedIn||!!shared.session.getItem('verified-user');}
  async exchangeCode(code,verifier){events.push(['exchange',code,verifier]);if (badExchange)throw Error('failed exchange');assert.equal(code,'synthetic-code');this.signedIn=true;shared.session.setItem('verified-user','1');}
  async getUser(){events.push('user');return this.signedIn?{id:'TEST-USER'}:null;}
  async providers(){return {'custom:telegram':true,'google':true}}
  async authenticatedToken(opts){assert.ok(this.signedIn);events.push(['token',opts]);return 'synthetic-bearer'}
  async request(endpoint,body,token){assert.match(endpoint,/somniel-shellagram-owner-intent$/);assert.equal(token,'synthetic-bearer');assert.equal(body.appId,APP);assert.equal(body.callback,CALLBACK);events.push(['authority',body]);if(body.op==='begin')return {kind:'approval-required',launch};assert.equal(body.code,returnCode);return {kind:'connected'}}
  useStorage(){}
 };
 const panel={VERSION:'TEST',PROVIDERS:buttons.map(b=>({id:b.dataset.providerId,auth:b.dataset.providerId})),mountSomnielLogin(_r,options){checkbox=!!options.shellagramConsent;return checkbox?{shellagramConsent:{takeIntent:(provider,e)=>e.isTrusted===true&&e.checked===true&&provider==='custom:telegram'}}:{}},showSomnielAccount(){},showSomnielSignIn(){},refreshSomnielAccount(){},applyProviderAvailability(){}};
 const modules={ 'panel.mjs':panel,'identity.mjs':{SomnielIdentity:cls,oauthURL(){},SHARED_SESSION_KEY:'shared'},'account-manager.mjs':{async readUsername(){return 'synthetic'}},'shellagram-owner-consent-config.mjs':{qualifiedShellagramOwnerConsent(id,cb){assert.equal(id,APP);assert.equal(cb,CALLBACK);return registered?{callback:CALLBACK,approvalURL:'https://shellagram.somniel.com/sso/owner-from-app/start',officialOwnerApprovalReady:true}:null}},'direct-owner-consent-client.mjs':actualAdapter };
 const document={getElementById:id=>({somnielLoginMount:root,somnielLoginState:state,somnielLoginStatus:status}[id]),createElement:tag=>tag==='form'?{children:[],appendChild(i){this.children.push(i)},submit(){forms.push({action:this.action,method:this.method,children:this.children})}}:{},body:{appendChild(){}}};
 const window={minternet:{async command(...args){native.push(args)}}};window.top=frame?{}:window;
 const ctx={document,window,location,history,URL,URLSearchParams,TextEncoder,crypto:webcrypto,btoa,localStorage:shared.local,sessionStorage:shared.session,setTimeout:()=>1,__import:async u=>{const k=new URL(u).pathname.split('/').at(-1);imports.push(k);assert.ok(modules[k],k);return modules[k]}};
 vm.runInNewContext(source.replace(/\bimport\(/g,'__import('),ctx);
 await window.minternetSomnielLogin.render();
 return {events,nav,native,forms,imports,buttons,checkbox,status,click:async(provider,checked=true,isTrusted=true)=>buttons.find(b=>b.dataset.providerId===provider).click({type:'click',checked,isTrusted})};
}
async function start(provider='custom:telegram',checked=true,isTrusted=true,options={}){
 const s=store(),b=await browser(CALLBACK,s,options);await b.click(provider,checked,isTrusted);assert.equal(b.nav.length,1);
 const target=new URL(b.nav[0]),params=new URLSearchParams(target.hash.slice(1)),pending=JSON.parse(s.session.getItem('minternet.oauth.pending.v1'));
 assert.equal(target.origin+target.pathname,PORTAL);assert.equal(params.get('provider'),provider);assert.equal(params.get('nonce'),pending.nonce);
 assert.equal(params.get('challenge'),d64(await webcrypto.subtle.digest('SHA-256',Buffer.from(pending.verifier))));
 return {s,b,params,pending};
}
const returned=p=>CALLBACK+'?minternet_oauth='+p.nonce+'&code=synthetic-code';
test('checked Telegram uses original actual PKCE, then one-use HTTPS authority and exact app rebound',async()=>{
 const {s,b,params,pending}=await start();assert.equal(b.checkbox,true);assert.equal(params.get('owner_consent'),'1');assert.equal(b.forms.length,0);
 const cb=await browser(returned(pending),s);
 const names=cb.events.map(x=>Array.isArray(x)?x[0]:x);
 assert.ok(names.indexOf('exchange')<names.indexOf('authority'));assert.equal(cb.forms.length,1);
 assert.equal(cb.forms[0].action,'https://shellagram.somniel.com/sso/owner-from-app/start');assert.equal(cb.forms[0].method,'POST');
 assert.equal(cb.forms[0].children[0].name,'launch');assert.equal(cb.forms[0].children[0].value,launch);
 const begin=cb.events.find(e=>Array.isArray(e)&&e[0]==='authority')[1];
 const finish=await browser(CALLBACK+'?shellagram_result='+returnCode+'&shellagram_state='+begin.state,s);
 const binding=finish.events.find(e=>Array.isArray(e)&&e[0]==='authority')[1]; assert.equal(binding.op,'finish');assert.equal(binding.state,begin.state);
 const replay=await browser(CALLBACK+'?shellagram_result='+returnCode+'&shellagram_state='+begin.state,s);assert.equal(replay.events.filter(e=>Array.isArray(e)&&e[0]==='authority').length,0);
});
for(const [provider,checked,trusted] of [['custom:telegram',false,true],['google',true,true],['custom:telegram',true,false]]){
 test('normal identity login without owner grant: '+[provider,checked,trusted].join('/'),async()=>{
 const {s,params,pending}=await start(provider,checked,trusted);assert.equal(params.has('owner_consent'),false);const cb=await browser(returned(pending),s);assert.equal(cb.forms.length,0);assert.ok(cb.events.some(e=>Array.isArray(e)&&e[0]==='exchange'));assert.ok(!cb.events.some(e=>Array.isArray(e)&&e[0]==='authority'));
 });
}
test('rejected PKCE and tampered nonce do not start owner consent',async()=>{
 for(const mode of ['badExchange','badNonce']){const {s,pending}=await start();const cb=await browser(returned(mode==='badNonce'?{nonce:'wrong'}:pending),s,{badExchange:mode==='badExchange'});assert.equal(cb.forms.length,0);assert.ok(!cb.events.some(e=>Array.isArray(e)&&e[0]==='authority'))}
});
test('unregistered preview, framed preview, and Windows chrome get no checkbox; existing native delegation remains',async()=>{
 for (const [url,opts] of [[CALLBACK,{registered:false}],[CALLBACK,{frame:true}],['https://marcusdhaynes.github.io/Other/',{}],['http://tauri.localhost/',{}]]){
 const b=await browser(url,store(),opts); assert.equal(b.checkbox,false); await b.click('custom:telegram',true);
 if(url==='http://tauri.localhost/'){assert.deepEqual(b.native,[['new-url',PORTAL]]);assert.equal(b.nav.length,0);assert.equal(b.imports.includes('direct-owner-consent-client.mjs'),false);}
 }
});
test('wrong rebound path/state cannot obtain authority finish',async()=>{
 for(const mode of ['wrong-path','wrong-state']){const {s,pending}=await start();const cb=await browser(returned(pending),s);const begin=cb.events.find(e=>Array.isArray(e)&&e[0]==='authority')[1];const result=await browser((mode==='wrong-path'?'https://marcusdhaynes.github.io/Other/':CALLBACK)+'?shellagram_result='+returnCode+'&shellagram_state='+(mode==='wrong-state'?'Z'.repeat(43):begin.state),s);assert.ok(!result.events.some(e=>Array.isArray(e)&&e[0]==='authority'))}
});

})().catch(e=>{console.error(e);process.exitCode=1});
