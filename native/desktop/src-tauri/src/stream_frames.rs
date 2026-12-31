// Windows browser-host frame access. Only a fixed media operation from trusted
// browser chrome reaches a frame, not arbitrary IPC or a webpage script bridge.
// COM frame objects remain on the WebView2 STA; handles crossing threads are
// opaque numeric tokens tied to a native frame and navigation generation.
use std::sync::mpsc;
use tauri::Webview;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameRef { pub id:u64, pub generation:u64 }
pub(super) type Reply = (FrameRef,String);

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{cell::{Cell,RefCell},collections::HashMap,rc::{Rc,Weak},sync::atomic::{AtomicU64,Ordering}};
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::{ICoreWebView2_4,ICoreWebView2Frame,ICoreWebView2Frame2,ICoreWebView2Frame7},
        FrameCreatedEventHandler,FrameChildFrameCreatedEventHandler,FrameDestroyedEventHandler,
        FrameNavigationStartingEventHandler,FrameDOMContentLoadedEventHandler,ExecuteScriptCompletedHandler
    };
    use windows::core::{Interface,BOOL,HSTRING};
    const MAX_PER_VIEW:usize=32;
    const MAX_TOTAL:usize=256;
    const MAX_REPLY:usize=3*1024*1024;
    static NEXT:AtomicU64=AtomicU64::new(1);
    struct Entry {label:String,id:u64,epoch:Rc<Cell<u64>>,frame:ICoreWebView2Frame2}
    thread_local!{
        static FRAMES:RefCell<Vec<Entry>>=const{RefCell::new(Vec::new())};
        // Keep only weak references here; each native view owns its level.
        // This is not a website-facing bridge and cannot issue arbitrary scripts.
        static AUDIO_LEVELS:RefCell<HashMap<String,Weak<Cell<f64>>>>=RefCell::new(HashMap::new());
    }
    fn apply_audio(frame:&ICoreWebView2Frame2,ratio:f64){
        let script=HSTRING::from(format!("window.__minternetAudioGain?.setLevel({ratio});"));
        let handler=ExecuteScriptCompletedHandler::create(Box::new(|_,_|Ok(())));
        // The callback intentionally discards all page data.
        let _=unsafe{frame.ExecuteScript(&script,&handler)};
    }
    fn register(label:&str,frame:ICoreWebView2Frame,depth:u8,volume:Rc<Cell<f64>>){
        if depth>8{return;}
        let capacity=FRAMES.with(|r|{let r=r.borrow();r.len()<MAX_TOTAL&&r.iter().filter(|e|e.label==label).count()<MAX_PER_VIEW});
        if !capacity{return;}
        let Ok(frame2)=frame.cast::<ICoreWebView2Frame2>()else{return;};
        let id=NEXT.fetch_add(1,Ordering::Relaxed);
        let epoch=Rc::new(Cell::new(0u64));
        let nav_epoch=epoch.clone();
        let nav=FrameNavigationStartingEventHandler::create(Box::new(move|_,_|{
            nav_epoch.set(nav_epoch.get().wrapping_add(1));Ok(())
        }));
        let mut nav_token=0;
        if unsafe{frame2.add_NavigationStarting(&nav,&mut nav_token)}.is_err(){return;}
        let destroyed=FrameDestroyedEventHandler::create(Box::new(move|_,_|{
            FRAMES.with(|r|r.borrow_mut().retain(|e|e.id!=id));Ok(())
        }));
        let mut destroyed_token=0;
        if unsafe{frame.add_Destroyed(&destroyed,&mut destroyed_token)}.is_err(){
            let _=unsafe{frame2.remove_NavigationStarting(nav_token)};return;
        }
        FRAMES.with(|r|r.borrow_mut().push(Entry{label:label.to_owned(),id,epoch,frame:frame2}));
        // Every new document receives the latest toolbar level, even when
        // navigating an existing iframe or adding one after the slider moved.
        // The pinned webview2-com binding models NavigationCompleted as a
        // one-shot completed callback. DOMContentLoaded is a reusable event
        // callback and fires after the initialization script on every document.
        let frame_volume=volume.clone();
        let loaded=FrameDOMContentLoadedEventHandler::create(Box::new(move|sender,_|{
            if let Some(sender)=sender{if let Ok(frame)=sender.cast::<ICoreWebView2Frame2>(){
                apply_audio(&frame,frame_volume.get());
            }}
            Ok(())
        }));
        let mut loaded_token=0;
        let frame2=frame.cast::<ICoreWebView2Frame2>().ok();
        if let Some(ref frame2)=frame2{
            let _=unsafe{frame2.add_DOMContentLoaded(&loaded,&mut loaded_token)};
        }
        // Recent WebView2 versions expose direct child frames recursively.
        // Older runtimes still support first-level embedded media.
        if let Ok(child_api)=frame.cast::<ICoreWebView2Frame7>(){
            let label=label.to_owned();
            let child=FrameChildFrameCreatedEventHandler::create(Box::new(move|_,args|{
                if let Some(args)=args{if let Ok(frame)=unsafe{args.Frame()}{register(&label,frame,depth+1,volume.clone());}}
                Ok(())
            }));
            let mut token=0;
            let _=unsafe{child_api.add_FrameCreated(&child,&mut token)};
        }
    }
    pub(crate) fn attach(view:&Webview,ratio:f64){
        let label=view.label().to_owned();
        let _=view.with_webview(move|native|{
            FRAMES.with(|r|r.borrow_mut().retain(|e|e.label!=label));
            let Ok(core)=(unsafe{native.controller().CoreWebView2()})else{return;};
            let Ok(api)=core.cast::<ICoreWebView2_4>()else{return;};
            let volume=Rc::new(Cell::new(ratio));
            AUDIO_LEVELS.with(|levels|{
                let mut levels=levels.borrow_mut();
                levels.retain(|_,level|level.strong_count()>0);
                levels.insert(label.clone(),Rc::downgrade(&volume));
            });
            let events=FrameCreatedEventHandler::create(Box::new(move|_,args|{
                if let Some(args)=args{if let Ok(frame)=unsafe{args.Frame()}{register(&label,frame,0,volume.clone());}}
                Ok(())
            }));
            let mut token=0;
            let _=unsafe{api.add_FrameCreated(&events,&mut token)};
        });
    }
    pub(crate) fn set_volume(view:&Webview,ratio:f64){
        let label=view.label().to_owned();
        let _=view.with_webview(move|_|{
            if let Some(level)=AUDIO_LEVELS.with(|levels|levels.borrow().get(&label).and_then(Weak::upgrade)){
                level.set(ratio);
                let selected=FRAMES.with(|r|r.borrow().iter().filter(|e|e.label==label).cloned().collect::<Vec<_>>());
                for e in selected{apply_audio(&e.frame,ratio);}
            }
        });
    }
    fn dispatch(entry:Entry,handle:FrameRef,script:String,tx:mpsc::Sender<Reply>){
        if entry.epoch.get()!=handle.generation{return;}
        let mut destroyed=BOOL::default();
        if unsafe{entry.frame.IsDestroyed(&mut destroyed)}.is_err()||destroyed.as_bool(){return;}
        let epoch=entry.epoch.clone();
        let handler=ExecuteScriptCompletedHandler::create(Box::new(move|result,raw|{
            // Do not deliver data from a replaced or destroyed document.
            let current=FRAMES.with(|r|r.borrow().iter().any(|e|e.id==handle.id&&e.epoch.get()==handle.generation));
            if result.is_ok()&&current&&epoch.get()==handle.generation&&raw.len()<=MAX_REPLY{
                let _=tx.send((handle,raw));
            }
            Ok(())
        }));
        let _=unsafe{entry.frame.ExecuteScript(&HSTRING::from(script),&handler)};
    }
    impl Clone for Entry{
        fn clone(&self)->Self{Self{label:self.label.clone(),id:self.id,epoch:self.epoch.clone(),frame:self.frame.clone()}}
    }
    pub(crate) fn probe(view:&Webview,script:String)->mpsc::Receiver<Reply>{
        let label=view.label().to_owned();let (tx,rx)=mpsc::channel();
        let _=view.with_webview(move|_|{
            let selected=FRAMES.with(|r|r.borrow().iter().filter(|e|e.label==label).cloned().collect::<Vec<_>>());
            for e in selected{let id=FrameRef{id:e.id,generation:e.epoch.get()};dispatch(e,id,script.clone(),tx.clone());}
        });
        rx
    }
    pub(crate) fn execute(view:&Webview,handle:FrameRef,script:String)->mpsc::Receiver<Reply>{
        let label=view.label().to_owned();let (tx,rx)=mpsc::channel();
        let _=view.with_webview(move|_|{
            let entry=FRAMES.with(|r|r.borrow().iter().find(|e|e.label==label&&e.id==handle.id&&e.epoch.get()==handle.generation).cloned());
            if let Some(e)=entry{dispatch(e,handle,script,tx);}
        });
        rx
    }
}

#[cfg(windows)]
pub(super) use platform::{attach,probe,execute,set_volume};
#[cfg(not(windows))]
pub(super) fn attach(_: &Webview,_:f64){}
#[cfg(not(windows))]
pub(super) fn set_volume(_: &Webview,_:f64){}
#[cfg(not(windows))]
pub(super) fn probe(_: &Webview,_:String)->mpsc::Receiver<Reply>{mpsc::channel().1}
#[cfg(not(windows))]
pub(super) fn execute(_: &Webview,_:FrameRef,_:String)->mpsc::Receiver<Reply>{mpsc::channel().1}
