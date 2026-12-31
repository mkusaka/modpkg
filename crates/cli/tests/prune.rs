use std::{fs, process::Command};
#[test]
fn dry_run_preserves_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = root.join("node_modules/unused");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"unused","version":"1.0.0"}"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg("prune")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap()
    };
    assert!(!run(&[]).status.success());
    assert!(pkg.exists());
    fs::write(root.join("package.json"), r#"{"name":"fixture"}"#).unwrap();
    assert!(run(&["--dry-run"]).status.success());
    assert!(pkg.exists());
    assert!(run(&[]).status.success());
    assert!(!pkg.exists());
}
#[test]
fn dedupe_and_preview() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = serde_json::json!({"name":"fixture","dependencies":{"x":"1","a":"1"}});
    let lock = serde_json::json!({"lockfileVersion":3,"packages":{
 "":pkg,"node_modules/x":{"version":"1.0.0"},"node_modules/a":{"version":"1.0.0","dependencies":{"x":"1"}},"node_modules/a/node_modules/x":{"version":"1.1.0"}}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join("package-lock.json");
    fs::write(&file, lock.to_string()).unwrap();
    let original = fs::read(&file).unwrap();
    for (name, flag) in [
        ("dedupe", Some("--dry-run=true")),
        ("dedupe", None),
        ("find-dupes", Some("--no-dry-run")),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args([name, "--json", "--package-lock-only"]);
        if let Some(arg) = flag {
            cmd.arg(arg);
        } else {
            cmd.env("npm_config_dry_run", "true");
        }
        let result = cmd.current_dir(root).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["removed"],
            1
        );
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    for cmd in ["find-dupes", "dedupe"] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args([cmd, "--json=true", "--dry-run", "--package-lock-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let plan = serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap();
        assert_eq!(plan["removed"], 1);
        assert_eq!(plan["remove"][0]["name"], "x");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    for cmd in ["find-dupes", "dedupe"] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args([cmd, "--json", "--package-lock-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["removed"],
            1
        );
        let current: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            current["packages"]
                .get("node_modules/a/node_modules/x")
                .is_some(),
            cmd == "find-dupes"
        );
    }
}

#[test]
fn partial_prune_preserves_only_matching_locked_sources() {
    for drift in ["none", "version", "dependencies"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let modules = root.join("node_modules");
        let host = serde_json::json!({
            "name":"host","version":"1.0.0","dependencies":{"keep":"1"},
            "devDependencies":{"tool":"2"}
        });
        let resolved = "https://registry.npmjs.org/keep/-/keep-1.0.0.tgz";
        let public = serde_json::json!({
            "name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,
            "packages":{"":host,"node_modules/keep":{"version":"1.0.0","resolved":resolved},
                "node_modules/tool":{"version":"2.0.0","dev":true}}
        });
        let mut keep = serde_json::json!({
            "name":"keep","version":"1.0.0","_resolved":"https://invalid.example/local"
        });
        if drift == "version" {
            keep["version"] = "1.0.1".into();
        } else if drift == "dependencies" {
            keep["dependencies"] = serde_json::json!({"other":"1"});
        }
        let tool = serde_json::json!({"name":"tool","version":"2.0.0"});
        for pkg in [keep, tool] {
            let dir = modules.join(pkg["name"].as_str().unwrap());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let hidden = modules.join(".package-lock.json");
        fs::write(&hidden, "{}").unwrap();
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        let lock = root.join("package-lock.json");
        fs::write(&lock, public.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["prune", "--omit=dev"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{drift}: {out:?}");
        assert!(!modules.join("tool").exists());
        assert!(modules.join("keep/package.json").is_file());
        assert_eq!(fs::read_to_string(&lock).unwrap(), public.to_string());
        if drift == "none" {
            let data: serde_json::Value =
                serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert_eq!(data["lockfileVersion"], 3);
            assert_eq!(data["packages"].as_object().unwrap().len(), 1);
            assert_eq!(data["packages"]["node_modules/keep"]["resolved"], resolved);
        } else {
            assert!(!hidden.exists(), "{drift}");
        }
    }
}

#[cfg(unix)]
#[test]
fn lock_only_prune_never_retires_payloads_or_bins() {
    use serde_json::{Value, json};
    use std::{
        os::unix::fs::{MetadataExt, symlink},
        path::Path,
    };

    fn stamp(p: &Path) -> (u64, i64, i64, u32, Vec<u8>) {
        let m = fs::symlink_metadata(p).unwrap();
        let body = if m.file_type().is_symlink() {
            fs::read_link(p)
                .unwrap()
                .into_os_string()
                .into_encoded_bytes()
        } else if m.is_dir() {
            Vec::new()
        } else {
            fs::read(p).unwrap()
        };
        (m.ino(), m.mtime(), m.mtime_nsec(), m.mode(), body)
    }

    for mode in [
        "flag",
        "npmrc",
        "no-save",
        "no-package-lock",
        "dry",
        "ordinary",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let pkg = root.join("node_modules/yes");
        let bin = root.join("node_modules/.bin");
        fs::create_dir_all(&pkg).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let host = json!({"name":"host","version":"1.0.0","devDependencies":{"yes":"1.0.0"}});
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        fs::write(
            pkg.join("package.json"),
            r#"{"name":"yes","version":"1.0.0","bin":{"yes":"yes.js"}}"#,
        )
        .unwrap();
        fs::write(pkg.join("yes.js"), "process.exit(0)\n").unwrap();
        symlink("../yes/yes.js", bin.join("yes")).unwrap();
        let files = [
            pkg.clone(),
            pkg.join("package.json"),
            pkg.join("yes.js"),
            bin.clone(),
            bin.join("yes"),
        ];
        let baseline = files.each_ref().map(|path| stamp(path));
        let lock = root.join("package-lock.json");
        let hidden = root.join("node_modules/.package-lock.json");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args([
            "prune",
            "--offline",
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
            "--omit=dev",
            "--json",
        ])
        .env("HOME", temp.path())
        .env("npm_config_userconfig", temp.path().join("user-npmrc"))
        .env("npm_config_globalconfig", temp.path().join("global-npmrc"))
        .current_dir(&root);
        if mode == "npmrc" {
            fs::write(root.join(".npmrc"), "package-lock-only=true\n").unwrap();
        } else if mode != "ordinary" {
            cmd.arg("--package-lock-only");
        }
        if let Some(extra) = match mode {
            "no-save" => Some("--no-save"),
            "no-package-lock" => Some("--no-package-lock"),
            "dry" => Some("--dry-run"),
            _ => None,
        } {
            cmd.arg(extra);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{mode}: {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        if mode == "ordinary" {
            assert_eq!(report["removed"], 1);
            assert!(!pkg.exists());
            assert!(bin.join("yes").symlink_metadata().is_err());
            continue;
        }
        assert_eq!(report["removed"], 0, "{mode}");
        assert_eq!(report["remove"], json!([]));
        assert_eq!(
            files.each_ref().map(|p| stamp(p)),
            baseline,
            "{mode}: installed files changed"
        );
        for (path, expected) in [
            (&lock, mode != "no-save" && mode != "dry"),
            (&hidden, mode != "dry"),
        ] {
            assert_eq!(path.is_file(), expected, "{mode}: {}", path.display());
            if expected {
                let doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
                assert_eq!(doc["lockfileVersion"], 3);
                if mode == "no-save" {
                    assert!(doc.get("name").is_none() && doc.get("version").is_none());
                } else {
                    assert_eq!(doc["name"], "host");
                    assert_eq!(doc["version"], "1.0.0");
                }
                assert_eq!(doc["packages"]["node_modules/yes"]["dev"], true);
                assert_eq!(doc["packages"]["node_modules/yes"]["version"], "1.0.0");
                assert_eq!(
                    doc["packages"].as_object().unwrap().contains_key(""),
                    path == &lock
                );
            }
        }
    }
}
