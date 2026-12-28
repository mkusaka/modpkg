//! npm/cli workspaces/arborist/test/signal-handling.js:4.
//! Check native process registration in isolation without sending signals.
use super::interrupt::Guard;
use std::process::Command;

#[cfg(unix)]
fn check_registration() {
    fn disposition() -> libc::sighandler_t {
        // SAFETY: passing a null action only reads the current disposition.
        unsafe {
            let mut saved: libc::sigaction = std::mem::zeroed();
            assert_eq!(
                libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut saved),
                0
            );
            saved.sa_sigaction
        }
    }
    // SAFETY: only the isolated child changes its SIGTERM disposition.
    unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) };
    let guard = Guard::install().unwrap();
    assert_ne!(disposition(), libc::SIG_DFL);
    assert_ne!(disposition(), libc::SIG_IGN);
    drop(guard);
    assert_eq!(disposition(), libc::SIG_DFL);
}

#[cfg(windows)]
fn check_registration() {
    use windows_sys::Win32::System::Console::GetConsoleProcessList;
    let mut ids = [0_u32; 1];
    // SAFETY: the output pointer is writable for the one requested entry.
    let attached = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 1) } != 0;
    let guard = Guard::install().unwrap();
    // An attached process has one active registration. Detached build
    // workers have no console and therefore retain no registration.
    assert_eq!(Guard::install().is_err(), attached);
    drop(guard);
    drop(Guard::install().unwrap());
}

#[test]
fn uses_real_process_by_default() {
    const CHILD: &str = "MODPKG_TEST_PROCESS_REGISTRATION";
    if std::env::var_os(CHILD).is_some() {
        check_registration();
        println!("verified process registration");
        return;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "commands::ci::process_contract::uses_real_process_by_default",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("verified process registration"));
}
