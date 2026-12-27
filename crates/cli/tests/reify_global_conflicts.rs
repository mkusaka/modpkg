//! Global reify failures from npm/cli workspaces/arborist/test/arborist/reify.js.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn fail_early_if_bins_will_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir_all(prefix.join("bin")).unwrap();
    let file = prefix.join(if cfg!(windows) {
        "semver.cmd"
    } else {
        "bin/semver"
    });
    let original = "this is not the linked bin";
    fs::write(&file, original).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();

    // Prime only the packument. If reify gets as far as extraction it
    // fails with ENOTCACHED before it can ever check the bin conflict.
    let metadata = json!({
        "name":"semver","dist-tags":{"latest":"7.0.0"},
        "versions":{"7.0.0":{
            "name":"semver","version":"7.0.0","bin":{"semver":"bin/semver.js"},
            "dist":{
                "tarball":"https://registry.npmjs.org/semver/-/semver-7.0.0.tgz",
                "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
            }
        }}
    });
    let bytes = metadata.to_string();
    let cache = root.join("cache/_cacache");
    let hash = modpkg_ssri::from_data(bytes.as_bytes(), "sha512").unwrap();
    let sri = modpkg_ssri::Integrity::parse(&hash.to_string()).unwrap();
    modpkg_cacache::write(&cache, &sri, bytes.as_bytes()).unwrap();
    modpkg_cacache::entry_index::record(
        &cache,
        "https://registry.npmjs.org/semver",
        &sri,
        bytes.len(),
    )
    .unwrap();
    for (flag, expected) in [("--bin-links", "EEXIST"), ("--no-bin-links", "ENOTCACHED")] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .args(["install", "-g", "--prefix"])
            .arg(&prefix)
            .args([
                "semver",
                "--offline",
                "--ignore-scripts",
                "--registry=https://registry.npmjs.org/",
                flag,
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains(expected), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(!prefix.join("node_modules/semver").exists());
        assert!(!prefix.join("lib/node_modules/semver").exists());
    }
}
