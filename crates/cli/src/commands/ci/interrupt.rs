//! Defer termination only while the CLI owns a reify transaction.
//! Signal handlers do not allocate, lock, log, or touch the filesystem.
use std::{
    io,
    sync::atomic::{AtomicI32, Ordering},
};

static PENDING: AtomicI32 = AtomicI32::new(0);

extern "C" fn record(signal: libc::c_int) {
    let _ = PENDING.compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed);
}

pub(super) fn pending() -> Option<&'static str> {
    match PENDING.load(Ordering::Relaxed) {
        libc::SIGINT => Some("SIGINT"),
        libc::SIGTERM => Some("SIGTERM"),
        libc::SIGHUP => Some("SIGHUP"),
        _ => None,
    }
}

pub(super) struct Guard(Vec<(libc::c_int, libc::sigaction)>);

impl Guard {
    pub(super) fn install() -> io::Result<Self> {
        let mut guard = Self(Vec::with_capacity(3));
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: sigaction is a C structure with a zero initialization.
            // Keep inherited ignored signals and existing handlers intact.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, std::ptr::null(), &mut old) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if old.sa_sigaction != libc::SIG_DFL {
                    continue;
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = record as *const () as libc::sighandler_t;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                if libc::sigaction(signal, &action, &mut old) != 0 {
                    return Err(io::Error::last_os_error());
                }
                guard.0.push((signal, old));
            }
        }
        Ok(guard)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        for (signal, old) in self.0.drain(..).rev() {
            // SAFETY: these are the exact actions saved at installation.
            unsafe { libc::sigaction(signal, &old, std::ptr::null_mut()) };
        }
        let signal = PENDING.swap(0, Ordering::Relaxed);
        if signal != 0 {
            // SAFETY: re-deliver the first handled signal in this process
            // only after the reifier has rolled back or committed its swap.
            unsafe { libc::raise(signal) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::process::ExitStatusExt, process::Command};

    #[test]
    fn deferred_termination() {
        const CHILD: &str = "MODPKG_TEST_DEFER_TERMINATION";
        if std::env::var_os(CHILD).is_some() {
            // SAFETY: set the default disposition in this isolated test child.
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) };
            let guard = Guard::install().unwrap();
            assert_eq!(pending(), None);
            // SAFETY: this signal is handled synchronously on the test thread.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            assert_eq!(pending(), Some("SIGTERM"));
            println!("transaction cleanup");
            drop(guard);
            panic!("expected termination after cleanup");
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "commands::ci::interrupt::tests::deferred_termination",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert_eq!(output.status.signal(), Some(libc::SIGTERM), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("transaction cleanup"));
    }
}
