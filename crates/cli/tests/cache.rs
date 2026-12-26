//! Read and repair only an isolated cache fixture.
use serde_json::Value;
use std::{fs, process::Command};
#[test]
fn cache_verify() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path().join("fixture");
    let content = cache.join("_cacache/content-v2/sha256/ba/78");
    fs::create_dir_all(&content).unwrap();
    let path = content.join("16bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    fs::write(&path, b"abc").unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .env("HOME", d.path())
            .env("PREFIX", d.path())
            .args(["cache", "verify", "--cache"])
            .arg(&cache)
            .arg("--json")
            .output()
            .unwrap()
    };
    let out = run();
    assert!(out.status.success(), "{out:?}");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["verifiedContent"], 1);
    assert_eq!(data["keptSize"], 3);
    assert_eq!(data["badContentCount"], 0);
    fs::write(&path, b"bad").unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["verifiedContent"], 0);
    assert_eq!(data["badContentCount"], 1);
    assert_eq!(data["reclaimedSize"], 3);
    assert!(!path.exists());
}
