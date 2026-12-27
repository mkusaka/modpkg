//! End-to-end v1 supplemental metadata from a project-declared file archive.
//! All inputs are generated locally. No package manager other than mod runs.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const SPEC: &str = "file:legacy-tool-1.2.3.tgz";
const LOCATION: &str = "node_modules/legacy-tool";

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_")
        {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_audit", "false")
        .env("npm_config_fund", "false")
        .args(args)
        .args(["--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.success(), success, "{args:?}: {stderr}");
    stderr
}

fn fixture(root: &Path, ancient: bool) -> (String, String) {
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::create_dir(root.join("source")).unwrap();
    let pkg = json!({
        "name":"legacy-tool","version":"1.2.3","license":"MIT",
        "funding":{"url":"https://example.invalid/fund"},
        "bin":{"legacy-tool":"tool.js"},
        "scripts":{"install":"node -e \"process.exit(1)\""}
    });
    fs::write(root.join("source/package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("source/tool.js"), "#!/usr/bin/env node\n").unwrap();
    run(root, &["pack", "./source"], true);
    let bytes = fs::read(root.join("legacy-tool-1.2.3.tgz")).unwrap();
    let digest = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    let project = json!({
        "name":"client","version":"1.0.0","dependencies":{"legacy-tool":SPEC}
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let mut lock = json!({
        "name":"client","version":"1.0.0","lockfileVersion":1,
        "dependencies":{"legacy-tool":{"version":SPEC,"integrity":digest}}
    });
    if !ancient {
        lock["requires"] = true.into();
    }
    let original = lock.to_string();
    fs::write(root.join("package-lock.json"), &original).unwrap();
    (original, digest)
}

fn check_metadata(path: &Path, digest: &str) {
    let lock: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(lock["lockfileVersion"], 3);
    let entry = &lock["packages"][LOCATION];
    assert_eq!(entry["version"], "1.2.3");
    assert_eq!(entry["resolved"], SPEC);
    assert_eq!(entry["integrity"], digest);
    assert_eq!(entry["license"], "MIT");
    assert_eq!(entry["funding"]["url"], "https://example.invalid/fund");
    assert_eq!(entry["bin"], json!({"legacy-tool":"tool.js"}));
    assert_eq!(entry["hasInstallScript"], true);
    assert!(entry.get("scripts").is_none());
}

#[test]
fn v1_archive_metadata_for_install_and_frozen_ci() {
    for ancient in [false, true] {
        for args in [
            &["ci", "--allow-file=root"][..],
            &["install", "--allow-file=root", "--lockfile-version=3"],
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let (original, digest) = fixture(root, ancient);
            let stderr = run(root, args, true);
            let heading = if ancient {
                "ancient lockfile"
            } else {
                "old lockfile"
            };
            assert!(stderr.contains(heading), "{stderr}");
            assert!(!stderr.contains("Could not fetch metadata"), "{stderr}");
            let public = root.join("package-lock.json");
            if args[0] == "ci" {
                assert_eq!(fs::read_to_string(public).unwrap(), original);
            } else {
                check_metadata(&public, &digest);
            }
            check_metadata(&root.join("node_modules/.package-lock.json"), &digest);
            assert!(root.join(LOCATION).join("tool.js").is_file());
        }
    }
}

#[test]
fn v1_archive_metadata_cannot_override_permissions_or_integrity() {
    for (policy, code) in [
        ("--allow-file=none", "EALLOWFILE"),
        ("--allow-file=root", "EINTEGRITY"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (mut original, digest) = fixture(root, false);
        let public = root.join("package-lock.json");
        if code == "EINTEGRITY" {
            let wrong = modpkg_ssri::from_data(b"different", "sha512").unwrap();
            original = original.replace(&digest, &wrong.to_string());
            fs::write(&public, &original).unwrap();
        }
        let stderr = run(root, &["ci", policy], false);
        assert!(stderr.contains(code), "{stderr}");
        assert_eq!(fs::read_to_string(public).unwrap(), original);
        assert!(!root.join(LOCATION).exists());
    }
}
