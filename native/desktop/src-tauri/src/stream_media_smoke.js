// Called only during native synthetic fixture smoke, via trusted browser chrome.
setTimeout(async()=>{
  const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
  const $=id=>document.getElementById(id);
  const fixture=__FIXTURE_URL__;
  const spa=__SPA_FIXTURE__;
  const watch=new URL('/watch',fixture).href;
  const blank=new URL('/blank',fixture).href;
  const command=async(name,value=null)=>{
    const result=await window.minternet.command(name,value);
    if(result?.message)throw Error(result.message);
    return result;
  };
  const snapshot=()=>window.__TAURI__.core.invoke('browser_snapshot');
  const stage=name=>window.__TAURI__.core.invoke('browser_action',{name:'stream-media-smoke-stage',value:{stage:name}}).catch(()=>{});
  try{
    await stage('chrome-script-ready');
    await command('navigate',fixture);
    await stage('chrome-navigation-complete');
    let sourceId=null;
    // Establish that the test video is already playing before hiding its
    // native WebView. This cannot be confused with a video on the new tab.
    for(let attempt=0;attempt<10;attempt++){
      await wait(700);
      const state=await snapshot();
      const source=state.tabs.find(tab=>tab.id===state.activeId&&(tab.url===fixture||(spa&&tab.url===watch))&&!tab.suspended);
      if(!source)continue;
      const list=await command('stream-media-list');
      if(list.tabs?.some(tab=>tab.id===source.id)){sourceId=source.id;break;}
    }
    if(sourceId===null){await stage('chrome-source-not-playing');throw Error('The source video did not start.');}
    await stage('chrome-source-playing');
    if(spa){
      // Keep the source on-screen like the reported YouTube case.
      await stage('chrome-foreground-active');
    }else{
      await command('new');
      await command('navigate',blank);
      for(let attempt=0;attempt<12;attempt++){
        await wait(500);
        const state=await snapshot();
        const source=state.tabs.find(tab=>tab.id===sourceId&&tab.url===fixture&&!tab.suspended);
        const active=state.tabs.find(tab=>tab.id===state.activeId&&tab.url===blank&&!tab.suspended);
        if(source&&active&&active.id!==sourceId)break;
        if(attempt===11){await stage('chrome-background-not-ready');throw Error('Failed to keep the source video in a loaded background tab.');}
      }
      await stage('chrome-background-active');
    }
    for(let attempt=0;attempt<8;attempt++){
      if($('mediaLaunchPanel').hidden)$('mediaPlayerButton').click();
      await stage('chrome-launch-menu-open');
      $('mediaLaunchStream').click();
      await wait(1800);
      const row=$('mediaStreamTabs').querySelector('button[data-tab-id="'+sourceId+'"]');
      if(row&&!$('mediaLaunchPanel').hidden){await stage('chrome-source-row-found');row.click();await stage('chrome-source-row-clicked');return;}
    }
    await stage('chrome-source-row-missing');
    throw Error('No playing background synthetic video found through Stream selector.');
  }catch(e){await stage('chrome-fixture-failed');window.minternetToast?.('Stream fixture failed: '+e);}
},800);
