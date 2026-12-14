/* Minternet's source of update metadata is published GitHub Releases.
 * An Actions artifact is not a public release and must not be reported as one.
 * Keep network errors distinct from "already up to date" and "not published".
 */
(function () {
  'use strict';
  const REPO='marcusdhaynes/Minternet';
  const API='https://api.github.com/repos/'+REPO;
  const RELEASES='https://github.com/'+REPO+'/releases';
  const CACHE_KEY='minternet.updates.last-verified.v2';
  const REQUEST_TIMEOUT=12000;
  // The five-second background poll hits a tiny GitHub Pages JSON feed, NOT
  // the authenticated/rate-limited GitHub REST API. Manual checks continue to
  // verify Releases against GitHub and the native installer verifies SHA-256.
  const FEED='https://marcusdhaynes.github.io/Minternet/update-feed.json';
  const POLL_KEY='minternet.updates.interval-seconds.v1';
  const DEFAULT_POLL_SECONDS=5;
  const MAX_FEED_AGE_SECONDS=600; // status snapshots must not appear live forever
  const MIN_POLL_SECONDS=5,MAX_POLL_SECONDS=3600;
  const WINDOWS_RUNS='/actions/workflows/native-windows.yml/runs?branch=main&per_page=5';
  let pipeline={kind:'unknown',title:'Checking Build Status',detail:'Waiting for GitHub Actions…'};
  let pipelineCheck=null,readyFromPipeline=null,displayedRelease=null,pollingStarted=false;
  let pollTimer=null,pollInFlight=null,lastFeedSignature='',lastFeedPollAt=0;
  let lastFallbackAt=0;
  const FALLBACK_INTERVAL=300000;
  function normalizePollSeconds(input){
    const seconds=Number(input);
    return Number.isSafeInteger(seconds) &&
      seconds>=MIN_POLL_SECONDS && seconds<=MAX_POLL_SECONDS?seconds:DEFAULT_POLL_SECONDS;
  }
  function storedPollSeconds(){
    try{return normalizePollSeconds(localStorage.getItem(POLL_KEY)||DEFAULT_POLL_SECONDS);}
    catch{return DEFAULT_POLL_SECONDS;}
  }
  let pollSeconds=storedPollSeconds();
  let installed='0.1.0'; // Only the web/demo fallback; native version comes from Rust.
  let installedCode=0;
  const isAndroidNative=()=>Boolean(window.MinternetAndroid&&window.minternet?.command);
  let lastStatus=null;
  let checking=null,manualCheck=null,installState=null,installBusy=false,lastDirectRunAt=0;
  let detailsOpen=false;
  const $=id=>document.getElementById(id);
  const clean=v=>String(v||'').trim().replace(/^v/i,'');
  function versionParts(v){
    const m=/^(\d+)\.(\d+)\.(\d+)(?:-build\.(\d+)(?:-g[0-9a-f]+)?)?$/i.exec(clean(v));
    return m?[Number(m[1]),Number(m[2]),Number(m[3]),Number(m[4]||0)]:null;
  }
  function isNewer(candidate,current){
    const a=versionParts(candidate), b=versionParts(current);
    if(!a||!b)return false;
    for(let i=0;i<a.length;i++){if(a[i]!==b[i])return a[i]>b[i];}
    return false;
  }
  function dismissKey(version){return 'updates:dismissed:'+version;}
  function isDismissed(version){try{return localStorage.getItem(dismissKey(version))!==null;}catch{return false;}}
  function dismissVersion(version){try{localStorage.setItem(dismissKey(version),'1');}catch{}}
  async function getInstalledVersion(){
    if(isAndroidNative()){
      const result=await window.minternet.command('app-version');
      if(result?.version&&versionParts(result.version))installed=clean(result.version);
      if(Number.isSafeInteger(result?.versionCode))installedCode=result.versionCode;
    }
    if(window.__TAURI__&&window.minternet?.command){
      const result=await window.minternet.command('app-version');
      if(result?.version&&versionParts(result.version))installed=clean(result.version);
    }
    return installed;
  }
  function cached(){
    try{
      const parsed=JSON.parse(localStorage.getItem(CACHE_KEY)||'null');
      if(parsed&&parsed.release&&versionParts(parsed.release.version)){
        const r=parsed.release, prefix='https://github.com/'+REPO+'/releases/download/'+r.tag+'/';
        if(!window.__TAURI__||(r.downloadUrl===prefix+'Minternet-Windows-Portable-'+r.tag+'.exe'&&r.checksumUrl===prefix+'SHA256SUMS.txt'))return r;
      }
    }catch{}
    return null;
  }
  function saveCache(release){
    try{localStorage.setItem(CACHE_KEY,JSON.stringify({release,checkedAt:Date.now()}));}catch{}
  }
  function convertRelease(data){
    if(!data||data.draft||data.prerelease||!versionParts(data.tag_name))return null;
    const assets=Array.isArray(data.assets)?data.assets:[];
    const tag=String(data.tag_name);
    const prefix='https://github.com/'+REPO+'/releases/download/'+tag+'/';
    const name='Minternet-Windows-Portable-'+tag+'.exe';
    const asset=assets.find(a=>a.name===name&&a.browser_download_url===prefix+name&&
      Number(a.size)>=100000&&Number(a.size)<50000000);
    const checksum=assets.find(a=>a.name==='SHA256SUMS.txt'&&a.browser_download_url===prefix+'SHA256SUMS.txt'&&Number(a.size)>0);
    if(window.__TAURI__ && (!asset||!checksum))return null;
    return {
      version:clean(data.tag_name),tag:String(data.tag_name),
      notes:String(data.body||''),url:String(data.html_url||RELEASES),
      downloadUrl:asset?.browser_download_url||null,checksumUrl:checksum?.browser_download_url||null
    };
  }
  async function request(path){
    const controller=new AbortController();
    const timeout=setTimeout(()=>controller.abort(),REQUEST_TIMEOUT);
    try{
      const response=await fetch(API+path,{
        headers:{'Accept':'application/vnd.github+json'},
        cache:'no-store',signal:controller.signal
      });
      if(response.status===404)return {status:404,data:null};
      if(!response.ok)throw new Error(response.status===403||response.status===429
        ? 'GitHub temporarily limited update checks ('+response.status+').'
        : 'GitHub returned HTTP '+response.status+'.');
      return {status:response.status,data:await response.json()};
    }finally{clearTimeout(timeout);}
  }
  async function findPublishedRelease(){
    // GitHub's /releases/latest is a label, not a guarantee of the highest
    // version. Older parallel builds can finish later. Compare stable,
    // installable releases by embedded build number instead.
    let error=null;
    for(let attempt=0;attempt<2;attempt++){
      let latest=null,list=[];
      try{
        const result=await request('/releases/latest');
        latest=convertRelease(result.data);
      }catch(err){error=err;}
      try{
        // Draft-only pages can hide hundreds of older verified Windows
        // releases. Keep scanning within a bounded budget until we have
        // reached the real published results, not just the first 100 drafts.
        let verifiedPages=0;
        for(let page=1;page<=10;page++){
          const result=await request('/releases?per_page=100&page='+page);
          const entries=Array.isArray(result.data)?result.data:[];
          const valid=entries.map(convertRelease).filter(Boolean);
          list.push(...valid);
          if(valid.length)verifiedPages++;
          if(entries.length<100||verifiedPages>=2)break;
        }
      }catch(err){error=err;}
      const releases=[...list];
      if(latest&&!releases.some(item=>item.tag===latest.tag))releases.push(latest);
      releases.sort((a,b)=>isNewer(a.version,b.version)?-1:isNewer(b.version,a.version)?1:0);
      if(releases.length)return {release:releases[0]};
      if(!error){
        // Even an empty browser response can be caused by network filtering.
        // Consult the native HTTPS client before declaring no published EXE.
        if(window.__TAURI__&&window.minternet?.command){
          try{const r=convertRelease(await window.minternet.command('update-check-native'));if(r)return {release:r};}catch{}
        }
        return {release:null,unpublished:true};
      }
      if(attempt===0)await new Promise(ok=>setTimeout(ok,400));
    }
    if(window.__TAURI__&&window.minternet?.command){
      try{
        const data=await window.minternet.command('update-check-native');
        const release=convertRelease(data);
        if(release)return {release};
      }catch(nativeError){error=nativeError;}
    }
    throw error||new Error('GitHub release verification is unavailable.');
  }
  // A source commit is NOT an installable update. Compare it only to
  // explain why the installed latest verified release can lag behind main.
  // The update button is still offered exclusively for a published release
  // with a matching Windows EXE and checksum.
  async function sourcePublicationState(release){
    const tag=String(release?.tag||'');
    const match=tag.match(/-g([0-9a-f]{8,40})$/i);
    if(!match)return {kind:'unknown'};
    try{
      const latest=await request('/branches/main');
      const sha=String(latest.data?.commit?.sha||'').toLowerCase();
      if(!/^[0-9a-f]{40}$/.test(sha))return {kind:'unknown'};
      return sha.startsWith(match[1].toLowerCase())
        ?{kind:'current',sha}
        :{kind:'pending',sha};
    }catch{return {kind:'unknown'};}
  }

  function classifyPipelineRun(run,head){
    if(!run)return {kind:'unknown',title:'Build Status Unavailable',detail:'No Windows build was returned.'};
    const sha=String(run.head_sha||'').toLowerCase();
    const source=String(head||'').toLowerCase();
    const number=Number(run.run_number);
    const meta=Number.isSafeInteger(number)&&number>0?'Build #'+number+' · '+sha.slice(0,8):'Windows build';
    const url=String(run.html_url||'');
    const link=/^https:\/\/github\.com\/marcusdhaynes\/Minternet\/actions\/runs\/[0-9]+$/.test(url)?url:null;
    const result=(kind,title,detail)=>({kind,title,detail,meta,link});
    if(/^[0-9a-f]{40}$/.test(source)&&source!==sha)
      return result('pending','Update Pending','The newest source commit is awaiting its Windows build.');
    if(['queued','requested','waiting','pending'].includes(run.status))
      return result('initiating','Update Initiating','GitHub has queued the Windows build.');
    if(run.status==='in_progress')
      return result('building','Update Building','Windows compilation and tests are running.');
    if(run.status==='completed'&&run.conclusion==='success')
      return result('publishing','Update Publishing','Tests passed; awaiting the published Windows EXE and checksum.');
    if(run.status==='completed'&&['failure','cancelled','timed_out','action_required'].includes(run.conclusion))
      return result('failed','Update Failed','The Windows build did not pass. No update will be installed from this run.');
    return result('unknown','Build Status Unavailable','GitHub returned an unknown build state.');
  }
  function expectedTagForRun(run){
    const base=String(lastStatus?.releaseVersion||installed).match(/^\d+\.\d+\.\d+/)?.[0];
    const sha=String(run?.head_sha||'');
    const n=Number(run?.run_number);
    return base&&/^[0-9a-f]{40}$/i.test(sha)&&Number.isSafeInteger(n)&&n>0
      ?'v'+base+'-build.'+n+'-g'+sha.slice(0,8).toLowerCase():null;
  }
  // Readiness requires the *exact* successful run's public Windows release.
  // Green Actions checks, drafts, unrelated EXEs and missing checksums do not count.
  function verifiedReleaseForRun(run,release,tag){
    if(!run||run.status!=='completed'||run.conclusion!=='success'||
       !tag||release?.tag_name!==tag||release.target_commitish!==run.head_sha||
       release.draft||release.prerelease)return null;
    const assets=Array.isArray(release.assets)?release.assets:[];
    const prefix='https://github.com/'+REPO+'/releases/download/'+tag+'/';
    const exe='Minternet-Windows-Portable-'+tag+'.exe';
    const asset=(name)=>assets.find(a=>a?.name===name&&Number(a.size)>0&&
      a.browser_download_url===prefix+encodeURIComponent(name));
    const binary=asset(exe);
    if(!binary||Number(binary.size)<100000||Number(binary.size)>=50000000||
       !asset('SHA256SUMS.txt'))return null;
    return convertRelease(release);
  }
  const preferredRelease=info=>{
    if(info?.android)return info.versionCode>installedCode?info:null;
    const best=readyFromPipeline&&(!info||isNewer(readyFromPipeline.version,info.version))?readyFromPipeline:info;
    return best&&isNewer(best.version,installed)?best:null;
  };
  async function refreshPipelineStatus(){
    if(pipelineCheck)return pipelineCheck;
    pipelineCheck=(async()=>{
      if(!window.__TAURI__)return pipeline;
      try{
        const result=await request(WINDOWS_RUNS);
        const runs=Array.isArray(result.data?.workflow_runs)?result.data.workflow_runs:[];
        const run=runs.find(r=>r?.head_sha===lastStatus?.sourceSha)||runs.find(r=>r?.head_branch==='main');
        let next=classifyPipelineRun(run,lastStatus?.sourceSha);
        if(next.kind==='publishing'){
          const tag=expectedTagForRun(run);
          if(tag){
            const response=await request('/releases/tags/'+encodeURIComponent(tag));
            const published=verifiedReleaseForRun(run,response.data,tag);
            if(published){
              next={...next,kind:'ready',title:'Update Ready',
                detail:'The verified Windows EXE and checksum are published.'};
              if(isNewer(published.version,installed)){
                readyFromPipeline=published;
                saveCache(published);
                lastStatus={kind:'verified',releaseVersion:published.version,
                  sourceSha:run.head_sha,
                  message:'New verified Minternet update available: v'+published.version+'.'};
              }else{
                next={...next,kind:'current',title:'Up To Date',
                  detail:'This published Windows build is already installed.'};
              }
            }
          }
        }
        pipeline=next;
      }catch(error){
        pipeline={kind:'unavailable',title:'Live Status Unavailable',
          detail:String(error?.message||'GitHub Actions could not be checked.')};
      }
      return pipeline;
    })().finally(()=>{pipelineCheck=null;});
    return pipelineCheck;
  }
  function renderPipeline(el){
    if(!window.__TAURI__)return;
    const panel=document.createElement('div');panel.className='updates-live-pipeline';
    panel.dataset.state=pipeline.kind;
    const phase=document.createElement('span');phase.className='updates-live-phase';
    const short={initiating:'Queued',building:'Building',publishing:'Publishing',failed:'Build failed',ready:'Ready',current:'Current',pending:'Pending',unavailable:'Status unavailable',unknown:'Checking'};
    phase.textContent=short[pipeline.kind]||pipeline.title;
    phase.title=pipeline.detail||'';
    const steps=document.createElement('div');steps.className='updates-live-steps';
    const index=({initiating:0,building:1,publishing:1,failed:1,ready:2,current:2})[pipeline.kind]??-1;
    ['Queued','Building','Ready'].forEach((name,i)=>{
      const chip=document.createElement('span');chip.title=name;chip.setAttribute('aria-label',name);
      chip.dataset.step=index<0||i>index?'waiting':i<index?'complete':pipeline.kind==='failed'?'failed':'active';
      steps.append(chip);
    });
    panel.append(phase,steps);
    if(pipeline.link){
      const anchor=document.createElement('a');anchor.href=pipeline.link;anchor.target='_blank';
      anchor.rel='noopener';anchor.textContent='Build ↗';anchor.title=pipeline.meta||'View build';panel.append(anchor);
    }
    el.append(panel);
  }
  async function checkForUpdate(){
    if(checking)return checking;
    checking=(async()=>{
      try{
        await getInstalledVersion();
        if(isAndroidNative()){
          // Android silent updates use the signed android-latest manifest,
          // exactly like Iris: package + increasing versionCode + digest are
          // verified natively before PackageInstaller commits.
          const res=await fetch('https://github.com/'+REPO+'/releases/download/android-latest/minternet-android-update.json',{cache:'no-store'});
          if(!res.ok)throw Error('Android update manifest unavailable');
          const m=await res.json();
          if(m?.packageName!=='app.minternet.browser'||!Number.isSafeInteger(m.versionCode))throw Error('Invalid Android update manifest');
          const base=installed.match(/^\d+\.\d+\.\d+/)?.[0]||installed;
          lastStatus={kind:'verified',releaseVersion:base,sourceSha:null,
            message:m.versionCode>installedCode?'New verified Minternet update available: v'+base+' (build '+m.versionCode+').':'Up to date — you have the latest verified Minternet Android build ('+installedCode+').'};
          return m.versionCode>installedCode?{version:base,tag:m.tag,android:true,versionCode:m.versionCode,notes:'Signed Android update. It installs silently when browser windows are closed, if Android permits.',url:RELEASES+'/tag/android-latest',downloadUrl:'https://github.com/'+REPO+'/releases/download/android-latest/Minternet-Android.apk'}:null;
        }
        const found=await findPublishedRelease();
        if(found.unpublished){
          lastStatus={kind:'unpublished',message:'No verified Windows release is published yet.'};
          return null;
        }
        saveCache(found.release);
        const updateAvailable=isNewer(found.release.version,installed);
        const published='v'+found.release.version;
        // Never claim "up to date" with all source changes while Windows CI
        // is still building or testing a newer commit on main. Pending source
        // does not activate the install button or bypass binary checks.
        const publication=updateAvailable||!window.__TAURI__
          ?{kind:'current'}:await sourcePublicationState(found.release);
        lastStatus={
          kind:publication.kind==='pending'?'pending':
            publication.kind==='unknown'?'verification-unknown':'verified',
          releaseVersion:found.release.version,
          sourceSha:publication.sha||null,
          message:updateAvailable
            ?'New verified Minternet update available: '+published+'.'
            :publication.kind==='pending'
              ?'A newer Minternet source update is pending its verified Windows release. '+published+' remains the latest installable version.'
              :publication.kind==='unknown'
                ?'Latest installable release: '+published+'. Unable to verify whether newer source changes are pending.'
                :'Up to date — you have the latest published and verified Minternet Windows release ('+published+').'
        };
        return updateAvailable?found.release:null;
      }catch(err){
        const previous=cached();
        lastStatus={kind:'offline',message:(err?.name==='AbortError'
          ? 'GitHub did not respond in time.':String(err?.message||'Unable to connect to GitHub.'))
          +(previous?' Showing the last verified release.':' Check your connection and retry.')};
        return previous&&isNewer(previous.version,installed)?{...previous,cached:true}:null;
      }
    })().finally(()=>{checking=null;});
    return checking;
  }
  function redraw(){
    const el=$('updatesSection');
    if(el)renderSection(el,displayedRelease,lastStatus?.message||pipeline.detail,Boolean(manualCheck));
  }
  async function applyUpdate(info){
    if(isAndroidNative()){
      // Single click: schedule the native silent updater (Iris pattern).
      // It downloads, verifies signer/digest, and commits when idle.
      const result=await window.minternet.command('mobile-android-update-now');
      window.minternetToast?.(result?.started?'Update will install silently when Minternet windows are closed.':'Open Android Updates in Settings to allow installs.');
      return;
    }
    if(!window.__TAURI__){window.location.reload();return;}
    if(installBusy||!info||!isNewer(info.version,installed))return;
    if(!window.minternet?.command){window.minternetToast?.('Native update service unavailable.');return;}
    installBusy=true;installState={kind:'checking',message:'Preparing update…'};
    redraw();
    try{
      const result=await window.minternet.command('update-install');
      if(result?.started!==true)throw Error(result?.message||'Native updater did not start.');
    }catch(error){
      installBusy=false;installState={kind:'error',message:String(error?.message||error)};
      redraw();window.minternetToast?.(installState.message);
    }
  }
  function renderSection(el,info,status,checking=false){
    // Polling must never replace a focused input or open release notes.
    const focused=el.contains?.(document.activeElement)?document.activeElement:null;
    if(focused?.id==='updatesPollSeconds')return;
    const focusSelector=focused?.classList?.contains('updates-check-button')?'.updates-check-button':
      focused?.classList?.contains('updates-install-button')?'.updates-install-button':null;
    const existingNotes=el.querySelector?.('.updates-release-notes');
    if(existingNotes?.open)return;
    el.replaceChildren();
    const versions=document.createElement('div');versions.className='updates-versions';
    function versionRow(label,value){
      const row=document.createElement('div');row.className='updates-version-row';
      const caption=document.createElement('span');caption.textContent=label;
      const number=document.createElement('strong');number.textContent=value;number.title=value;
      row.append(caption,number);return row;
    }
    const latest=info?.version||lastStatus?.releaseVersion;
    versions.append(versionRow(latest===installed?'Installed · Latest':'Installed','v'+installed));
    if(latest&&latest!==installed)versions.append(versionRow(isNewer(latest,installed)?'Available':'Published','v'+latest));
    el.append(versions);
    renderPipeline(el);
    const message=document.createElement('div');message.className='updates-current-status';
    message.setAttribute('role','status');message.setAttribute('aria-live','polite');
    const kind=installState?.kind||lastStatus?.kind;
    const short=checking?'Checking releases…':info?(info.cached?'Last verified update available':'Update available'):
      kind==='pending'?'':
      kind==='verified'?'Latest published release installed':kind==='unpublished'?'No verified Windows release':
      kind==='verification-unknown'?'Release/build status unverified':kind==='offline'?'Connection unavailable':status||'Checking status…';
    message.textContent=installState?.message||short;message.title=installState?.message||status||'';
    message.dataset.state=installState?.kind==='error'||kind==='offline'?'error':checking||installBusy?'checking':info?'available':kind==='verified'?'current':'pending';
    // The progress strip already communicates pending/building/failed states.
    // Keep the live region for native installation events, without taking space.
    message.style.display=message.textContent?'':'none';
    el.append(message);
    const controls=document.createElement('div');controls.className='updates-actions';
    const check=document.createElement('button');check.type='button';check.className='updates-check-button';
    check.textContent=checking?'Checking…':'Check Now';check.disabled=Boolean(checking||installBusy);
    check.addEventListener('click',()=>{check.blur?.();void mountSection(el);});
    controls.append(check);
    if(info){
      const update=document.createElement('button');update.type='button';update.className='updates-install-button';
      update.textContent=installBusy?'Installing…':installState?.kind==='error'?'Retry Install':window.__TAURI__?'Install & Restart':'Get Update';
      update.disabled=installBusy||Boolean(checking);
      update.addEventListener('click',()=>{update.blur?.();void applyUpdate(info);});controls.append(update);
    }
    const pollRow=document.createElement('label');pollRow.className='updates-poll-setting';
    pollRow.setAttribute('for','updatesPollSeconds');
    const pollLabel=document.createElement('span');pollLabel.textContent='Every';
    const pollInput=document.createElement('input');pollInput.id='updatesPollSeconds';
    pollInput.type='number';pollInput.min=String(MIN_POLL_SECONDS);pollInput.max=String(MAX_POLL_SECONDS);
    pollInput.step='1';pollInput.value=String(pollSeconds);pollInput.setAttribute('inputmode','numeric');
    pollInput.setAttribute('aria-label','Automatic update check interval in seconds');
    pollInput.addEventListener('change',()=>{setPollSeconds(normalizePollSeconds(pollInput.value));pollInput.value=String(pollSeconds);});
    pollInput.addEventListener('blur',()=>{if(el.contains?.(pollInput))redraw();});
    const unit=document.createElement('span');unit.textContent='s';pollRow.append(pollLabel,pollInput,unit);
    controls.append(pollRow);el.append(controls);
    const details=document.createElement('details');details.className='updates-details';details.open=detailsOpen;
    const summary=document.createElement('summary');summary.textContent='Details';
    details.append(summary);
    details.addEventListener('toggle',()=>{detailsOpen=details.open;});
    if(lastStatus?.sourceSha)details.append(versionRow('Source',lastStatus.sourceSha.slice(0,8)));
    for(const value of [pipeline.meta,pipeline.detail,status]){
      if(!value)continue;const p=document.createElement('p');p.textContent=value;details.append(p);
    }
    if(info?.notes){const notes=document.createElement('details');notes.className='updates-release-notes';
      const title=document.createElement('summary');title.textContent="What's New";
      const body=document.createElement('p');body.textContent=info.notes;notes.append(title,body);notes.addEventListener('toggle',()=>{if(!notes.open)redraw();});details.append(notes);}
    const link=document.createElement('a');link.href=RELEASES;link.target='_blank';link.rel='noopener';link.textContent='GitHub Releases';
    details.append(link);
    if(info?.downloadUrl){
      const download=document.createElement('a');download.href=info.downloadUrl;download.target='_blank';download.rel='noopener';download.textContent=info.android?'Download verified APK':'Download verified EXE';
      download.style.marginLeft='8px';details.append(download);
    }
    el.append(details);
    if(focusSelector)el.querySelector?.(focusSelector)?.focus?.({preventScroll:true});
  }
  async function mountSection(el){
    if(manualCheck)return manualCheck;
    if(installBusy)return;
    manualCheck=(async()=>{
      renderSection(el,displayedRelease,'Checking GitHub Releases…',true);
      // Avoid a slow automatic feed poll racing the manual result.
      if(pollInFlight)await pollInFlight;
      const info=await checkForUpdate();
      displayedRelease=preferredRelease(info);
      // Expose a verified download immediately, without waiting on the
      // independent Actions-status query or hiding it when main fails.
      renderSection(el,displayedRelease,lastStatus?.message||'',false);
      await refreshPipelineStatus();
      displayedRelease=preferredRelease(displayedRelease);
      if(displayedRelease&&!isDismissed(displayedRelease.version))mountRibbon(displayedRelease);
    })().finally(()=>{manualCheck=null;renderSection(el,displayedRelease,lastStatus?.message||'Unable to verify update status.');});
    return manualCheck;
  }
  function verifiedFeedRelease(value){
    if(!value||typeof value!=='object')return null;
    const tag=String(value.tag||'');
    if(!/^v\d+\.\d+\.\d+-build\.\d+-g[0-9a-f]{8}$/.test(tag)||
       value.version!==tag.slice(1)||!versionParts(value.version)||
       !/^[0-9a-f]{40}$/i.test(String(value.sourceSha||'')))return null;
    const prefix='https://github.com/'+REPO+'/releases/download/'+tag+'/';
    const executable='Minternet-Windows-Portable-'+tag+'.exe';
    if(value.downloadUrl!==prefix+executable ||
       value.checksumUrl!==prefix+'SHA256SUMS.txt')return null;
    return {
      version:value.version,tag,notes:String(value.notes||'').slice(0,2000),
      url:String(value.url||RELEASES),downloadUrl:value.downloadUrl,
      sourceSha:value.sourceSha,checksumUrl:value.checksumUrl
    };
  }
  // Pages is an optimization, not a dependency. Direct checks remain
  // bounded to three REST requests per five minutes during a feed outage.
  const newerFeedRelease=release=>Boolean(release&&isNewer(release.version,installed));
  async function fallbackLiveStatus(){
    const now=Date.now();
    if(lastFallbackAt&&now-lastFallbackAt<FALLBACK_INTERVAL)return;
    lastFallbackAt=now;
    const results=await Promise.allSettled([
      request('/releases/latest'),request('/branches/main'),request(WINDOWS_RUNS)
    ]);
    const value=r=>r.status==='fulfilled'?r.value?.data:null;
    const data=value(results[0]),head=String(value(results[1])?.commit?.sha||'');
    const runs=value(results[2])?.workflow_runs;
    if(Array.isArray(runs)&&runs.length){
      pipeline=classifyPipelineRun(runs.find(r=>r.head_sha===head)||runs.find(r=>r.head_branch==='main'),head);
    }
    if(!data||data.draft||data.prerelease)return;
    const tag=String(data.tag_name||''),assets=Array.isArray(data.assets)?data.assets:[];
    const binary=assets.find(a=>a.name==='Minternet-Windows-Portable-'+tag+'.exe'&&Number(a.size)>=100000&&Number(a.size)<50000000);
    const checksum=assets.find(a=>a.name==='SHA256SUMS.txt'&&Number(a.size)>0);
    if(!binary||!checksum)return;
    const release=verifiedFeedRelease({tag,version:tag.slice(1),sourceSha:data.target_commitish,
      url:data.html_url,downloadUrl:binary.browser_download_url,checksumUrl:checksum.browser_download_url,notes:data.body});
    if(!release)return;
    const prior=cached();
    if(prior&&isNewer(prior.version,release.version))return;
    saveCache(release);
    const newer=isNewer(release.version,installed);
    if(newer&&(!readyFromPipeline||isNewer(release.version,readyFromPipeline.version)))readyFromPipeline=release;
    displayedRelease=preferredRelease(newer?release:null);
    if(newer)pipeline={...pipeline,kind:'ready',title:'Update Ready',detail:'Verified published EXE and checksum (direct GitHub check).'};
    else if(head===release.sourceSha&&pipeline.kind==='publishing')pipeline={...pipeline,kind:'current',title:'Up To Date',detail:'The published Windows build is installed.'};
    lastStatus={kind:newer?'verified':head&&head!==release.sourceSha?'pending':head?'verified':'verification-unknown',
      releaseVersion:release.version,sourceSha:head||null,message:newer?'New verified update available: v'+release.version+'.':
        head&&head!==release.sourceSha?'Newer source awaits a verified Windows release.':'Latest verified published release: v'+release.version+'.'};
    if(displayedRelease&&!isDismissed(displayedRelease.version))mountRibbon(displayedRelease);
  }
  // Frequent checks use a tiny static Pages feed; an installed EXE is still
  // verified against GitHub Releases and SHA256SUMS by the native updater.
  // This keeps 5s polling viable without exhausting GitHub's 60/hour API cap.
  async function refreshLiveFeed(el){
    if(pollInFlight)return pollInFlight;
    if(manualCheck)return null;
    pollInFlight=(async()=>{
      const controller=new AbortController();
      const timeout=setTimeout(()=>controller.abort(),REQUEST_TIMEOUT);
      try{
        const response=await fetch(FEED,{cache:'no-store',signal:controller.signal});
        if(!response.ok)throw Error('Update feed HTTP '+response.status);
        const feed=await response.json();
        if(feed?.schema!==1||
           !/^[0-9a-f]{40}$/i.test(String(feed.sourceSha||''))){
          throw Error('Unrecognized update feed');
        }
        const release=verifiedFeedRelease(feed.release);
        if(feed.release && !release)throw Error('Update feed release was not verified');
        const latestRun=feed.windowsRun&&typeof feed.windowsRun==='object'
          ?feed.windowsRun:null;
        const generatedAt=Number(feed.generatedAt);
        const feedAgeSeconds=Math.floor(Date.now()/1000)-generatedAt;
        const stale=!Number.isSafeInteger(generatedAt)||
          !Number.isFinite(feedAgeSeconds)||feedAgeSeconds>MAX_FEED_AGE_SECONDS||
          feedAgeSeconds< -120;
        const signature=JSON.stringify([stale,feed.sourceSha,
          latestRun?.head_sha,latestRun?.status,latestRun?.conclusion,
          latestRun?.run_number,release?.version]);
        lastFeedPollAt=Date.now();
        if(signature===lastFeedSignature){
          if(stale&&!newerFeedRelease(release)){await fallbackLiveStatus();if(el)renderSection(el,displayedRelease,lastStatus?.message||pipeline.detail);}
          // Pages publishes snapshots, not a continuously streaming status.
          // Refresh active builds directly at a bounded cadence.
          if(!stale&&['initiating','building','publishing','pending'].includes(pipeline.kind)&&Date.now()-lastDirectRunAt>=120000){
            lastDirectRunAt=Date.now();await refreshPipelineStatus();
            displayedRelease=preferredRelease(displayedRelease);
            if(el)renderSection(el,displayedRelease,lastStatus?.message||pipeline.detail);
            if(displayedRelease&&!isDismissed(displayedRelease.version))mountRibbon(displayedRelease);
          }
          return release;
        }
        lastFeedSignature=signature;
        // A delayed Pages snapshot must not replace newer direct knowledge.
        if(release&&lastStatus?.releaseVersion&&isNewer(lastStatus.releaseVersion,release.version)){
          if(stale)await fallbackLiveStatus();
          return release;
        }
        const newer=release&&isNewer(release.version,installed);
        if(release){
          const prior=cached();
          if(!prior||!isNewer(prior.version,release.version))saveCache(release);
          if(newer&&(!readyFromPipeline||isNewer(release.version,readyFromPipeline.version)))readyFromPipeline=release;
          displayedRelease=preferredRelease(newer?release:null);
        }
        pipeline=classifyPipelineRun(latestRun,feed.sourceSha);
        if(stale&&!newer){
          pipeline={...pipeline,kind:'unavailable',title:'Status Feed Delayed',
            detail:'GitHub build status snapshot is outdated. Open View Build for live GitHub status.'};
        }
        if(newer){
          pipeline={...pipeline,kind:'ready',title:'Update Ready',
            detail:'A published Windows EXE and checksum are available.'};
          lastStatus={kind:'verified',releaseVersion:release.version,
            sourceSha:feed.sourceSha,
            message:'New verified Minternet update available: v'+release.version+'.'};
        }else if(release){
          const sourcePending=feed.sourceSha.toLowerCase()!==
            String(release.sourceSha).toLowerCase();
          if(!sourcePending && pipeline.kind==='publishing'){
            pipeline={...pipeline,kind:'current',title:'Up To Date',
              detail:'This published Windows build is already installed.'};
          }
          lastStatus={kind:sourcePending?'pending':'verified',
            releaseVersion:release.version,sourceSha:feed.sourceSha,
            message:sourcePending
              ?(pipeline.kind==='failed'?'The newest Windows build failed. ':'New Minternet source is pending its verified Windows release. ')+
                'v'+release.version+' is the newest published update.'
              :'Up to date — latest published Windows release: v'+release.version+'.'};
        }else if(!lastStatus){
          lastStatus={kind:'unpublished',
            message:'No published Windows build is available in the update feed.'};
        }
        if(stale&&!newer&&lastStatus){
          lastStatus={...lastStatus,kind:'verification-unknown',
            message:'Build status feed is outdated; the newest source/build state is unverified. '+
              'The last published verified release remains available.'};
        }
        if(stale&&!newer)await fallbackLiveStatus();
        if(el)renderSection(el,displayedRelease,
          lastStatus?.message||'Checking update status…');
        if(displayedRelease&&!isDismissed(displayedRelease.version))mountRibbon(displayedRelease);
        return release;
      }catch(error){
        // A failed feed must never mean "up to date". Keep any previously
        // verified release and allow the manual GitHub API check to work.
        // Do not preserve a previously queued/initiating state indefinitely
        // when the source of live information has become unreachable.
        lastFeedSignature='';
        if(!lastFallbackAt||Date.now()-lastFallbackAt>=FALLBACK_INTERVAL){
          pipeline={kind:'unavailable',title:'Live Status Unavailable',
            detail:'Fast status feed unavailable; checking GitHub directly.'};
          await fallbackLiveStatus();
        }
        if(el)renderSection(el,displayedRelease,lastStatus?.message||pipeline.detail);
        return null;
      }finally{clearTimeout(timeout);}
    })().finally(()=>{pollInFlight=null;});
    return pollInFlight;
  }
  function scheduleNextPoll(){
    if(pollTimer!==null)clearTimeout(pollTimer);
    if(!pollingStarted)return;
    pollTimer=setTimeout(()=>{
      pollTimer=null;
      const el=$('updatesSection');
      // Keep checking even when Settings is closed; the ribbon should show
      // new verified releases without requiring the user to reopen Settings.
      void refreshLiveFeed(el).finally(scheduleNextPoll);
    },pollSeconds*1000);
  }
  function setPollSeconds(seconds){
    pollSeconds=normalizePollSeconds(seconds);
    try{localStorage.setItem(POLL_KEY,String(pollSeconds));}catch{}
    scheduleNextPoll();
    const el=$('updatesSection');
    if(el)renderSection(el,displayedRelease,
      lastStatus?.message||'Automatic update checks configured.');
    return pollSeconds;
  }
  function startPipelinePolling(el){
    if(pollingStarted||!window.__TAURI__)return;
    pollingStarted=true;
    const disclosure=el.closest?.('details');
    disclosure?.addEventListener('toggle',()=>{
      if(disclosure.open)void refreshLiveFeed(el);
    });
    window.addEventListener?.('storage',event=>{
      if(event.key!==POLL_KEY)return;
      pollSeconds=storedPollSeconds();
      scheduleNextPoll();
      renderSection(el,displayedRelease,
        lastStatus?.message||'Checking update status…');
    });
    scheduleNextPoll();
  }
  function mountRibbon(info){
    if(!info||info.cached||!(info.android?info.versionCode>installedCode:isNewer(info.version,installed)))return;
    const existing=$('museUpdateRibbon');
    if(existing?.dataset.version===info.version)return;
    existing?.remove();
    const ribbon=document.createElement('div');ribbon.id='museUpdateRibbon';ribbon.dataset.version=info.version;
    ribbon.setAttribute('role','button');
    ribbon.setAttribute('aria-label','Update available, version '+info.version);
    ribbon.style.cssText='position:fixed;top:8px;left:50%;transform:translateX(-50%);z-index:9999;display:flex;align-items:center;gap:8px;padding:3px 6px 3px 12px;border-radius:999px;font-size:12px;line-height:1.4;background:rgba(127,127,127,.16);border:1px solid rgba(127,127,127,.35);backdrop-filter:blur(6px);cursor:pointer;';
    const label=document.createElement('span');label.textContent='Update available · v'+info.version;
    const close=document.createElement('button');close.type='button';close.textContent='×';
    close.setAttribute('aria-label','Dismiss this update');
    close.addEventListener('click',event=>{event.stopPropagation();dismissVersion(info.version);ribbon.remove();});
    ribbon.append(label,close);ribbon.addEventListener('click',()=>applyUpdate(info));
    document.body.append(ribbon);
  }
  // Download progress and errors originate in the trusted native updater.
  // An installed browser remains open if verification or helper startup fails.
  if(window.__TAURI__?.event?.listen){
    void window.__TAURI__.event.listen('minternet:update',event=>{
      const payload=event.payload||{};
      if(!['checking','downloading','restarting','error'].includes(payload.kind))return;
      installState={kind:payload.kind,message:String(payload.message||'')};
      installBusy=payload.kind!=='error';
      const section=$('updatesSection');
      if(section){
        const status=section.querySelector('[role="status"]');
        if(status){status.textContent=installState.message;status.title=installState.message;status.style.display='';status.dataset.state=installBusy?'checking':'error';}
        const button=section.querySelector('.updates-install-button');
        if(button){button.disabled=installBusy;button.textContent=installBusy?'Installing…':'Retry Install';}
        const check=section.querySelector('.updates-check-button');if(check)check.disabled=installBusy;
      }
      if(payload.kind==='error')window.minternetToast?.(String(payload.message||'Update failed'));
    }).catch(()=>{});
  }
  window.MuseUpdates={
    get CURRENT_VERSION(){return installed;},isNewer,checkForUpdate,applyUpdate,mountSection,mountRibbon,
    classifyPipelineRun,expectedTagForRun,verifiedReleaseForRun,refreshPipelineStatus,
    verifiedFeedRelease,refreshLiveFeed,setPollSeconds,startPipelinePolling,
    get updateCheckSeconds(){return pollSeconds;},
    get lastFeedPollAt(){return lastFeedPollAt;},
    get livePipeline(){return pipeline;},
    get lastStatus(){return lastStatus;}
  };
  async function init(){
    const el=$('updatesSection');
    if(el){await mountSection(el);startPipelinePolling(el);}
    else await getInstalledVersion();
    const info=el?displayedRelease:preferredRelease(await checkForUpdate());
    if(info&&!isDismissed(info.version))mountRibbon(info);
  }
  if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',()=>void init());
  else void init();
})();
