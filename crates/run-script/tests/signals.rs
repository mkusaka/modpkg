#![cfg(unix)]
//! npm/run-script test/signal-manager.js and test/run-script-pkg.js.
//! Always run signal tests in a separate subprocess, never in the test runner.
use modpkg_run_script::{RunOptions, run_foreground_pkg, run_script_pkg, script_banner};
use serde_json::json;
use std::{
    fs,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, Output},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

fn run_child(mode: &str) -> Output {
    let d = tempfile::tempdir().unwrap();
    Command::new(std::env::current_exe().unwrap())
        .current_dir(d.path())
        .args(["--exact", "isolated_child", "--nocapture"])
        .env("MODPKG_ISOLATED_SIGNAL_TEST", mode)
        .output()
        .unwrap()
}
fn disposition(signal: i32) -> libc::sighandler_t {
    let mut old = std::mem::MaybeUninit::uninit();
    // SAFETY: sigaction writes the disposition on success.
    unsafe {
        assert_eq!(
            libc::sigaction(signal, std::ptr::null(), old.as_mut_ptr()),
            0
        );
        old.assume_init().sa_sigaction
    }
}
fn dispositions() -> [libc::sighandler_t; 2] {
    [libc::SIGINT, libc::SIGTERM].map(disposition)
}
fn wait_file(file: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !Path::new(file).exists() {
        assert!(Instant::now() < deadline, "missing {file}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn run_waiter(name: &str) -> std::thread::JoinHandle<i32> {
    let mut opts = RunOptions::new(Path::new("."), "test");
    opts.inherit = true;
    opts.cmd = Some(format!(
        "trap 'echo INT > {name}.exit; exit 11' INT; trap 'echo TERM > {name}.exit; exit 12' TERM; touch {name}.ready; i=0; while [ $i -lt 300 ]; do i=$((i+1)); sleep 0.05; done; exit 99"
    ));
    std::thread::spawn(move || run_script_pkg(&opts, &json!({})).unwrap().code)
}

static CAUGHT: AtomicI32 = AtomicI32::new(0);
extern "C" fn observe(sig: libc::c_int) {
    CAUGHT.store(sig, Ordering::Relaxed);
}
#[test]
fn isolated_child() {
    let Ok(mode) = std::env::var("MODPKG_ISOLATED_SIGNAL_TEST") else {
        return;
    };
    // SAFETY: this subprocess exclusively owns its own signal dispositions.
    for sig in [libc::SIGINT, libc::SIGTERM] {
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
        }
    }
    let default = dispositions();
    match mode.as_str() {
        "listeners" => {
            let first = run_waiter("one");
            wait_file("one.ready");
            let active = dispositions();
            assert_ne!(active[0], default[0]);
            assert_ne!(active[1], default[1]);
            let second = run_waiter("two");
            wait_file("two.ready");
            assert_eq!(dispositions(), active);
            // Forward SIGINT to both owned children via the manager.
            // SAFETY: raise targets only this isolated test subprocess.
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            assert_eq!(first.join().unwrap(), 11);
            assert_eq!(second.join().unwrap(), 11);
            for name in ["one", "two"] {
                assert_eq!(
                    fs::read_to_string(format!("{name}.exit")).unwrap().trim(),
                    "INT"
                );
            }
            assert_eq!(dispositions(), default);
        }
        "cleanup" => {
            let first = run_waiter("one");
            wait_file("one.ready");
            let active = dispositions();
            let mut opts = RunOptions::new(Path::new("."), "test");
            opts.inherit = true;
            opts.cmd = Some("exit 0".into());
            assert_eq!(run_script_pkg(&opts, &json!({})).unwrap().code, 0);
            assert_eq!(dispositions(), active);
            // An independently interrupted script must not signal the
            // remaining child, which should only receive the TERM below.
            opts.cmd = Some("kill -INT $$".into());
            assert_eq!(
                run_foreground_pkg(&opts, &json!({})).unwrap().signal,
                Some(libc::SIGINT)
            );
            assert_eq!(dispositions(), active);
            // SAFETY: raise targets this process, which owns the waiter.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            assert_eq!(first.join().unwrap(), 12);
            assert_eq!(dispositions(), default);
            opts.script_shell = Some(std::env::current_dir().unwrap().join("missing"));
            assert!(run_script_pkg(&opts, &json!({})).is_err());
            assert_eq!(dispositions(), default);
        }
        "mirror" | "catch" | "transaction" => {
            if mode == "catch" {
                // SAFETY: install a static C-ABI callback in this child only.
                unsafe {
                    libc::signal(libc::SIGTERM, observe as *const () as libc::sighandler_t);
                }
            }
            let mut opts = RunOptions::new(Path::new("."), "sleep");
            opts.inherit = true;
            let pkg = json!({"_id":"husky@1.2.3","scripts":{"sleep":"kill -TERM $$"}});
            assert_eq!(
                script_banner(&opts, &pkg).unwrap(),
                ["husky@1.2.3 sleep", "kill -TERM $$"]
            );
            let result = if mode == "transaction" {
                run_script_pkg(&opts, &pkg)
            } else {
                run_foreground_pkg(&opts, &pkg)
            }
            .unwrap();
            assert_ne!(mode, "mirror");
            assert_eq!(result.signal, Some(libc::SIGTERM));
            assert_eq!(result.code, 128 + libc::SIGTERM);
            if mode == "catch" {
                assert_eq!(CAUGHT.load(Ordering::Relaxed), libc::SIGTERM);
            } else {
                assert_eq!(dispositions(), default);
            }
        }
        _ => panic!("unknown mode"),
    }
}

#[test]
fn one_listener_until_last_exit() {
    let out = run_child("cleanup");
    assert!(out.status.success(), "{out:?}");
}
#[test]
fn forward_to_both_children() {
    let out = run_child("listeners");
    assert!(out.status.success(), "{out:?}");
}
#[test]
fn mirror_foreground_signal() {
    let out = run_child("mirror");
    assert_eq!(out.status.signal(), Some(libc::SIGTERM), "{out:?}");
}
#[test]
fn surviving_parent_reports_failure() {
    let out = run_child("catch");
    assert!(out.status.success(), "{out:?}");
}
#[test]
fn install_transaction_can_roll_back() {
    let out = run_child("transaction");
    assert!(out.status.success(), "{out:?}");
}
