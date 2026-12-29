//! Verify Windows' *actual* WebView2 child HWND and COM viewport. Tauri's
//! cached Webview::position/size can be correct while WebView2 displays an
//! offset, undersized white/black compositor rectangle.
#![cfg(windows)]
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND,POINT,RECT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, GetParent, SetWindowPos, IsWindowVisible, ShowWindow, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER,
};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller;

// Use only the operating system's elapsed-input clock. No keys, pointer
// positions, text, or site data are inspected. Chromium CapturePreview
// can force expensive raster/compositor synchronization, so background
// health probes must not compete with active typing, clicking or scrolling.
const PROBE_IDLE_MS:u32=2500;
fn idle_elapsed(now:u32,last:u32)->bool{
    let elapsed=now.wrapping_sub(last);
    // GetLastInputInfo's timestamp can be non-monotonic. Reject ambiguous
    // backward/future times, while allowing normal 32-bit tick rollover.
    elapsed>=PROBE_IDLE_MS&&elapsed<u32::MAX/2
}
pub fn input_idle()->bool{
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo,LASTINPUTINFO};
    use windows::Win32::System::SystemInformation::GetTickCount;
    let mut info=LASTINPUTINFO{cbSize:std::mem::size_of::<LASTINPUTINFO>() as u32,dwTime:0};
    if !unsafe{GetLastInputInfo(&mut info)}.as_bool(){return false;}
    idle_elapsed(unsafe{GetTickCount()},info.dwTime)
}
// [parent-client x, parent-client y, physical width, physical height]
type Bounds=[i32;4];

// Win32's live CLIENT rectangle, not the size Tauri last cached. After a
// portable EXE relaunch, a restored/maximized borderless window can settle
// to a new DPI and client size without a corresponding Tauri resize event.
pub fn parent_client_size(parent:isize)->Option<(u32,u32)>{
    if parent==0{return None;}
    let mut rect=RECT::default();
    unsafe{GetClientRect(HWND(parent as _),&mut rect)}.ok()?;
    let width=rect.right-rect.left;
    let height=rect.bottom-rect.top;
    if width<64||height<64{return None;}
    Some((width as u32,height as u32))
}

// During the Windows pointer-driven modal move/size loop, avoid native
// HWND and COM recovery nudges; Tauri's normal live bounds updates continue.
pub fn in_move_size(parent:isize)->bool{
    use windows::Win32::UI::WindowsAndMessaging::{
        GetGUIThreadInfo,GetWindowThreadProcessId,GUITHREADINFO,GUI_INMOVESIZE,
    };
    let hwnd=HWND(parent as _);
    let thread=unsafe{GetWindowThreadProcessId(hwnd,None)};
    if thread==0{return false;}
    let mut info=GUITHREADINFO{cbSize:std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()};
    unsafe{GetGUIThreadInfo(thread,&mut info)}.is_ok()
        && info.flags.contains(GUI_INMOVESIZE) && info.hwndMoveSize==hwnd
}

fn actual(hwnd:HWND,parent:HWND)->Option<Bounds>{
    let mut rect=RECT::default();
    if unsafe{GetWindowRect(hwnd,&mut rect)}.is_err(){return None;}
    let mut point=POINT{x:rect.left,y:rect.top};
    if !unsafe{ScreenToClient(parent,&mut point)}.as_bool(){return None;}
    Some([point.x,point.y,rect.right-rect.left,rect.bottom-rect.top])
}
fn different(a:Bounds,b:Bounds)->bool{
    a.iter().zip(b.iter()).any(|(v,w)|(v-w).abs()>3)
}

fn correct(hwnd:HWND,parent:HWND,controller:&ICoreWebView2Controller,
           wanted:Bounds)->bool{
    let [x,y,w,h]=wanted;
    if w<1||h<1||hwnd==parent{return false;}
    // Coordinates are relative to the actual immediate parent. Never
    // resize a top-level window or another nested controller as a pane.
    if unsafe{GetParent(hwnd)}.ok()!=Some(parent){return false;}
    let mut fixed=false;
    let mut host_moved=false;
    let mut viewport_resized=false;
    // WRY's container HWND and WebView2 controller have separate rectangles.
    // Comparing only Tauri's logical geometry misses both types of drift.
    if actual(hwnd,parent).is_some_and(|found|different(found,wanted)){
        if unsafe{SetWindowPos(hwnd,None,x,y,w,h,SWP_NOACTIVATE|SWP_NOZORDER)}.is_ok(){
            fixed=true;host_moved=true;
        }
    }
    let mut viewport=RECT::default();
    if unsafe{controller.Bounds(&mut viewport)}.is_ok(){
        let current=[viewport.left,viewport.top,
            viewport.right-viewport.left,viewport.bottom-viewport.top];
        let desired=[0,0,w,h];
        if different(current,desired){
            if unsafe{controller.SetBounds(RECT{
                left:0,top:0,right:w,bottom:h,
            })}.is_ok(){fixed=true;viewport_resized=true;}
        }
    }
    // Changing only the HWND position does not necessarily regenerate the
    // DirectComposition surface. Rebind with a single 1px bounds nudge then
    // restore the exact viewport. Only on a verified native host drift:
    // healthy sites never receive periodic resize flashes.
    if host_moved && !viewport_resized && w>16 && h>16{
        let _=unsafe{controller.SetBounds(RECT{
            left:0,top:0,right:w-1,bottom:h
        })};
        let _=unsafe{controller.SetBounds(RECT{
            left:0,top:0,right:w,bottom:h
        })};
    }
    if fixed{
        // WebView2's compositor needs an ancestor-position notification after
        // the *actual* native rect changes. No hide/show, reload, or new profile.
        let _=unsafe{controller.NotifyParentWindowPositionChanged()};
    }
    fixed
}

pub fn verify(view:&tauri::Webview,parent:isize,wanted:Bounds){
    if parent==0{return;}
    let _=view.with_webview(move|native|{
        let controller=native.controller();
        let mut hwnd=HWND::default();
        if unsafe{controller.ParentWindow(&mut hwnd)}.is_ok(){
            let _=correct(hwnd,HWND(parent as _),&controller,wanted);
        }
    });
}

/// Raise a trusted split handle above its sibling website windows without
/// activating it or changing the user's focused webpage.
pub fn raise_split_control(view:&tauri::Webview){
    use windows::Win32::UI::WindowsAndMessaging::{HWND_TOP,SWP_NOMOVE,SWP_NOSIZE};
    let _=view.with_webview(|native|{
        let mut hwnd=HWND::default();
        if unsafe{native.controller().ParentWindow(&mut hwnd)}.is_ok()
            && unsafe{GetParent(hwnd)}.is_ok(){
            let _=unsafe{SetWindowPos(hwnd,Some(HWND_TOP),0,0,0,0,SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOSIZE)};
        }
    });
}

/// A cached "shown" label does not prove its controller remains visible.
/// WebView2 can reset IsVisible after a renderer/browser process failure or
/// child re-parent. Repair only a false state; don't repeatedly toggle healthy
/// controllers (which would cause white flashes).
fn correct_visibility(controller:&ICoreWebView2Controller)->bool{
    let mut visible=BOOL::default();
    if unsafe{controller.IsVisible(&mut visible)}.is_err(){return false;}
    if visible.as_bool(){return false;}
    if unsafe{controller.SetIsVisible(true)}.is_err(){return false;}
    // A restored HWND may have a stale DirectComposition surface.
    let _=unsafe{controller.NotifyParentWindowPositionChanged()};
    true
}

/// Explicit user-initiated non-destructive compositor reset. A persistent
/// white pane can have *correct* reported geometry while the underlying
/// DirectComposition texture is stale; NotifyParentWindowPositionChanged
/// alone does not necessarily invalidate it.
pub fn force_compositor_rebind(view:&tauri::Webview){
    let _=view.with_webview(|native|{
        let controller=native.controller();
        let mut original=RECT::default();
        if unsafe{controller.Bounds(&mut original)}.is_err(){return;}
        let w=original.right-original.left;
        let h=original.bottom-original.top;
        if w<32||h<32{return;}
        let nudge=RECT{
            left:original.left,top:original.top,
            right:original.right-1,bottom:original.bottom
        };
        if unsafe{controller.SetBounds(nudge)}.is_ok(){
            let _=unsafe{controller.SetBounds(original)};
        }
        let _=unsafe{controller.NotifyParentWindowPositionChanged()};
    });
}

pub fn ensure_visible(view:&tauri::Webview){
    let _=view.with_webview(|native|{
        let controller=native.controller();
        let mut hwnd=HWND::default();
        // IsVisible is a COM flag, not the Win32 host's visibility.
        // Both must be visible for a page to reach the actual window.
        if unsafe{controller.ParentWindow(&mut hwnd)}.is_ok()
            && !unsafe{IsWindowVisible(hwnd)}.as_bool(){
            let _=unsafe{ShowWindow(hwnd,SW_SHOWNOACTIVATE)};
        }
        correct_visibility(&controller);
    });
}

/// CI deliberately corrupts both HWND and controller bounds, then proves
/// they are repaired while the original WebView2 controller remains alive.
pub fn smoke(view:&tauri::Webview,parent:isize,wanted:Bounds){
    if parent==0{return;}
    let _=view.with_webview(move|native|{
        let controller=native.controller();
        let mut hwnd=HWND::default();
        let ok=if unsafe{controller.ParentWindow(&mut hwnd)}.is_ok(){
            let expected_parent=HWND(parent as _);
            let bad=[
                wanted[0]+192,wanted[1]+112,
                (wanted[2]-350).max(100),(wanted[3]-250).max(100),
            ];
            let moved=unsafe{SetWindowPos(
                hwnd,None,bad[0],bad[1],bad[2],bad[3],
                SWP_NOACTIVATE|SWP_NOZORDER)}.is_ok();
            let viewport_changed=unsafe{controller.SetBounds(RECT{
                left:0,top:0,right:bad[2],bottom:bad[3],
            })}.is_ok();
            let was_wrong=actual(hwnd,expected_parent)
                .is_some_and(|now|different(now,wanted));
            let corrected=correct(hwnd,expected_parent,&controller,wanted);
            let host_right=actual(hwnd,expected_parent)
                .is_some_and(|now|!different(now,wanted));
            let mut inner=RECT::default();
            let viewport_right=unsafe{controller.Bounds(&mut inner)}.is_ok()
                && !different([inner.left,inner.top,
                    inner.right-inner.left,inner.bottom-inner.top],
                    [0,0,wanted[2],wanted[3]]);
            // CI reproduces the other startup failure: a geometrically
            // valid controller that WebView2 unexpectedly marks invisible.
            let hidden=unsafe{controller.SetIsVisible(false)}.is_ok();
            let mut invisible=BOOL::default();
            let observed_hidden=unsafe{controller.IsVisible(&mut invisible)}.is_ok()
                && !invisible.as_bool();
            let restored=correct_visibility(&controller);
            let mut visible_again=BOOL::default();
            let visible=unsafe{controller.IsVisible(&mut visible_again)}.is_ok()
                && visible_again.as_bool();
            moved&&viewport_changed&&was_wrong&&corrected&&host_right&&viewport_right
                &&hidden&&observed_hidden&&restored&&visible
        }else{false};
        let marker=std::env::temp_dir().join(format!(
            "minternet-native-surface-{}.{}",
            std::process::id(),if ok{"ok"}else{"failed"}));
        let _=std::fs::write(marker,if ok{
            "PASS: actual WebView2 child HWND and controller corrected without navigation"
        }else{
            "FAIL: real Win32/WebView2 native child and controller bounds not corrected"
        });
    });
}

// Executable CI smoke: simulate the user's white WebView2 rectangle AFTER
// all one-shot startup passes have finished. The watchdog must correct both
// the real native host HWND and the COM controller WITHOUT a direct repair
// call, navigation, or clearing profile data.
pub fn watchdog_disturb(view:&tauri::Webview,parent:isize,wanted:Bounds){
    if parent==0{return;}
    let _=view.with_webview(move|native|{
        let controller=native.controller();
        let mut hwnd=HWND::default();
        let mut success=false;
        if unsafe{controller.ParentWindow(&mut hwnd)}.is_ok(){
            let bad=[
                wanted[0]+163,wanted[1]+81,
                (wanted[2]-310).max(100),(wanted[3]-160).max(100)
            ];
            success=unsafe{SetWindowPos(
                hwnd,None,bad[0],bad[1],bad[2],bad[3],
                SWP_NOACTIVATE|SWP_NOZORDER)}.is_ok() &&
                unsafe{controller.SetBounds(RECT{
                    left:0,top:0,right:bad[2],bottom:bad[3]})}.is_ok() &&
                actual(hwnd,HWND(parent as _))
                    .is_some_and(|now|different(now,wanted));
        }
        let marker=std::env::temp_dir().join(format!(
            "minternet-watchdog-disturbed-{}.{}",
            std::process::id(),if success{"ok"}else{"failed"}));
        let _=std::fs::write(marker,if success{
            "PASS: corrupted native child after startup without invoking repair"
        }else{"FAIL: could not corrupt real native child"});
    });
}
pub fn watchdog_check(view:&tauri::Webview,parent:isize,wanted:Bounds){
    if parent==0{return;}
    let _=view.with_webview(move|native|{
        let controller=native.controller();
        let mut hwnd=HWND::default();
        let ok=if unsafe{controller.ParentWindow(&mut hwnd)}.is_ok(){
            let host_ok=actual(hwnd,HWND(parent as _))
                .is_some_and(|now|!different(now,wanted));
            let mut rect=RECT::default();
            let viewport_ok=unsafe{controller.Bounds(&mut rect)}.is_ok() &&
                !different([rect.left,rect.top,rect.right-rect.left,
                    rect.bottom-rect.top],[0,0,wanted[2],wanted[3]]);
            let mut visible=BOOL::default();
            let visible_ok=unsafe{controller.IsVisible(&mut visible)}.is_ok()
                && visible.as_bool();
            host_ok&&viewport_ok&&visible_ok
        }else{false};
        let marker=std::env::temp_dir().join(format!(
            "minternet-watchdog-{}.{}",
            std::process::id(),if ok{"ok"}else{"failed"}));
        let _=std::fs::write(marker,if ok{
            "PASS: background watchdog autonomously repaired displaced WebView2 child and COM viewport"
        }else{
            "FAIL: background watchdog did not restore real child and COM viewport"
        });
    });
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn periodic_capture_requires_quiet_input_and_sane_wrapped_ticks(){
        assert!(!idle_elapsed(3499,1000));
        assert!(idle_elapsed(3500,1000));
        assert!(!idle_elapsed(1000,1100));
        assert!(idle_elapsed(2000,u32::MAX-2000));
    }
    #[test]
    fn detects_displaced_and_undersized_compositor_without_false_positives(){
        assert!(different([192,192,1200,800],[0,80,1600,1000]));
        assert!(!different([0,80,1600,1000],[0,80,1600,1000]));
        assert!(!different([1,81,1601,999],[0,80,1600,1000]));
    }
}
