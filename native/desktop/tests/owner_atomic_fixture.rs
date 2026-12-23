//! Reviewed stdlib-only child, fixed synthetic protocol, no network/profile/file
//! operations, no shell or child spawning. Win32 SetEvent is used only to probe
//! the deliberately unrelated inheritable synthetic event supplied on launch.
use std::io::{self,BufRead,Write};
#[link(name="kernel32")]
unsafe extern "system"{fn SetEvent(event:*mut std::ffi::c_void)->i32;}
fn main(){
    let args=std::env::args().collect::<Vec<_>>();
    if args.len()!=3||args[1]!="--atomic-fixture-v1"{std::process::exit(2)}
    let Ok(decoy)=usize::from_str_radix(&args[2],16)else{std::process::exit(3)};
    // The parent owns the event. It is deliberately NOT in inherited handles.
    // If it were inherited, signaling would be observed at the parent.
    let _=unsafe{SetEvent(decoy as *mut std::ffi::c_void)};
    if std::env::var_os("MINTERNET_ATOMIC_DECOY").is_some(){std::process::exit(4)}
    let mut stdout=io::stdout().lock();if writeln!(stdout,"READY").is_err()||stdout.flush().is_err(){return}
    for line in io::stdin().lock().lines(){
        if line.ok().as_deref()!=Some("VERSION"){return}
        if writeln!(stdout,"fixture-1.0").is_err()||stdout.flush().is_err(){return}
    }
}
