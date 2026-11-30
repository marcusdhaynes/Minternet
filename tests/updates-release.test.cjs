'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname,'../ui/updates.js'),'utf8');

function harness(respond,installedVersion='0.3.0') {
  const memory=new Map();
  let requests=0;
  const window={
    __TAURI__:{},
    minternet:{command:async name=>name==='app-version'?{version:installedVersion}:{message:'unsupported'}},
    open:()=>{throw Error('update may not auto-open during a check');}
  };
  const context={
    window,
    document:{readyState:'loading',addEventListener:()=>{},getElementById:()=>null},
    localStorage:{getItem:key=>memory.get(key)||null,setItem:(key,v)=>memory.set(key,v)},
    fetch:async(url,opts)=>{requests++;return respond(url,opts,requests);},
    setTimeout,clearTimeout,AbortController,Promise,console
  };
  vm.runInNewContext(source,context,{filename:'updates.js'});
  return {updates:window.MuseUpdates,get requests(){return requests;}};
}
// Legacy positive fixtures used placeholder URLs and omitted asset sizes.
// Supply realistic publication metadata for those explicitly synthetic fixtures.
function publicationFixture(r){
  if(!r||r.draft||r.prerelease||!Array.isArray(r.assets))return r;
  const exe=r.assets.find(a=>a.name==='Minternet-Windows-Portable-'+r.tag_name+'.exe');
  if(!exe||exe.size!==undefined)return r;
  const prefix='https://github.com/marcusdhaynes/Minternet/releases/download/'+r.tag_name+'/';
  return {...r,assets:[{...exe,size:30000000,browser_download_url:prefix+exe.name},
    {name:'SHA256SUMS.txt',size:126,browser_download_url:prefix+'SHA256SUMS.txt'}]};
}
function response(status,data) {
  return {ok:status>=200&&status<300,status,json:async()=>Array.isArray(data)?data.map(publicationFixture):publicationFixture(data)};
}
test('update version uses installed native package, not stale web v0.1.0',async()=>{
  const h=harness(()=>response(200,{tag_name:'v0.3.0-build.9-g123abc',assets:[
    {name:'Minternet-Windows-Portable-v0.3.0-build.9-g123abc.exe',browser_download_url:'https://github.com/example.exe'}
  ],html_url:'https://github.com/example',body:'Windows build'}));
  const found=await h.updates.checkForUpdate();
  assert.equal(h.updates.CURRENT_VERSION,'0.3.0');
  assert.equal(found.version,'0.3.0-build.9-g123abc');
  assert.equal(h.updates.lastStatus.kind,'verified');
});
test('missing latest AND empty releases yields unpublished, not up to date',async()=>{
  const h=harness(url=>url.includes('/latest')?response(404,null):response(200,[]));
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'unpublished');
});
test('API outage shows recoverable error rather than falsely saying up to date',async()=>{
  const h=harness(()=>response(503,{message:'unavailable'}));
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'offline');
  assert.ok(h.updates.lastStatus.message.includes('503'));
  assert.equal(h.requests,4);
});
test('release without Windows EXE is not offered as Windows update',async()=>{
  const r={tag_name:'v9.0.0',assets:[{name:'checksums.txt'}],html_url:'https://github.com/example'};
  const h=harness(url=>url.includes('/latest')?response(200,r):response(200,[r]));
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'unpublished');
});

test('published Windows releases alone are installable, but newer source is reported pending',async()=>{
  const h=harness(url=>{
    if(url.includes('/branches/main'))
      return response(200,{commit:{sha:'aabbccdd'+'1'.repeat(32)}});
    return response(200,{
      tag_name:'v0.3.0-build.1099-g5dd3cee3',
      assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1099-g5dd3cee3.exe',
        browser_download_url:'https://github.com/example.exe'}]
    });
  });
  const found=await h.updates.checkForUpdate();
  assert.ok(found);
  assert.equal(h.updates.lastStatus.kind,'verified');
  assert.equal(h.requests,2);
});

test('installed newest verified release labels newer main source pending, not installable',async()=>{
  const h=harness(url=>{
    if(url.includes('/branches/main'))
      return response(200,{commit:{sha:'aabbccdd'+'1'.repeat(32)}});
    const release={tag_name:'v0.3.0',
      assets:[{name:'Minternet-Windows-Portable-v0.3.0.exe',
        browser_download_url:'https://github.com/example.exe'}]};
    return response(200,url.includes('/latest')?release:[release]);
  });
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'verification-unknown');
  assert.match(h.updates.lastStatus.message,/Latest installable release/);
  assert.equal(h.requests,2);
});

test('matching installed published build and differing source SHA is pending, never installable',async()=>{
  const windowVersion='0.3.0-build.1099-g5dd3cee3';
  const h=harness(url=>{
    if(url.includes('/branches/main'))
      return response(200,{commit:{sha:'48f82b2dd35020e5c4443fb8d3ba764e0a0e59e5'}});
    const release={tag_name:'v0.3.0-build.1099-g5dd3cee3',
      assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1099-g5dd3cee3.exe',
      browser_download_url:'https://github.com/example.exe'}]};
    return response(200,url.includes('/latest')?release:[release]);
  },windowVersion);
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'pending');
  assert.match(h.updates.lastStatus.message,/pending its verified Windows release/);
  assert.equal(h.requests,3);
});

test('newer published release remains installable independently of later source changes',async()=>{
  const h=harness(url=>{
    if(url.includes('/compare/'))throw Error('Unreleased code was queried');
    return response(200,{
      tag_name:'v0.3.0-build.1200-gaabbccdd',
      assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1200-gaabbccdd.exe',
        browser_download_url:'https://github.com/example.exe'}]
    });
  });
  const release=await h.updates.checkForUpdate();
  assert.equal(release.version,'0.3.0-build.1200-gaabbccdd');
  assert.equal(h.updates.lastStatus.kind,'verified');
  assert.match(h.updates.lastStatus.message,/New verified Minternet update available/);
  assert.equal(h.requests,2);
});

test('release metadata API failures do not produce false up-to-date messages',async()=>{
  const h=harness(()=>response(403,{message:'rate limit'}));
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'offline');
  assert.doesNotMatch(h.updates.lastStatus.message,/Up to date/);
});

test('newer stable release wins if releases/latest still points to an older build',async()=>{
  const old={tag_name:'v0.3.0-build.949-g8e7f4c99',
    assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.949-g8e7f4c99.exe'}]};
  const newer={tag_name:'v0.3.0-build.1200-gaabbccdd',
    assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1200-gaabbccdd.exe'}]};
  const h=harness(url=>response(200,url.includes('/latest')?old:[newer,old]));
  const found=await h.updates.checkForUpdate();
  assert.equal(found.version,'0.3.0-build.1200-gaabbccdd');
  assert.equal(h.requests,2);
});

test('older out-of-order stable publications do not override the newer version',async()=>{
  const versions=['v0.3.0-build.102-g12345678','v0.3.0-build.104-gabcdefab',
    'v0.3.0-build.103-g12345678'];
  const releases=versions.map(tag_name=>({tag_name,
    assets:[{name:'Minternet-Windows-Portable-'+tag_name+'.exe'}]}));
  const h=harness(url=>response(200,url.includes('/latest')?releases[2]:releases));
  const result=await h.updates.checkForUpdate();
  assert.equal(result.version,'0.3.0-build.104-gabcdefab');
});

test('draft-filled release page cannot hide a newer verified Windows build on next page',async()=>{
  const drafts=Array.from({length:100},(_,i)=>({
    tag_name:'minternet-build-'+i,draft:true,prerelease:true,assets:[]
  }));
  const previous={tag_name:'v0.3.0-build.1099-g5dd3cee3',
    assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1099-g5dd3cee3.exe',
      browser_download_url:'https://github.com/prev.exe'}]};
  const current={tag_name:'v0.3.0-build.1201-gaabbccdd',
    assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1201-gaabbccdd.exe',
      browser_download_url:'https://github.com/current.exe'}]};
  const h=harness(url=>{
    if(url.endsWith('/releases/latest'))return response(200,previous);
    if(/[?&]page=1(?:&|$)/.test(url))return response(200,drafts);
    if(/[?&]page=2(?:&|$)/.test(url))return response(200,[current,previous]);
    throw Error('Unexpected page: '+url);
  },'0.3.0-build.1099-g5dd3cee3');
  const found=await h.updates.checkForUpdate();
  assert.equal(found.version,'0.3.0-build.1201-gaabbccdd');
  assert.equal(h.updates.lastStatus.kind,'verified');
  assert.equal(h.requests,3);
});

test('matching source and published release reports verified current instead of pending',async()=>{
  const release={tag_name:'v0.3.0-build.1099-g5dd3cee3',
    assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1099-g5dd3cee3.exe',
      browser_download_url:'https://github.com/current.exe'}]};
  const h=harness(url=>url.includes('/branches/main')
    ?response(200,{commit:{sha:'5dd3cee35349c48afc2738fe0178f163be77ee1d'}})
    :response(200,url.includes('/latest')?release:[release]),
    '0.3.0-build.1099-g5dd3cee3');
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'verified');
  assert.match(h.updates.lastStatus.message,/Up to date/);
  assert.equal(h.requests,3);
});

test('source status outages must not incorrectly certify everything is current',async()=>{
  const release={tag_name:'v0.3.0-build.1099-g5dd3cee3',
    assets:[{name:'Minternet-Windows-Portable-v0.3.0-build.1099-g5dd3cee3.exe',
      browser_download_url:'https://github.com/current.exe'}]};
  const h=harness(url=>url.includes('/branches/main')
    ?response(403,{message:'rate limit'})
    :response(200,url.includes('/latest')?release:[release]),
    '0.3.0-build.1099-g5dd3cee3');
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'verification-unknown');
  assert.doesNotMatch(h.updates.lastStatus.message,/Up to date/);
});

test('Windows workflow state tracks initiating, building, publishing, and failure',()=>{
  const h=harness(()=>response(200,{}));
  const sha='7b3843077e7b29d9771f8976643ffe0ad953c504';
  const run=(status,conclusion)=>({run_number:1172,head_sha:sha,head_branch:'main',
    status,conclusion,html_url:'https://github.com/marcusdhaynes/Minternet/actions/runs/44063953605'});
  assert.equal(h.updates.classifyPipelineRun(run('queued',null),sha).title,'Update Initiating');
  assert.equal(h.updates.classifyPipelineRun(run('in_progress',null),sha).title,'Update Building');
  assert.equal(h.updates.classifyPipelineRun(run('completed','success'),sha).title,'Update Publishing');
  assert.equal(h.updates.classifyPipelineRun(run('completed','failure'),sha).title,'Update Failed');
  assert.equal(h.updates.classifyPipelineRun(run('queued',null),'a'.repeat(40)).title,'Update Pending');
});
test('Ready requires verified Windows EXE, checksum and matching successful build',async()=>{
  const h=harness(()=>response(200,{}),'0.3.0-build.1099-g5dd3cee3');
  // The production UI always resolves app-version before examining workflows.
  await h.updates.checkForUpdate();
  const sha='7b3843077e7b29d9771f8976643ffe0ad953c504';
  const run={run_number:1172,head_sha:sha,status:'completed',conclusion:'success'};
  const tag=h.updates.expectedTagForRun(run);
  assert.equal(tag,'v0.3.0-build.1172-g7b384307');
  const base='https://github.com/marcusdhaynes/Minternet/releases/download/'+tag+'/';
  const valid={tag_name:tag,target_commitish:sha,draft:false,prerelease:false,assets:[
    {name:'Minternet-Windows-Portable-'+tag+'.exe',size:29564928,
     browser_download_url:base+'Minternet-Windows-Portable-'+tag+'.exe'},
    {name:'SHA256SUMS.txt',size:128,browser_download_url:base+'SHA256SUMS.txt'}
  ]};
  assert.equal(h.updates.verifiedReleaseForRun(run,valid,tag).version,tag.slice(1));
  assert.equal(h.updates.verifiedReleaseForRun(run,{...valid,draft:true},tag),null);
  assert.equal(h.updates.verifiedReleaseForRun(run,{...valid,prerelease:true},tag),null);
  assert.equal(h.updates.verifiedReleaseForRun(run,{...valid,target_commitish:'a'.repeat(40)},tag),null);
  assert.equal(h.updates.verifiedReleaseForRun(run,{...valid,assets:valid.assets.slice(0,1)},tag),null);
  assert.equal(h.updates.verifiedReleaseForRun({...run,conclusion:'failure'},valid,tag),null);
});

test('stale static build feed cannot continue claiming Update Initiating indefinitely',async()=>{
  const head='a'.repeat(40);
  const run={head_sha:head,head_branch:'main',run_number:1352,status:'queued',
    conclusion:null,html_url:'https://github.com/marcusdhaynes/Minternet/actions/runs/44960000000'};
  const h=harness(()=>response(200,{schema:1,sourceSha:head,
    generatedAt:Math.floor(Date.now()/1000)-7200,release:null,windowsRun:run}),
    '0.3.0-build.1282-g7dffbad7');
  await h.updates.refreshLiveFeed();
  assert.equal(h.updates.livePipeline.title,'Status Feed Delayed');
  assert.equal(h.updates.lastStatus.kind,'verification-unknown');
});
test('fresh Pages snapshot can report a real currently building Windows job',async()=>{
  const head='b'.repeat(40);
  const h=harness(()=>response(200,{schema:1,sourceSha:head,
    generatedAt:Math.floor(Date.now()/1000),release:null,
    windowsRun:{head_sha:head,head_branch:'main',run_number:1353,
      status:'in_progress',conclusion:null}}));
  await h.updates.refreshLiveFeed();
  assert.equal(h.updates.livePipeline.title,'Update Building');
});
test('a failed status-feed refresh clears a previously visible queued phase',async()=>{
  const head='c'.repeat(40);
  let attempts=0;
  const h=harness(()=>{
    attempts++;
    return attempts===1?response(200,{schema:1,sourceSha:head,
      generatedAt:Math.floor(Date.now()/1000),release:null,
      windowsRun:{head_sha:head,run_number:1354,status:'queued'}})
      :response(503,{message:'temporarily offline'});
  });
  await h.updates.refreshLiveFeed();
  assert.equal(h.updates.livePipeline.title,'Update Initiating');
  await h.updates.refreshLiveFeed();
  assert.equal(h.updates.livePipeline.title,'Live Status Unavailable');
});

test('manual update check rejects an exact EXE if the checksum is absent',async()=>{
  const tag='v0.3.0-build.2000-g12345678';
  const name='Minternet-Windows-Portable-'+tag+'.exe';
  const r={tag_name:tag,assets:[{name,size:30000000,
    browser_download_url:'https://github.com/marcusdhaynes/Minternet/releases/download/'+tag+'/'+name}]};
  const h=harness(url=>response(200,url.includes('/latest')?r:[r]));
  assert.equal(await h.updates.checkForUpdate(),null);
  assert.equal(h.updates.lastStatus.kind,'unpublished');
});
test('version comparison rejects trailing invalid version text',()=>{
 const h=harness(()=>response(200,{}));
 assert.equal(h.updates.isNewer('99.0.0-garbage','0.3.0'),false);
});
