//! Detect a visually white WebView2 surface that a DOM-only health probe misses.
//! CapturePreview stays strictly in memory: no screenshot is saved, logged,
//! exposed to the toolbar, or sent over the network. Only a boolean survives.
#![cfg(windows)]
use std::{collections::HashMap,io::Cursor,
    sync::{Mutex,OnceLock,atomic::{AtomicBool,AtomicU64,Ordering}},time::{Duration,Instant}};
use tauri::Manager;
use windows::Win32::{
    Foundation::HGLOBAL,
    System::Com::{IStream,STREAM_SEEK_SET,
        StructuredStorage::CreateStreamOnHGlobal},
};
use webview2_com::{CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG};

const MAX_CAPTURE_BYTES:usize=12*1024*1024;
static BUSY:OnceLock<Mutex<HashMap<u32,(Instant,u64)>>>=OnceLock::new();
static CAPTURE_SEQ:AtomicU64=AtomicU64::new(1);
static VISUAL_SMOKE_CONFIRMED:AtomicBool=AtomicBool::new(false);
static VISUAL_SMOKE_REPAINTED:AtomicBool=AtomicBool::new(false);
pub fn smoke_confirmed()->bool{
    VISUAL_SMOKE_CONFIRMED.load(Ordering::Acquire)
}
// White detection itself is not recovery: require a later, genuinely
// non-white WebView2 CapturePreview result from the active page.
pub fn smoke_repainted()->bool{
    VISUAL_SMOKE_CONFIRMED.load(Ordering::Acquire) &&
        VISUAL_SMOKE_REPAINTED.load(Ordering::Acquire)
}
static WHITE:OnceLock<Mutex<HashMap<u32,(String,Instant,u8)>>>=OnceLock::new();

fn pending()->&'static Mutex<HashMap<u32,(Instant,u64)>>{
    BUSY.get_or_init(||Mutex::new(HashMap::new()))
}
fn begin_capture(id:u32,idle_only:bool)->Option<u64>{
    let Ok(mut entries)=pending().lock() else{return None};
    // WebView2 can return S_OK without a completion callback if its surface
    // becomes hidden. Expire such probes, but never replace an active one.
    entries.retain(|_,(when,_)|when.elapsed()<Duration::from_secs(18));
    if entries.contains_key(&id)||(idle_only&&!entries.is_empty()){return None;}
    let token=CAPTURE_SEQ.fetch_add(1,Ordering::Relaxed);
    entries.insert(id,(Instant::now(),token));
    Some(token)
}
fn clear_pending(id:u32,token:u64)->bool{
    if let Ok(mut pending)=pending().lock(){
        if pending.get(&id).is_some_and(|(_,current)|*current==token){
            pending.remove(&id);
            return true;
        }
    }
    false
}
// Two white captures, separated by a compositor rebind, are required.
// A healthy/colored frame resets the suspicion. A visual failure alone
// never justifies discarding unsaved user work.
fn white_seen(id:u32,url:&str,is_white:bool)->u8{
    let Ok(mut map)=WHITE.get_or_init(||Mutex::new(HashMap::new())).lock()
        else{return 0};
    map.retain(|_,(_,when,_)|when.elapsed()<Duration::from_secs(90));
    if !is_white{map.remove(&id);return 0;}
    let current=map.entry(id).or_insert_with(||
        (url.to_string(),Instant::now(),0));
    if current.0!=url||current.1.elapsed()>Duration::from_secs(20){
        *current=(url.to_string(),Instant::now(),0);
    }
    current.1=Instant::now();
    current.2=current.2.saturating_add(1).min(3);
    current.2
}
fn read_preview(stream:&IStream)->Option<Vec<u8>>{
    unsafe{stream.Seek(0,STREAM_SEEK_SET,None)}.ok()?;
    let mut result=Vec::with_capacity(65536);
    let mut buffer=[0u8;65536];
    loop{
        let mut received=0u32;
        let status=unsafe{stream.Read(buffer.as_mut_ptr().cast(),
            buffer.len() as u32,Some(&mut received))};
        if status.is_err(){return None;}
        if received==0{break;}
        if result.len().saturating_add(received as usize)>MAX_CAPTURE_BYTES{
            return None;
        }
        result.extend_from_slice(&buffer[..received as usize]);
        // COM streams may return short reads before EOF. Read until zero;
        // otherwise a valid preview can be silently truncated.
    }
    Some(result)
}
// Ignore a narrow native scrollbar or anti-aliased edge while requiring
// the center of the viewport to be essentially pure white. A legitimate
// content page with text in the center remains excluded. The second captured
// sample and the SAFE_TO_RESTART check still guard against false positives.
// The source PNG and uncompressed pixels are discarded immediately afterward.
fn classify_preview(png:&[u8])->Option<bool>{
    if png.len()<32||png.len()>MAX_CAPTURE_BYTES{return None;}
    let mut decoder=png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND|png::Transformations::STRIP_16);
    let Ok(mut reader)=decoder.read_info() else{return None};
    let Some(required)=usize::try_from(reader.output_buffer_size()).ok() else{return None};
    if required>64*1024*1024{return None;}
    let mut pixels=vec![0u8;required];
    let Ok(info)=reader.next_frame(&mut pixels) else{return None};
    if info.width<200||info.height<140{return None;}
    let channels=match info.color_type{
        png::ColorType::Rgb=>3,
        png::ColorType::Rgba=>4,
        png::ColorType::Grayscale=>1,
        png::ColorType::GrayscaleAlpha=>2,
        png::ColorType::Indexed=>return None,
    };
    let stride=info.line_size;
    let (mut count,mut nonwhite,mut center_count,mut center_nonwhite)=(0usize,0usize,0usize,0usize);
    for y in (0..info.height as usize).step_by(5){
        for x in (0..info.width as usize).step_by(5){
            let Some(p)=y.checked_mul(stride).and_then(|v|
                v.checked_add(x*channels)) else{return None};
            if p+channels>info.buffer_size(){return None;}
            let rgb=if channels<=2{
                let gray=pixels[p];
                [gray,gray,gray]
            }else{[pixels[p],pixels[p+1],pixels[p+2]]};
            count+=1;
            let marked=rgb.iter().any(|&channel|channel<248);
            let central=x>=info.width as usize/6 &&
                x<info.width as usize*5/6 &&
                y>=info.height as usize/6 && y<info.height as usize*5/6;
            if central{center_count+=1;}
            if marked{
                nonwhite+=1;
                if central{center_nonwhite+=1;}
            }
        }
    }
    // A 15-pixel scrollbar on a typical Windows WebView is ~1–2% of
    // screenshot pixels. The interior cannot contain normal dark page text.
    if count<=1000||center_count<=300{return None;}
    Some(nonwhite*100<=count*3 && center_nonwhite*1000<=center_count*5)
}
#[cfg(test)]
fn fully_white(png:&[u8])->bool{classify_preview(png)==Some(true)}
const SAFE_TO_RESTART:&str=r#"(() => {
    try {
      if(document.readyState!=='complete'||!document.body)return 0;
      if(document.querySelector('[role="dialog"],[aria-busy="true"],video,canvas'))return 0;
      if([...document.querySelectorAll('input,textarea,select,[contenteditable]')]
          .some(el=>el.isContentEditable ? !!el.textContent?.trim() :
            !!el.value?.trim()))return 0;
      return Number((document.body.innerText||'').trim().length>24 ||
        !!document.querySelector('textarea,input,[role="textbox"]'));
    } catch { return 0; }
})()"#;

fn match_active(app:&tauri::AppHandle,id:u32,url:&str)->Option<String>{
    if !super::is_foreground_tab(app,id){return None;}
    let storage=app.state::<Mutex<super::Browser>>();
    let browser=storage.lock().ok()?;
    let tab=browser.tabs.iter().find(|tab|tab.id==id)?;
    if tab.url!=url||tab.loading||
        tab.private||tab.tor||tab.secret_id.is_some()||
        !super::is_real_page_url(url){return None;}
    tab.view.clone()
}
fn handle_visual_result(app:tauri::AppHandle,id:u32,url:String,white:bool){
    let Some(label)=match_active(&app,id,&url) else{return};
    super::white_smoke_stage(if white{"preview-white"}else{"preview-not-white"});
    if !white&&VISUAL_SMOKE_CONFIRMED.load(Ordering::Acquire){
        VISUAL_SMOKE_REPAINTED.store(true,Ordering::Release);
        super::white_smoke_stage("recovered-nonwhite-frame");
    }
    super::startup_smoke_stage(if white{"visual-preview-white"}
        else{"visual-preview-painted"});
    if white{split_smoke_white(&app,id,&url);}
    if !white{
        split_smoke_painted(&app,id,&url);
        // Native window startup is protected by an opaque Chrome curtain.
        // An actual painted frame is required before releasing it: a
        // successful navigation, geometry check or ready DOM is insufficient.
        let Some(view)=app.get_webview(&label) else{return};
        let task=app.clone();
        let expected=url.clone();
        let _=view.eval_with_callback(r#"Boolean(
            document.readyState==='complete' && document.body &&
            (document.body.children.length>0 ||
             (document.body.innerText||'').trim().length>0)
        )"#,move|response|{
            if response.trim()!="true"{
                super::startup_smoke_stage("painted-frame-dom-not-ready");
                return;
            }
            super::startup_smoke_stage("painted-frame-dom-ready");
            let on_main=task.clone();
            let expected_url=expected.clone();
            let _=task.run_on_main_thread(move||{
                if match_active(&on_main,id,&expected_url).is_some(){
                    super::render_health::confirmed_paint(id,&expected_url);
                    super::finish_restored_chrome(&on_main,id,&expected_url);
                }
            });
        });
    }
    let stage=white_seen(id,&url,white);
    if stage==0{return;}
    let Some(view)=app.get_webview(&label) else{return};
    if stage==1{
        // Non-destructive DirectComposition repaint FIRST. This preserves the
        // user's DOM, drafts, scroll position, audio, profile and cookies.
        super::native_surface::force_compositor_rebind(&view);
        super::white_smoke_stage("compositor-rebound");
        super::render_health::record(&app,id,"visual-surface-rebound");
        schedule(&app,id,url,1800);
    }else if stage>=2{
        // A page with unsaved form input is not reconstructed. Keep checking
        // later: once its draft is saved/cleared, recovery can proceed.
        let task=app.clone();
        let expected=url.clone();
        let _=view.eval_with_callback(SAFE_TO_RESTART,move|reply|{
            if reply.trim()!="1"{
                super::white_smoke_stage("safe-restart-declined");
                return;
            }
            super::white_smoke_stage("safe-restart-accepted");
            let after=task.clone();
            let expected_url=expected.clone();
            let _=task.run_on_main_thread(move||{
                if match_active(&after,id,&expected_url).is_some(){
                    super::render_health::record(&after,id,"visual-white-confirmed");
                    if std::env::args().any(|arg|arg=="--minternet-white-surface-smoke"){
                        VISUAL_SMOKE_CONFIRMED.store(true,Ordering::Release);
                    }
                    // The existing bounded recovery registry avoids looping.
                    super::white_smoke_stage("visual-recovery-requested");
                    super::recover_stalled_site_if_url(&after,id,
                        &expected_url,"visual-white");
                }
            });
        });
    }
}
pub fn schedule(app:&tauri::AppHandle,id:u32,url:String,delay_ms:u64){
    schedule_inner(app,id,url,delay_ms,false);
}
/// Routine periodic snapshots are low-priority, unlike first-paint checks,
/// explicit recovery and follow-up checks on a proven white surface.
pub fn schedule_idle(app:&tauri::AppHandle,id:u32,url:String,delay_ms:u64){
    schedule_inner(app,id,url,delay_ms,true);
}
fn schedule_inner(app:&tauri::AppHandle,id:u32,url:String,delay_ms:u64,idle_only:bool){
    if !super::is_real_page_url(&url){return;}
    super::white_smoke_stage("preview-scheduled");
    let task=app.clone();
    std::thread::spawn(move||{
        std::thread::sleep(Duration::from_millis(delay_ms));
        let worker=task.clone();
        let _=task.run_on_main_thread(move||{
            let Some(label)=match_active(&worker,id,&url) else{
                split_trace(id,"ineligible");
                super::white_smoke_stage("preview-inactive");return;
            };
            if idle_only{
                let overlay=worker.state::<Mutex<super::LayoutCache>>().lock()
                    .map(|cache|cache.any_overlay_open()).unwrap_or(true);
                // Check eligibility immediately before the native capture,
                // not when the delayed task was queued. A user may have
                // returned to the keyboard or opened a transparent menu.
                if overlay||super::geometry_pending(&worker)||!super::native_surface::input_idle(){return;}
            }
            let Some(token)=begin_capture(id,idle_only) else{
                super::white_smoke_stage("preview-pending");return;
            };
            let Some(view)=worker.get_webview(&label) else{
                split_trace(id,"missing-controller");
                super::white_smoke_stage("preview-no-view");
                clear_pending(id,token);return;
            };
            split_trace(id,"capture-requested");
            let expected=url.clone();
            let app=worker.clone();
            let result=view.with_webview(move|native|{
                let Ok(core)=(unsafe{native.controller().CoreWebView2()})else{
                    split_trace(id,"no-core");super::white_smoke_stage("preview-no-core");
                    clear_pending(id,token);return
                };
                let Ok(stream)=(unsafe{CreateStreamOnHGlobal(HGLOBAL::default(),true)})else{
                    split_trace(id,"no-stream");super::white_smoke_stage("preview-no-stream");
                    clear_pending(id,token);return
                };
                let callback_stream=stream.clone();
                let callback=CapturePreviewCompletedHandler::create(Box::new(move|status|{
                    let pixels=if status.is_ok(){
                        read_preview(&callback_stream)
                    }else{
                        split_trace(id,"capture-callback-error");super::white_smoke_stage("preview-callback-error");
                        None
                    };
                    // An expired callback from a previously destroyed
                    // controller must never act on a newer tab generation.
                    if !clear_pending(id,token){return Ok(());}
                    if let Some(pixels)=pixels{
                        super::white_smoke_stage("preview-png-received");
                        let completed=app.clone();
                        let uri=expected.clone();
                        std::thread::spawn(move||{
                            let Some(white)=classify_preview(&pixels)else{split_trace(id,"invalid-preview");return;};
                            split_trace(id,if white{"white-preview"}else{"painted-preview"});
                            let on_main=completed.clone();
                            let _=completed.run_on_main_thread(move||
                                handle_visual_result(on_main,id,uri,white));
                        });
                    }else{
                        super::white_smoke_stage("preview-no-png");
                    }
                    Ok(())
                }));
                if unsafe{core.CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                    &stream,&callback)}.is_err(){
                    split_trace(id,"capture-error");super::white_smoke_stage("preview-capture-error");
                    clear_pending(id,token);
                }
            });
            if result.is_err(){
                super::white_smoke_stage("preview-capture-error");
                clear_pending(id,token);
            }
        });
    });
}
// Real native CI checks actual light glyph/icon pixels in five independent
// regions of an intentionally dark, synthetic mailbox. The production
// visual-health classifier is intentionally not expanded to infer private
// page content from screenshot pixels. This fixture is never used on user
// pages, and no screenshot or text is persisted.
fn dark_mailbox_pixels(png:&[u8])->bool{
    if png.len()<32||png.len()>MAX_CAPTURE_BYTES{return false;}
    let mut decoder=png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND|png::Transformations::STRIP_16);
    let Ok(mut reader)=decoder.read_info() else{return false};
    let required=reader.output_buffer_size();
    if required>64*1024*1024{return false;}
    let mut pixels=vec![0u8;required];
    let Ok(info)=reader.next_frame(&mut pixels)else{return false};
    let channels=match info.color_type{
        png::ColorType::Rgb=>3,png::ColorType::Rgba=>4,
        _=>return false,
    };
    let (width,height)=(info.width as usize,info.height as usize);
    if width<320||height<200{return false;}
    // Percent rectangles: toolbar text, avatar, folder names, message
    // labels and timestamps. The dark background must still be visible.
    [(2usize,2usize,55usize,13usize),(86,2,98,13),(2,18,20,82),
        (24,18,72,86),(80,18,98,86)].iter().all(|&(x1,y1,x2,y2)|{
        let (mut bright,mut dark,mut total)=(0usize,0usize,0usize);
        for y in height*y1/100..height*y2/100{
            for x in width*x1/100..width*x2/100{
                let i=y*info.line_size+x*channels;
                if i+3>info.buffer_size(){return false;}
                let c=&pixels[i..i+3];
                if c.iter().all(|&v|v>190){bright+=1;}
                if c.iter().all(|&v|v<75){dark+=1;}
                total+=1;
            }
        }
        bright>=20&&dark*100>total*50
    })
}
pub fn dark_mailbox_smoke_capture(view:&tauri::Webview,tx:std::sync::mpsc::SyncSender<bool>){
    // Only the exact hosted runner's synthetic example.com page is eligible.
    if std::env::var("RUNNER_ENVIRONMENT").ok().as_deref()!=Some("github-hosted")||
       !std::env::args().any(|a|a=="--minternet-address-history-smoke")||
       !view.url().ok().is_some_and(|u|u.as_str().starts_with("https://example.com/")){
        let _=tx.send(false);return;
    }
    let failed=tx.clone();
    if view.with_webview(move|native|{
        let Ok(core)=(unsafe{native.controller().CoreWebView2()})else{let _=tx.send(false);return;};
        let Ok(stream)=(unsafe{CreateStreamOnHGlobal(HGLOBAL::default(),true)})else{let _=tx.send(false);return;};
        let callback_stream=stream.clone();
        let reply=tx.clone();
        let callback=CapturePreviewCompletedHandler::create(Box::new(move|status|{
            let pixels=if status.is_ok(){read_preview(&callback_stream)}else{None};
            let _=reply.send(pixels.is_some_and(|p|dark_mailbox_pixels(&p)));
            Ok(())
        }));
        if unsafe{core.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,&stream,&callback)}.is_err(){
            let _=tx.send(false);
        }
    }).is_err(){let _=failed.send(false);}
}
// Real four-pane startup fixture: require each distinct restored HTTPS
// document to produce a nonwhite captured frame with verified page DOM.
static SPLIT_TRACE:OnceLock<Mutex<HashMap<u32,&'static str>>>=OnceLock::new();
fn split_trace(id:u32,phase:&'static str){
    if !std::env::args().any(|a|a=="--minternet-supertab-render-smoke"){return;}
    if let Ok(mut stages)=SPLIT_TRACE.get_or_init(||Mutex::new(HashMap::new())).lock(){stages.insert(id,phase);}
}
static SPLIT_PAINTED:OnceLock<Mutex<std::collections::HashSet<u32>>>=OnceLock::new();
static SPLIT_WHITE:OnceLock<Mutex<std::collections::HashSet<u32>>>=OnceLock::new();
static SPLIT_RECOVERED:OnceLock<Mutex<std::collections::HashSet<u32>>>=OnceLock::new();
static SPLIT_FAULT_INJECTED:AtomicBool=AtomicBool::new(false);
fn split_smoke_fixture(app:&tauri::AppHandle,url:&str)->bool{
    std::env::args().any(|a|a=="--minternet-supertab-render-smoke") &&
    url.starts_with("http://127.0.0.1:18764/pane-") &&
    super::visible_split(app).len()==4
}
fn split_smoke_white(app:&tauri::AppHandle,id:u32,url:&str){
    if !SPLIT_FAULT_INJECTED.load(Ordering::Acquire)||!split_smoke_fixture(app,url){return;}
    if let Ok(mut ids)=SPLIT_WHITE.get_or_init(||Mutex::new(std::collections::HashSet::new())).lock(){ids.insert(id);}
}
fn split_smoke_painted(app:&tauri::AppHandle,id:u32,url:&str){
    if !split_smoke_fixture(app,url){return;}
    let Some(view)=app.get_webview(&format!("tab-{id}"))else{return};
    let injected=SPLIT_FAULT_INJECTED.load(Ordering::Acquire);
    let _=view.eval_with_callback(r#"Boolean(document.readyState==='complete' && document.getElementById('minternet-fixture')?.textContent===('Minternet pane '+location.pathname.split('-').pop().split('.')[0]) && !document.getElementById('minternet-ci-split-mask'))"#,move|reply|{
        if reply.trim()!="true"{split_trace(id,"painted-dom-not-ready");return;}
        split_trace(id,"painted-dom-verified");
        if !injected{
            if let Ok(mut ids)=SPLIT_PAINTED.get_or_init(||Mutex::new(std::collections::HashSet::new())).lock(){ids.insert(id);}
        }else if SPLIT_WHITE.get().and_then(|m|m.lock().ok()).is_some_and(|ids|ids.contains(&id)){
            if let Ok(mut ids)=SPLIT_RECOVERED.get_or_init(||Mutex::new(std::collections::HashSet::new())).lock(){ids.insert(id);}
        }
    });
}
pub fn start_split_smoke(app:&tauri::AppHandle){
    let owner=app.clone();
    std::thread::spawn(move||{
        for _ in 0..65{
            std::thread::sleep(Duration::from_secs(1));
            let task=owner.clone();
            let _=owner.run_on_main_thread(move||{
                let ids=super::visible_split(&task);
                if ids.len()!=4{return;}
                let all_pages=task.state::<Mutex<super::Browser>>().lock().ok().map(|b|
                    b.tabs.iter().filter(|t|ids.contains(&t.id)).map(|t|(t.id,t.url.clone(),t.loading,t.view.is_some())).collect::<Vec<_>>()).unwrap_or_default();
                let pages=all_pages.iter().filter(|(_,_,loading,_)|!*loading).map(|(id,url,_,_)|(*id,url.clone())).collect::<Vec<_>>();
                let all_painted=SPLIT_PAINTED.get().and_then(|m|m.lock().ok()).is_some_and(|p|ids.iter().all(|id|p.contains(id)));
                if all_painted&&pages.len()==4&&!SPLIT_FAULT_INJECTED.swap(true,Ordering::AcqRel){
                    for (id,_) in &pages{
                        if let Some(view)=task.get_webview(&format!("tab-{id}")){
                            // An opaque white overlay reproduces the exact
                            // symptom while leaving the original DOM intact.
                            let _=view.eval(r#"(()=>{const m=document.createElement('div');m.id='minternet-ci-split-mask';m.style.cssText='position:fixed;inset:0;background:white;z-index:2147483647;pointer-events:none';document.documentElement.append(m)})()"#);
                        }
                    }
                }
                for (index,(id,url)) in pages.into_iter().enumerate(){
                    if let Some(view)=task.get_webview(&format!("tab-{id}")){
                        // A local fixture provides a genuine colored body.
                        // Do not manufacture a painted result in the probe.
                        super::native_surface::ensure_visible(&view);
                    }
                    schedule(&task,id,url,300+index as u64*350);
                }
                // Fixed numeric diagnostics, no URLs or page content. Make
                // the release gate report exactly which phase failed.
                let count=|set:&OnceLock<Mutex<std::collections::HashSet<u32>>>|
                    set.get().and_then(|m|m.lock().ok()).map(|p|ids.iter().filter(|id|p.contains(id)).count()).unwrap_or(0);
                let painted=count(&SPLIT_PAINTED);
                let white=count(&SPLIT_WHITE);
                let recovered=count(&SPLIT_RECOVERED);
                let trace=SPLIT_TRACE.get().and_then(|m|m.lock().ok());
                let diagnostics=all_pages.iter().map(|(id,_,loading,view)|
                    format!("pane={id} loading={loading} controller={view} phase={}",trace.as_ref().and_then(|m|m.get(id).copied()).unwrap_or("not-probed"))).collect::<Vec<_>>().join("; ");
                super::split_smoke_progress(ids.len(),painted,white,recovered,&diagnostics);
                if recovered==4{
                    super::split_smoke_pass();
                }
            });
        }
    });
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn invalid_png_is_not_a_white_page(){
        assert!(!fully_white(&[]));
        assert!(!fully_white(b"not an image"));
        assert_eq!(classify_preview(&[]),None);
        assert_eq!(classify_preview(b"not an image"),None);
    }
    fn sample_png(with_mark:bool)->Vec<u8>{
        let (width,height)=(300usize,220usize);
        let mut source=vec![255u8;width*height*3];
        if with_mark{
            for y in 30..100{
                for x in 50..200{
                    let i=(y*width+x)*3;
                    source[i]=15;source[i+1]=15;source[i+2]=15;
                }
            }
        }
        let mut output=Vec::new();
        {
            let mut encoder=png::Encoder::new(&mut output,width as u32,height as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer=encoder.write_header().unwrap();
            writer.write_image_data(&source).unwrap();
        }
        output
    }
    #[test]fn captured_compositor_pixels_classify_white_not_ordinary_pages(){
        assert!(fully_white(&sample_png(false)));
        assert!(!fully_white(&sample_png(true)));
    }
    #[test] fn white_screenshot_allows_windows_scrollbar_but_not_page_text(){
        assert!(fully_white(&sample_png(false)));
        assert!(!fully_white(&sample_png(true)));
        // The natural white mask can leave a narrow dark native scrollbar.
        let (width,height)=(600usize,400usize);
        let mut source=vec![255u8;width*height*3];
        for y in 0..height{
            for x in (width-10)..width{
                let i=(y*width+x)*3;
                source[i]=70;source[i+1]=70;source[i+2]=70;
            }
        }
        let mut output=Vec::new();
        {
            let mut encoder=png::Encoder::new(&mut output,width as u32,height as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer=encoder.write_header().unwrap();
            writer.write_image_data(&source).unwrap();
        }
        assert!(fully_white(&output));
    }
    #[test] fn repeated_white_frames_required_for_destructive_recovery(){
        let id=std::process::id();
        assert_eq!(white_seen(id,"https://a.example/",true),1);
        assert_eq!(white_seen(id,"https://a.example/",false),0);
        assert_eq!(white_seen(id,"https://a.example/",true),1);
        assert_eq!(white_seen(id,"https://a.example/",true),2);
        assert_eq!(white_seen(id,"https://b.example/",true),1);
    }
}
