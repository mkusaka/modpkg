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
    // npm/cli 7acc3775 lib/commands/prune.js exec takes no operands.
    let out = run(&["--dry-run", "--json", "--", "--no-dry-run", "--no-json"]);
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["removed"], 1);
    assert_eq!(report["remove"][0]["name"], "unused");
    assert!(pkg.join("package.json").is_file());
    assert!(!root.join("package-lock.json").exists());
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
        cmd.args([name, "--json"]);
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
            .args([cmd, "--json=true", "--dry-run"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let plan = serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap();
        assert_eq!(plan["removed"], 1);
        assert_eq!(plan["remove"][0]["name"], "x");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    let preview = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["dedupe", "--dry-run", "--json", "--package-lock-only"])
        .output()
        .unwrap();
    assert!(preview.status.success(), "{preview:?}");
    let report: serde_json::Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(report["removed"], 0);
    assert_eq!(report["remove"], serde_json::json!([]));
    assert_eq!(fs::read(&file).unwrap(), original);
    // Updating the public lock skips the physical diff even for a
    // duplicate that would have been removed by a normal install.
    for cmd in ["find-dupes", "dedupe"] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args([cmd, "--json", "--package-lock-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["removed"], 0);
        assert_eq!(report["remove"], serde_json::json!([]));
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
    // npm/cli 7acc3775 reify.js saves the hidden graph even on --no-save.
    for drift in ["none", "version", "dependencies", "no-save"] {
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
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root).args(["prune", "--omit=dev"]);
        if drift == "no-save" {
            cmd.arg("--no-save");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{drift}: {out:?}");
        assert!(!modules.join("tool").exists());
        assert!(modules.join("keep/package.json").is_file());
        // npm/cli 7acc3775 shrinkwrap.js defaults to two spaces when a
        // loaded compact lock has no indentation. Never rewrite drift.
        let expected = if drift == "none" {
            format!("{public:#}\n")
        } else {
            public.to_string()
        };
        assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
        if matches!(drift, "none" | "no-save") {
            let data: serde_json::Value =
                serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
            assert_eq!(data["lockfileVersion"], 3);
            assert_eq!(data["packages"].as_object().unwrap().len(), 1);
            assert_eq!(data["packages"]["node_modules/keep"]["resolved"], resolved);
            if drift == "no-save" {
                // Even with nothing more to retire, refresh the cache from
                // the trusted lock and honor URL omission without editing it.
                fs::remove_file(&hidden).unwrap();
                let out = cmd.arg("--omit-lockfile-registry-resolved").output().unwrap();
                assert!(out.status.success(), "{out:?}");
                let bytes = fs::read(&hidden).unwrap();
                let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                let kept = &data["packages"]["node_modules/keep"];
                assert_eq!(kept["version"], "1.0.0");
                assert!(kept.get("resolved").is_none());
                assert_eq!(fs::read_to_string(&lock).unwrap(), public.to_string());
            }
        } else {
            assert!(!hidden.exists(), "{drift}");
        }
    }
}

// npm/cli 7acc3775 lib/commands/prune.js and Arborist reify.js
// packageLockOnly skips the physical diff, including removal of bins.
#[test]
fn lock_only_prune_drops_unreachable_records_without_retiring_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = root.join("node_modules/unused");
    let bin = root.join("node_modules/.bin/unused");
    fs::create_dir_all(&pkg).unwrap();
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "keep").unwrap();
    let owner = serde_json::json!({"name":"fixture","version":"1.0.0"});
    let unused = r#"{"name":"unused","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    fs::write(pkg.join("package.json"), unused).unwrap();
    let path = root.join("package-lock.json");
    let lock = serde_json::json!({
        "name":"fixture","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":owner,"node_modules/unused":{"version":"1.0.0"}}
    });
    fs::write(&path, lock.to_string()).unwrap();
    let hidden = root.join("node_modules/.package-lock.json");
    let mut expected = lock.clone();
    expected["packages"] = serde_json::json!({});
    fs::write(&hidden, expected.to_string()).unwrap();
    for (dry, compact) in [(true, false), (false, false), (false, true)] {
        if compact {
            fs::write(&path, lock.to_string()).unwrap();
            fs::remove_file(&hidden).unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["prune", "--offline", "--json", "--package-lock-only"])
            .arg(format!("--dry-run={dry}"))
            .arg(format!("--format-package-lock={}", !compact))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["removed"], 0);
        assert_eq!(report["remove"], serde_json::json!([]));
        assert_eq!(
            fs::read_to_string(pkg.join("package.json")).unwrap(),
            unused
        );
        assert_eq!(fs::read_to_string(&bin).unwrap(), "keep");
        let data = fs::read_to_string(&path).unwrap();
        if dry {
            assert_eq!(data, lock.to_string());
            assert_eq!(fs::read_to_string(&hidden).unwrap(), expected.to_string());
        } else {
            let cache = fs::read_to_string(&hidden).unwrap();
            assert_eq!(cache, format!("{expected:#}\n"));
            assert_eq!(data.ends_with('\n'), !compact, "{data}");
            let after: serde_json::Value = serde_json::from_str(&data).unwrap();
            assert!(after["packages"].get("node_modules/unused").is_none());
            assert_eq!(after["packages"][""]["name"], "fixture");
        }
    }
}

// npm/cli 7acc3775 reify.js saves the ideal hidden lock independently of
// saveIdealTree. A missing required dependency belongs in that graph too.
#[test]
fn lock_only_no_save_prune_uses_the_public_graph_without_writing_it() {
    use serde_json::{Value, json};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let modules = root.join("node_modules");
    fs::create_dir_all(modules.join("extra")).unwrap();
    let owner = json!({"name":"fixture","version":"1.0.0","dependencies":{"x":"1.0.0"}});
    let resolved = "https://registry.npmjs.org/x/-/x-1.0.0.tgz";
    let lock = json!({
        "name":"fixture","version":"1.0.0","lockfileVersion":2,"requires":true,
        "dependencies":{
            "x":{"version":"1.0.0","resolved":resolved},
            "extra":{"version":"1.0.0"}
        },
        "packages":{
            "":owner,
            "node_modules/x":{"version":"1.0.0","resolved":resolved},
            "node_modules/extra":{"version":"1.0.0"}
        }
    });
    let public = root.join("package-lock.json");
    let hidden = modules.join(".package-lock.json");
    let extra = modules.join("extra/package.json");
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    fs::write(&public, lock.to_string()).unwrap();
    fs::write(&extra, r#"{"name":"extra","version":"1.0.0"}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["prune", "--offline", "--package-lock-only", "--no-save"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fs::read_to_string(&public).unwrap(), lock.to_string());
    let cache: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
    assert_eq!(cache["packages"]["node_modules/x"]["resolved"], resolved);
    assert!(cache["packages"].get("node_modules/extra").is_none());
    assert!(extra.is_file());
    assert!(!modules.join("x").exists());

    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["prune", "--offline", "--package-lock-only"])
        .arg("--omit-lockfile-registry-resolved")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let saved: Value = serde_json::from_slice(&fs::read(&public).unwrap()).unwrap();
    let cache: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
    for entry in [
        &saved["dependencies"]["x"],
        &saved["packages"]["node_modules/x"],
        &cache["packages"]["node_modules/x"],
    ] {
        assert_eq!(entry["version"], "1.0.0");
        assert!(entry.get("resolved").is_none(), "{entry}");
    }
    assert!(extra.is_file());
    assert!(!modules.join("x").exists());

    // Explicit conversions are independent of whether any package is
    // extraneous in the public lock. The hidden snapshot stays at v3.
    for (from, version) in [(2, 3), (3, 2), (2, 1)] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["prune", "--offline", "--package-lock-only"])
            .arg(format!("--lockfile-version={version}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let warning =
            format!("Converting lock file (package-lock.json) from v{from} -> v{version}");
        assert!(String::from_utf8_lossy(&out.stderr).contains(&warning));
        let lock: Value = serde_json::from_slice(&fs::read(&public).unwrap()).unwrap();
        let cache: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
        assert_eq!(lock["lockfileVersion"], version);
        assert_eq!(lock["packages"].is_object(), version > 1);
        assert_eq!(lock["dependencies"].is_object(), version < 3);
        if version < 3 {
            assert_eq!(lock["dependencies"]["x"]["version"], "1.0.0");
            assert!(lock["dependencies"].get("extra").is_none());
        }
        assert_eq!(cache["lockfileVersion"], 3);
        assert_eq!(cache["packages"]["node_modules/x"]["version"], "1.0.0");
        assert!(extra.is_file());
        assert!(!modules.join("x").exists());
    }
}

// npm/cli 7acc3775 lib/commands/prune.js uses npm.prefix, not process.cwd().
#[test]
fn nested_prune_previews_and_removes_only_from_the_discovered_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let caller = root.join("child");
    let unused = root.join("node_modules/unused");
    fs::create_dir(&caller).unwrap();
    fs::create_dir_all(&unused).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let pkg = r#"{"name":"unused","version":"1.0.0"}"#;
    fs::write(unused.join("package.json"), pkg).unwrap();
    for dry in [true, false] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(&caller)
            .args(["prune", "--json", "--offline", "--ignore-scripts"]);
        if dry {
            cmd.arg("--dry-run");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["removed"], 1);
        assert_eq!(body["remove"][0]["name"], "unused");
        let path = std::path::Path::new(body["remove"][0]["path"].as_str().unwrap());
        assert!(path.ends_with("node_modules/unused"));
        assert_eq!(unused.exists(), dry);
        assert!(!caller.join("package-lock.json").exists());
        assert!(!caller.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 lib/commands/prune.js and Arborist build-ideal-tree.js.
// Global prune passes no add/rm/update operation, even for dry runs.
#[test]
fn global_prune_never_retires_local_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let local = root.join("local");
    let prefix = root.join("global");
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    let global = modules.join("dep");
    let unused = local.join("node_modules/unused");
    for dir in [&unused, &global] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    }
    fs::write(local.join("package.json"), r#"{"name":"local"}"#).unwrap();
    for (env, value, flags) in [
        ("npm_config_global", "true", &[][..]),
        ("npm_config_location", "global", &["--dry-run"][..]),
        ("npm_config_global", "false", &["-g"][..]),
        ("npm_config_global", "false", &["--location", "global"][..]),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&local)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("PREFIX", &prefix)
            .env(env, value)
            .args(["prune", "--json", "--silent", "--offline"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{flags:?} {out:?}");
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            data["error"],
            serde_json::json!({
                "summary":"global requires add, rm, or update option",
                "detail":""
            })
        );
        assert!(unused.join("package.json").is_file());
        assert!(global.join("package.json").is_file());
        assert!(!local.join("package-lock.json").exists());
        assert!(!local.join("node_modules/.package-lock.json").exists());
    }
}

// npm/cli 7acc3775 prune.js and Arborist reify.js, saveIdealTree.
// Formatting and conversion apply to the public lock, even on a no-op.
#[test]
fn ordinary_prune_converts_only_the_public_lock_after_retirement() {
    use serde_json::{Value, json};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let unused = root.join("node_modules/unused");
    fs::create_dir_all(&unused).unwrap();
    let owner = json!({"name":"fixture","version":"1.0.0"});
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let pkg = r#"{"name":"unused","version":"1.0.0"}"#;
    fs::write(unused.join("package.json"), pkg).unwrap();
    let lock = json!({
        "name":"fixture","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":owner,"node_modules/unused":{"version":"1.0.0","extraneous":true}}
    });
    let public = root.join("package-lock.json");
    let hidden = root.join("node_modules/.package-lock.json");
    let original = format!("{lock:#}\n");
    fs::write(&public, &original).unwrap();
    let run = |version: u64, dry: bool| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["prune", "--offline", "--no-audit", "--ignore-scripts"])
            .arg("--no-format-package-lock")
            .arg(format!("--lockfile-version={version}"))
            .arg(format!("--dry-run={dry}"))
            .output()
            .unwrap()
    };
    let dry = run(2, true);
    assert!(dry.status.success(), "{dry:?}");
    assert_eq!(fs::read_to_string(&public).unwrap(), original);
    assert!(!hidden.exists());
    assert!(unused.join("package.json").is_file());
    for (from, to) in [(3, 2), (2, 3)] {
        let out = run(to, false);
        assert!(out.status.success(), "{out:?}");
        let warning = format!("Converting lock file (package-lock.json) from v{from} -> v{to}");
        assert!(String::from_utf8_lossy(&out.stderr).contains(&warning));
        assert!(!unused.exists());
        let raw = fs::read_to_string(&public).unwrap();
        let after: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(raw, after.to_string());
        assert_eq!(after["lockfileVersion"], to);
        assert_eq!(after["packages"], json!({"":owner}));
        let cache = fs::read_to_string(&hidden).unwrap();
        let data: Value = serde_json::from_str(&cache).unwrap();
        assert_eq!(cache, format!("{data:#}\n"));
        assert_eq!(data["lockfileVersion"], 3);
        assert_eq!(data["packages"], json!({}));
    }
}

// npm/cli 7acc3775 prune.js and Arborist reify.js saveIdealTree.
// A dependency-free project still gets a public lock. The hidden lock
// is written only if node_modules already exists.
#[test]
fn empty_prune_publishes_the_root_without_creating_node_modules() {
    use serde_json::{Value, json};

    for existing in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        if existing {
            fs::create_dir(&modules).unwrap();
        }
        let owner = json!({"name":"fixture","version":"1.0.0"});
        fs::write(root.join("package.json"), owner.to_string()).unwrap();
        let public = root.join("package-lock.json");
        let hidden = modules.join(".package-lock.json");
        for dry in [true, false] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(["prune", "--offline", "--no-audit", "--ignore-scripts"])
                .arg(format!("--dry-run={dry}"))
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(modules.exists(), existing);
            assert_eq!(public.exists(), !dry);
            assert_eq!(hidden.exists(), existing && !dry);
        }
        let lock: Value = serde_json::from_slice(&fs::read(public).unwrap()).unwrap();
        assert_eq!(lock["packages"], json!({"":owner}));
        assert_eq!(lock["lockfileVersion"], 3);
        if existing {
            let cache: Value = serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert_eq!(cache["packages"], json!({}));
            assert_eq!(cache["name"], "fixture");
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/shrinkwrap.js and reify.js.
// Hidden-only commits inherit the loaded header, never a synthetic one.
#[test]
fn prune_without_saving_retains_only_the_loaded_lock_header() {
    use serde_json::{Value, json};

    for (existing, remove, flag) in [
        (false, false, "--no-save"),
        (true, true, "--no-save"),
        (true, true, "--no-package-lock"),
        (false, false, "--package-lock-only"),
        (true, false, "--package-lock-only"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        fs::create_dir(&modules).unwrap();
        let owner = json!({"name":"fixture","version":"1.0.0"});
        fs::write(root.join("package.json"), owner.to_string()).unwrap();
        let public = root.join("package-lock.json");
        let original = json!({
            "name":"prior","version":"0.1.0","lockfileVersion":3,"requires":true,
            "packages":{"":owner}
        });
        if existing {
            fs::write(&public, original.to_string()).unwrap();
        }
        let unused = modules.join("unused");
        if remove {
            fs::create_dir(&unused).unwrap();
            let pkg = r#"{"name":"unused","version":"1.0.0"}"#;
            fs::write(unused.join("package.json"), pkg).unwrap();
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root).args(["prune", flag, "--offline"]);
        if flag == "--package-lock-only" {
            cmd.arg("--no-save");
        }
        let out = cmd.args(["--no-audit", "--ignore-scripts"]).output().unwrap();
        assert!(out.status.success(), "{flag}: {out:?}");
        assert!(!unused.exists());
        assert_eq!(public.exists(), existing);
        if existing {
            assert_eq!(fs::read_to_string(public).unwrap(), original.to_string());
        }
        let hidden = fs::read(modules.join(".package-lock.json")).unwrap();
        let data: Value = serde_json::from_slice(&hidden).unwrap();
        assert_eq!(data["packages"], json!({}));
        if existing && flag != "--no-package-lock" {
            assert_eq!(data["name"], "prior");
            assert_eq!(data["version"], "0.1.0");
        } else {
            assert!(data.get("name").is_none());
            assert!(data.get("version").is_none());
        }
    }
}

// npm/cli 7acc3775 arborist/lib/shrinkwrap.js updates both headers on
// save, but a missing owner version only disappears from packages[""].
#[test]
fn prune_refreshes_saved_headers_without_replacing_unrelated_metadata() {
    use serde_json::{Value, json};

    for (flag, version) in [("--save", "1.2.3"), ("--package-lock-only", "0.1.0")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        fs::create_dir(&modules).unwrap();
        let mut owner = json!({"name":"current"});
        if flag == "--save" {
            owner["version"] = version.into();
        }
        fs::write(root.join("package.json"), owner.to_string()).unwrap();
        let original = json!({
            "name":"prior","version":"0.1.0","lockfileVersion":3,"requires":true,
            "packages":{"":{"name":"prior","version":"0.1.0","x-extra":"keep"}}
        });
        let public = root.join("package-lock.json");
        fs::write(&public, original.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["prune", flag, "--offline", "--no-audit"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{flag}: {out:?}");
        let hidden = modules.join(".package-lock.json");
        for (path, saved) in [(&public, true), (&hidden, false)] {
            let data: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(data["name"], "current");
            assert_eq!(data["version"], version);
            if saved {
                assert_eq!(data["packages"][""]["name"], "current");
                assert_eq!(data["packages"][""].get("version"), owner.get("version"));
                assert_eq!(data["packages"][""]["x-extra"], "keep");
            } else {
                assert_eq!(data["packages"], json!({}));
            }
        }
    }
}
