// Called only during native synthetic fixture smoke, via trusted browser chrome.
setTimeout(async()=>{
  const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
  const $=id=>document.getElementById(id);
  const fixture=__FIXTURE_URL__;
  const blank=new URL('/blank',fixture).href;
  const command=async(name,value=null)=>{
    const result=await window.minternet.command(name,value);
    if(result?.message)throw Error(result.message);
    return result;
  };
  const snapshot=()=>window.__TAURI__.core.invoke('browser_snapshot');
  try{
    await command('navigate',fixture);
    let sourceId=null;
    // Establish that the test video is already playing before hiding its
    // native WebView. This cannot be confused with a video on the new tab.
    for(let attempt=0;attempt<10;attempt++){
      await wait(700);
      const state=await snapshot();
      const source=state.tabs.find(tab=>tab.id===state.activeId&&tab.url===fixture&&!tab.suspended);
      if(!source)continue;
      const list=await command('stream-media-list');
      if(list.tabs?.some(tab=>tab.id===source.id)){sourceId=source.id;break;}
    }
    if(sourceId===null)throw Error('The source video did not start.');
    await command('new');
    await command('navigate',blank);
    for(let attempt=0;attempt<12;attempt++){
      await wait(500);
      const state=await snapshot();
      const source=state.tabs.find(tab=>tab.id===sourceId&&tab.url===fixture&&!tab.suspended);
      const active=state.tabs.find(tab=>tab.id===state.activeId&&tab.url===blank&&!tab.suspended);
      if(source&&active&&active.id!==sourceId)break;
      if(attempt===11)throw Error('Failed to keep the source video in a loaded background tab.');
    }
    for(let attempt=0;attempt<8;attempt++){
      if($('mediaLaunchPanel').hidden)$('mediaPlayerButton').click();
      $('mediaLaunchStream').click();
      await wait(1800);
      const row=$('mediaStreamTabs').querySelector('button[data-tab-id="'+sourceId+'"]');
      if(row){row.click();return;}
    }
    throw Error('No playing background synthetic video found through Stream selector.');
  }catch(e){window.minternetToast?.('Stream fixture failed: '+e);}
},800);
