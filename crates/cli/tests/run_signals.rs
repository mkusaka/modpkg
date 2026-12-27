#![cfg(unix)]
//! Exercise only the real CLI subprocess, never its process group.
use std::{
    fs,
    os::unix::process::ExitStatusExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn run_mirrors_script_termination_and_skips_post() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"kill -TERM $$","posttest":"touch post"}}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "test", "--offline"])
        .output()
        .unwrap();
    assert_eq!(output.status.signal(), Some(15), "{output:?}");
    assert!(!root.join("post").exists());
}

#[test]
fn run_forwards_termination_to_owned_shell() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"),r#"{"scripts":{"wait":"trap 'touch received; exit 23' TERM; touch ready; i=0; while [ $i -lt 300 ]; do i=$((i+1)); sleep 0.05; done; exit 99"}}"#).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "wait", "--offline"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !root.join("ready").exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("early exit {status}")
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fixture did not start")
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(child.id() > 0);
    let sent = Command::new("/bin/kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .unwrap();
    let status = child.wait().unwrap();
    assert!(sent.success());
    assert_eq!(status.code(), Some(23));
    assert!(root.join("received").exists());
}
