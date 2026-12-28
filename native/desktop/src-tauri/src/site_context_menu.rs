// Browser-native page context menus presented in Minternet's own UI.
//
// WebView2 supplies *context-specific* command IDs, including image bitmap
// clipboard copy, image save, link, selection, editing, spellcheck, media,
// document, and extension commands. We forward the actual menu tree instead
// of guessing actions from a URL or reimplementing clipboard formats.
// SelectedCommandId + GetDeferral/Complete executes the selected action in
// the originating page and frame, including blob/data images and iframes.
#[cfg(windows)]
mod windows_menu {
    use std::{
        cell::RefCell,
        collections::HashSet,
        sync::atomic::{AtomicU64,Ordering},
        time::Duration,
    };
    use tauri::{AppHandle,Emitter,Manager};
    use windows::core::{BOOL,Interface,PWSTR};
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Com::CoTaskMemFree;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_11, ICoreWebView2ContextMenuItemCollection,
        ICoreWebView2ContextMenuRequestedEventArgs,ICoreWebView2Deferral,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU,
        COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_PAGE,
        COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_IMAGE,
        COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_SELECTED_TEXT,
        COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_AUDIO,
        COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_VIDEO,
    };
    use serde_json::{Value,json};

    // COM interface pointers are apartment-bound (!Send/!Sync). Tauri's main
    // thread owns the controller and the deferral; never put them in a Mutex
    // or send them to a background thread.
    struct Pending {
        tab_id:u32,
        request_id:u64,
        args:ICoreWebView2ContextMenuRequestedEventArgs,
        deferral:ICoreWebView2Deferral,
        allowed:HashSet<i32>,
    }
    thread_local! {
        static CURRENT:RefCell<Option<Pending>>=const {RefCell::new(None)};
    }
    static NEXT_REQUEST:AtomicU64=AtomicU64::new(1);

    fn complete(pending:Pending, selected:Option<i32>){
        if let Some(id)=selected.filter(|id|pending.allowed.contains(id)){
            let _=unsafe{pending.args.SetSelectedCommandId(id)};
        }
        let _=unsafe{pending.args.SetHandled(true)};
        let _=unsafe{pending.deferral.Complete()};
    }
    fn clear(){
        CURRENT.with(|slot|{
            if let Some(previous)=slot.borrow_mut().take(){complete(previous,None);}
        });
    }

    // Invoked on the main WebView2 UI apartment by browser_action. The
    // monotonically increasing request ID prevents stale click handlers from
    // executing commands for a *different* right-click target.
    pub(super) fn select(app:&AppHandle,tab_id:u32,request_id:u64,
                         command_id:Option<i32>)->Result<(),String>{
        if request_id==0{return Err("Invalid context request".into());}
        let handle=app.clone();
        handle.run_on_main_thread(move||{
            CURRENT.with(|slot|{
                let matching=slot.borrow().as_ref()
                    .is_some_and(|p|p.tab_id==tab_id&&p.request_id==request_id);
                if matching{
                    if let Some(p)=slot.borrow_mut().take(){complete(p,command_id);}
                }
            });
        }).map_err(|e|format!("Cannot execute WebView2 context action: {e}"))
    }

    fn read_string<F>(get:F)->String
    where F:FnOnce(*mut PWSTR)->windows::core::Result<()> {
        let mut ptr=PWSTR::null();
        if get(&mut ptr).is_err(){return String::new();}
        let value=unsafe{ptr.to_string().unwrap_or_default()};
        if !ptr.is_null(){unsafe{CoTaskMemFree(Some(ptr.0 as *const _));}}
        value
    }

    fn item_tree(items:&ICoreWebView2ContextMenuItemCollection,
                 allowed:&mut HashSet<i32>,depth:u8,tor:bool)->Vec<Value>{
        if depth>8{return vec![];}
        let mut count=0u32;
        if (unsafe{items.Count(&mut count)}).is_err(){return vec![];}
        let mut entries=Vec::new();
        for index in 0..count.min(160){
            let Ok(item)=(unsafe{items.GetValueAtIndex(index)})else{continue};
            let mut kind=COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND;
            if (unsafe{item.Kind(&mut kind)}).is_err(){continue;}
            if kind==COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR{
                entries.push(json!({"separator":true}));
                continue;
            }
            let label=read_string(|p|unsafe{item.Label(p)});
            let name=read_string(|p|unsafe{item.Name(p)});
            let shortcut=read_string(|p|unsafe{item.ShortcutKeyDescription(p)});
            let mut enabled=BOOL::default();
            let _=unsafe{item.IsEnabled(&mut enabled)};
            let mut checked=BOOL::default();
            let _=unsafe{item.IsChecked(&mut checked)};
            if kind==COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU{
                let children=unsafe{item.Children()}.ok()
                    .map(|items|item_tree(&items,allowed,depth+1,tor))
                    .unwrap_or_default();
                if !children.is_empty(){
                    entries.push(json!({
                        "text":label,"name":name,"items":children,
                        "enabled":enabled.as_bool()
                    }));
                }
            }else{
                // Native context actions can open external browsers, launch
                // search/translation or hand the address to another service.
                // Tor permits only known local editor operations. All link
                // navigation goes through the trusted Tor-aware route.
                if tor&&!matches!(name.to_ascii_lowercase().as_str(),
                    "copy"|"copymenu"|"copyselection"|"copylink"|"cut"|"paste"|"selectall"|"undo"|"redo"){continue;}
                let mut command_id=-1i32;
                if (unsafe{item.CommandId(&mut command_id)}).is_err(){continue;}
                if command_id<0{continue;}
                if enabled.as_bool(){allowed.insert(command_id);}
                entries.push(json!({
                    "text":label,"name":name,"shortcut":shortcut,
                    "commandId":command_id,
                    "enabled":enabled.as_bool(),"checked":checked.as_bool()
                }));
            }
        }
        // Browser core occasionally supplies separator-only menus. Trim them
        // before the UI sees the list, keeping menu layout consistent.
        while entries.first().is_some_and(|x|x.get("separator")==Some(&json!(true))){
            entries.remove(0);
        }
        while entries.last().is_some_and(|x|x.get("separator")==Some(&json!(true))){
            entries.pop();
        }
        entries
    }

    // Stable WebView2 exposes some spellcheck commands with only the generic
    // label "Spellcheck". Those command IDs *do* apply real suggestions, but
    // displaying generic text misleads the user about which word will replace
    // the misspelling. In that case let Chromium render its native spelling
    // suggestions rather than presenting fabricated or unlabeled corrections.
    fn looks_like_spellcheck(value:&str)->bool{
        // Name can be "spellCheck", "spellcheck", or entirely empty;
        // Label may be empty even when the command applies a real correction.
        let compact=value.trim().chars()
            .filter(|ch|!ch.is_whitespace()&&*ch!='-'&&*ch!='_')
            .flat_map(|ch|ch.to_lowercase()).collect::<String>();
        compact=="spellcheck"
    }
    #[cfg(test)]
    mod spelling_detection_tests {
        use super::looks_like_spellcheck;
        #[test]
        fn command_name_only_when_label_is_missing() {
            // Regression for three entries shown literally as "spellcheck".
            assert!(looks_like_spellcheck("spellCheck"));
            assert!(looks_like_spellcheck("spellcheck"));
            assert!(looks_like_spellcheck(" Spell check "));
            assert!(looks_like_spellcheck("spell_check"));
            assert!(looks_like_spellcheck("spell-check"));
            assert!(!looks_like_spellcheck(""));
            assert!(!looks_like_spellcheck("recommended"));
            assert!(!looks_like_spellcheck("addToDictionary"));
        }
    }

    fn has_generic_spellcheck(items:&ICoreWebView2ContextMenuItemCollection,depth:u8)->bool{
        if depth>8{return false;}
        let mut count=0u32;
        if (unsafe{items.Count(&mut count)}).is_err(){return false;}
        for index in 0..count.min(160){
            let Ok(item)=(unsafe{items.GetValueAtIndex(index)})else{continue};
            let name=read_string(|p|unsafe{item.Name(p)});
            let label=read_string(|p|unsafe{item.Label(p)});
            // Either field alone is sufficient. The previous AND check
            // missed the exact problem reported: an empty Label and a
            // "spellcheck" Name, yielding three indistinguishable entries.
            if looks_like_spellcheck(&name)||looks_like_spellcheck(&label){
                return true;
            }
            if let Ok(children)=unsafe{item.Children()}{
                if has_generic_spellcheck(&children,depth+1){return true;}
            }
        }
        false
    }

    pub(super) fn attach(app:&AppHandle,id:u32,view:&tauri::Webview){
        let handle=app.clone();
        let tor=app.state::<std::sync::Mutex<super::super::Browser>>().lock().ok()
            .and_then(|browser|browser.tabs.iter().find(|tab|tab.id==id).map(|tab|tab.tor))
            .unwrap_or(true);
        let _=view.with_webview(move |native|{
            let Ok(core)=(unsafe{native.controller().CoreWebView2()})else{return};
            let Ok(ext)=core.cast::<ICoreWebView2_11>()else{return};
            let handler=webview2_com::ContextMenuRequestedEventHandler::create(Box::new(move |_,args|{
                let Some(args)=args else{return Ok(())};
                // A stable WebView2 spellcheck command can be named
                // "Spellcheck" instead of its recommended replacement word.
                // Only in that case use the genuine browser spellcheck menu,
                // which knows the suggestion text and keeps editor focus.
                // Other context menus still use Minternet's custom surface.
                clear();
                if !tor && unsafe{args.MenuItems()}.ok()
                    .is_some_and(|items|has_generic_spellcheck(&items,0)){
                    // The stable SDK does not expose correction text. Let
                    // Chromium own this specific menu rather than claiming
                    // the word "spellcheck" is a replacement suggestion.
                    // We do NOT set Handled(true) or take a deferral.
                    let _=unsafe{args.SetHandled(false)};
                    return Ok(());
                }
                let _=unsafe{args.SetHandled(true)};
                let request_id=NEXT_REQUEST.fetch_add(1,Ordering::Relaxed);
                let mut point=POINT::default();
                let _=unsafe{args.Location(&mut point)};
                let mut href=String::new();
                let mut source=String::new();
                let mut selection=String::new();
                let mut page=String::new();
                let mut editable=false;
                let mut target_kind="page";
                if let Ok(target)=unsafe{args.ContextMenuTarget()}{
                    let mut kind=COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_PAGE;
                    if (unsafe{target.Kind(&mut kind)}).is_ok(){
                        target_kind=if kind==COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_IMAGE{"image"}
                        else if kind==COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_VIDEO{"video"}
                        else if kind==COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_AUDIO{"audio"}
                        else if kind==COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_SELECTED_TEXT{"selection"}
                        else {"page"};
                    }
                    let mut flag=BOOL::default();
                    if (unsafe{target.HasLinkUri(&mut flag)}).is_ok()&&flag.as_bool(){
                        href=read_string(|p|unsafe{target.LinkUri(p)});
                    }
                    flag=BOOL::default();
                    if (unsafe{target.HasSourceUri(&mut flag)}).is_ok()&&flag.as_bool(){
                        source=read_string(|p|unsafe{target.SourceUri(p)});
                    }
                    flag=BOOL::default();
                    if (unsafe{target.HasSelection(&mut flag)}).is_ok()&&flag.as_bool(){
                        selection=read_string(|p|unsafe{target.SelectionText(p)});
                    }
                    page=read_string(|p|unsafe{target.PageUri(p)});
                    flag=BOOL::default();
                    if (unsafe{target.IsEditable(&mut flag)}).is_ok(){editable=flag.as_bool();}
                }
                let mut allowed=HashSet::new();
                let entries=unsafe{args.MenuItems()}.ok()
                    .map(|items|item_tree(&items,&mut allowed,0,tor))
                    .unwrap_or_default();
                let Ok(deferral)=(unsafe{args.GetDeferral()})else{
                    // No deferral: don't emit a menu whose actions cannot run.
                    return Ok(());
                };
                CURRENT.with(|slot|{
                    *slot.borrow_mut()=Some(Pending{
                        tab_id:id,request_id,args:args.clone(),deferral,allowed
                    });
                });
                let scale=handle.get_window("main")
                    .and_then(|window|window.scale_factor().ok()).unwrap_or(1.0)
                    .max(0.1);
                // WebView2 Location is relative to the *clicked webview*, not
                // to the containing window. Its origin can be shifted both
                // vertically AND horizontally (for example in split view).
                // Query the actual child position instead of assuming x=0
                // and a fixed toolbar height.
                let (origin_x,origin_y)=handle.get_webview(&format!("tab-{id}"))
                    .and_then(|view|view.position().ok())
                    .map(|pos|(pos.x as f64/scale,pos.y as f64/scale))
                    .unwrap_or((0.0,super::super::chrome_top(&handle)));
                let result=handle.emit_to("chrome","minternet:site-context",json!({
                    "tabId":id,"requestId":request_id,
                    "x":(origin_x+point.x as f64/scale).max(0.0),
                    "y":(origin_y+point.y as f64/scale).max(0.0),
                    "kind":target_kind,"nativeItems":entries,"tor":tor,
                    "linkUrl":href.chars().take(4000).collect::<String>(),
                    "sourceUrl":source.chars().take(4000).collect::<String>(),
                    "selection":selection.chars().take(2048).collect::<String>(),
                    "pageUrl":page.chars().take(4000).collect::<String>(),
                    "editable":editable
                }));
                if result.is_err(){clear();return Ok(());}
                // A renderer crash or discarded menu must never leave a live
                // site waiting indefinitely on a WebView2 context deferral.
                let watchdog=handle.clone();
                std::thread::spawn(move||{
                    std::thread::sleep(Duration::from_secs(45));
                    let app=watchdog.clone();
                    let _=watchdog.run_on_main_thread(move||{
                        CURRENT.with(|slot|{
                            let matching=slot.borrow().as_ref()
                                .is_some_and(|p|p.request_id==request_id);
                            if matching{
                                if let Some(p)=slot.borrow_mut().take(){complete(p,None);}
                                let _=app.emit_to("chrome","minternet:site-context-expired",
                                    json!({"requestId":request_id}));
                            }
                        });
                    });
                });
                Ok(())
            }));
            let mut token=0i64;
            let _=unsafe{ext.add_ContextMenuRequested(&handler,&mut token)};
        });
    }
}

#[cfg(windows)]
pub fn attach(app:&tauri::AppHandle,id:u32,view:&tauri::Webview){
    windows_menu::attach(app,id,view);
}
#[cfg(windows)]
pub fn select(app:&tauri::AppHandle,tab_id:u32,request_id:u64,
              command_id:Option<i32>)->Result<(),String>{
    windows_menu::select(app,tab_id,request_id,command_id)
}
#[cfg(not(windows))]
pub fn attach(_app:&tauri::AppHandle,_id:u32,_view:&tauri::Webview){}
#[cfg(not(windows))]
pub fn select(_app:&tauri::AppHandle,_tab_id:u32,_request_id:u64,
              _command_id:Option<i32>)->Result<(),String>{
    Err("Native context actions require WebView2 on Windows".into())
}
