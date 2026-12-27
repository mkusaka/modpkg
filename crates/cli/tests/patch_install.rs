//! Cross-command behavior for npm's patchedDependencies and lockfile v4.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn patch_lock_upgrade_and_frozen_validation() {
    let root = tempfile::tempdir().unwrap();
    let dep = json!({"name":"project","dependencies":{"a":"^1"}});
    let mut manifest = dep.clone();
    manifest["patchedDependencies"] = json!({"a@1.0.0":"fix.patch"});
    let lock = json!({
        "name":"project", "lockfileVersion":3, "requires":true, "packages":{
            "":dep, "node_modules/a":{"version":"1.0.0", "resolved":"https://registry.example/a", "integrity":"sha512-fixture"}
        }
    });
    let file = root.path().join("package-lock.json");
    let patch = root.path().join("fix.patch");
    fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
    fs::write(&file, lock.to_string()).unwrap();
    fs::write(&patch, "--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new\n").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap()
    };
    let install = ["install", "--package-lock-only"];
    let ci = ["ci", "--dry-run"];
    let result = run(&install);
    assert!(result.status.success(), "{result:?}");
    let bytes = fs::read(&file).unwrap();
    let upgraded: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(upgraded["lockfileVersion"], 4);
    let metadata = &upgraded["packages"]["node_modules/a"]["patched"];
    assert_eq!(metadata["path"], "fix.patch");
    assert!(
        metadata["integrity"]
            .as_str()
            .unwrap()
            .starts_with("sha512-")
    );
    for args in [install, ci] {
        let result = run(&args);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(bytes, fs::read(&file).unwrap());
    }
    let moved = root.path().join("moved.patch");
    fs::copy(&patch, &moved).unwrap();
    let mut moved_manifest = manifest.clone();
    moved_manifest["patchedDependencies"]["a@1.0.0"] = json!("moved.patch");
    for (pkg, detail) in [
        (
            &moved_manifest,
            "patch for a@1.0.0 does not match the patch recorded",
        ),
        (
            &dep,
            "lock file records a patch for a@1.0.0 that package.json no longer declares",
        ),
    ] {
        fs::write(root.path().join("package.json"), pkg.to_string()).unwrap();
        let result = run(&ci);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(detail),
            "{result:?}"
        );
        assert_eq!(bytes, fs::read(&file).unwrap());
    }
    fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
    fs::write(&file, lock.to_string()).unwrap();
    let result = run(&ci);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("package.json declares a patch for a@1.0.0"),
        "{result:?}"
    );
    fs::write(&file, &bytes).unwrap();
    fs::write(&patch, "altered").unwrap();
    let result = run(&ci);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("EPATCHINTEGRITY"),
        "{result:?}"
    );
    assert_eq!(bytes, fs::read(&file).unwrap());
    assert!(!root.path().join("node_modules").exists());
}

// Ported add, commit, ls and rm cases from npm/cli test/lib/commands/patch.js.
#[test]
fn patch_local_cached_archive_and_revert() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let run = |args: &[&str], success: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
        String::from_utf8(if success { out.stdout } else { out.stderr }).unwrap()
    };
    let patch = |args: &[&str], success: bool| {
        let mut all = vec!["patch", "--offline", "--ignore-scripts", "--cache", "cache"];
        all.extend_from_slice(args);
        run(&all, success)
    };
    fs::create_dir(dir.join("source")).unwrap();
    fs::write(
        dir.join("source/package.json"),
        r#"{"name":"@demo/x","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(dir.join("source/index.js"), "old\n").unwrap();
    fs::write(dir.join("source/remove.js"), "gone\n").unwrap();
    let pkg = json!({"name":"project","dependencies":{"@demo/x":"^1"}});
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    run(&["pack", "./source", "--ignore-scripts"], true);
    let data = fs::read(dir.join("demo-x-1.0.0.tgz")).unwrap();
    let sri = modpkg_ssri::from_data(&data, "sha512").unwrap();
    let sri = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
    modpkg_cacache::write(&dir.join("cache/_cacache"), &sri, &data).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/@demo/x":{"version":"1.0.0","resolved":"https://registry.npmjs.org/@demo/x/-/x-1.0.0.tgz","integrity":sri.to_string()}}});
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    let ci = ["ci", "--offline", "--ignore-scripts", "--cache", "cache"];
    run(&ci, true);
    assert!(patch(&["add", "missing"], false).contains("EPATCHNOTINSTALLED"));
    patch(&["@demo/x", "--edit-dir", "edit"], true);
    assert!(patch(&["add", "@demo/x", "--edit-dir", "edit"], false).contains("EEXIST"));
    fs::write(dir.join("edit/index.js"), "updated").unwrap();
    fs::remove_file(dir.join("edit/remove.js")).unwrap();
    fs::create_dir(dir.join("edit/lib")).unwrap();
    fs::write(dir.join("edit/lib/add.js"), "added\n").unwrap();
    assert!(
        patch(&["commit", "edit", "--patches-dir", "../outside"], false).contains("EPATCHUNSAFE")
    );
    patch(&["commit", "edit", "--keep-edit-dir"], true);
    let path = dir.join("patches/@demo/x@1.0.0.patch");
    assert!(path.is_file());
    assert!(run(&["patch", "ls"], true).contains("@demo/x@1.0.0"));
    let installed = dir.join("node_modules/@demo/x");
    for replay in [false, true] {
        if replay {
            run(&ci, true);
        }
        assert_eq!(
            fs::read_to_string(installed.join("index.js")).unwrap(),
            "updated"
        );
        assert_eq!(
            fs::read_to_string(installed.join("lib/add.js")).unwrap(),
            "added\n"
        );
        assert!(!installed.join("remove.js").exists());
    }
    patch(&["rm", "@demo/x"], true);
    assert!(!path.exists());
    assert!(dir.join("edit").exists());
    assert_eq!(
        fs::read_to_string(installed.join("index.js")).unwrap(),
        "old\n"
    );
    assert!(installed.join("remove.js").is_file());
    assert!(!installed.join("lib/add.js").exists());
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.join("package.json")).unwrap()).unwrap(),
        pkg
    );
    assert!(patch(&["rm", "@demo/x"], false).contains("EPATCHNOTFOUND"));
    patch(&["commit", "edit", "--keep-edit-dir"], true);
    run(
        &[
            "uninstall",
            "@demo/x",
            "--offline",
            "--cache",
            "cache",
            "--ignore-scripts",
        ],
        true,
    );
    assert!(
        path.exists(),
        "npm uninstall leaves the patch file in place"
    );
    assert!(!installed.exists());
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.join("package.json")).unwrap()).unwrap(),
        json!({"name":"project"})
    );
}
