//! npm/cli workspaces/libnpmexec/test/with-lock.js:343.
use modpkg_libnpmexec::{release_locks_on_exit, with_lock};
use std::{fs, path::Path, process::Command};

#[test]
fn on_exit_handler() {
    // The child exits from a pending callback. No destructor can release
    // either lease on its behalf. Only this test process exits deliberately.
    const CHILD: &str = "MODPKG_TEST_LOCK_EXIT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let _: std::io::Result<()> = with_lock(Path::new("outer.lock"), |_| {
            with_lock(Path::new("inner.lock"), |_| {
                let path = Path::new("superseded.lock");
                with_lock(path, |_| {
                    assert!(Path::new("outer.lock").is_dir());
                    assert!(Path::new("inner.lock").is_dir());
                    fs::rename(path, "moved.lock")?;
                    // Keep the replacement empty: an unchecked rmdir would succeed.
                    std::thread::sleep(std::time::Duration::from_millis(30));
                    fs::create_dir(path)?;
                    release_locks_on_exit();
                    release_locks_on_exit();
                    std::process::exit(42);
                })
            })
        });
        panic!("exit hook did not run");
    }

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "on_exit_handler", "--nocapture"])
        .env(CHILD, "1")
        .current_dir(dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(42), "{output:?}");
    assert!(!dir.join("outer.lock").exists());
    assert!(!dir.join("inner.lock").exists());
    assert!(dir.join("moved.lock").is_dir());
    assert!(dir.join("superseded.lock").is_dir());
}
