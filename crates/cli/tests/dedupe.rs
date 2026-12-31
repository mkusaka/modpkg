//! Formatting and lock-free previews for npm dedupe.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([command, "--package-lock-only", "--json", "--offline"])
        .output()
        .unwrap()
}

#[test]
fn preserve_lock_format_and_extra_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"fixture","dependencies":{"x":"1","a":"1"}});
    let lock = json!({"lockfileVersion":3,"extra":{"retain":true},"packages":{
 "":pkg,"node_modules/x":{"version":"1.0.0"},"node_modules/a":{"version":"1.0.0","dependencies":{"x":"1"}},"node_modules/a/node_modules/x":{"version":"1.1.0"}}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join("package-lock.json");
    let source = format!(
        "\u{feff}{}\r\n",
        serde_json::to_string_pretty(&lock)
            .unwrap()
            .replace("  ", "\t")
            .replace('\n', "\r\n")
    );
    fs::write(&file, &source).unwrap();
    let result = run(root, "dedupe");
    assert!(result.status.success(), "{result:?}");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("\u{feff}{\r\n\t\"name\":"));
    assert!(text.ends_with("\r\n"));
    assert!(!text.replace("\r\n", "").contains('\n'));
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(data["extra"], lock["extra"]);
    assert!(
        data["packages"]
            .get("node_modules/a/node_modules/x")
            .is_none()
    );
    assert!(run(root, "dedupe").status.success());
    assert_eq!(text, fs::read_to_string(&file).unwrap());
}

#[test]
fn missing_lock_preview_does_not_invent_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("package-lock.json");
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","version":"1.0.0"}"#,
    )
    .unwrap();
    for command in ["dedupe", "find-dupes"] {
        let result = run(root, command);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&result.stdout).unwrap()["removed"],
            0
        );
        assert!(!path.exists());
    }
    let nested = root.join("node_modules/a/node_modules/x");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(root.join("node_modules/x")).unwrap();
    for (loc, pkg) in [
        (
            "",
            json!({"name":"project","dependencies":{"a":"1","x":"1"}}),
        ),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"x":"1"}}),
        ),
        ("node_modules/x", json!({"name":"x","version":"1.0.0"})),
        (
            "node_modules/a/node_modules/x",
            json!({"name":"x","version":"1.0.0"}),
        ),
    ] {
        fs::write(root.join(loc).join("package.json"), pkg.to_string()).unwrap();
    }
    let preview = run(root, "find-dupes");
    assert!(preview.status.success(), "{preview:?}");
    let summary: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(summary["removed"], 0);
    assert_eq!(summary["remove"], json!([]));
    // npm/cli 7acc3775 test/lib/commands/find-dupes.js "should run
    // dedupe in dryRun mode". Positional arguments never filter the tree.
    for args in [
        &["unknown", "--no-dry-run"][..],
        &["x", "--", "--global"],
        &["--loglevel", "warn", "--", "--no-dry-run"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["find-dupes", "--json", "--offline"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let plan: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(plan["removed"], 1);
        assert_eq!(plan["remove"][0]["name"], "x");
        assert!(nested.exists() && !path.exists());
    }
    let physical = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["find-dupes", "--json", "--offline"])
        .output()
        .unwrap();
    assert!(physical.status.success(), "{physical:?}");
    let summary: Value = serde_json::from_slice(&physical.stdout).unwrap();
    assert_eq!(summary["removed"], 1);
    assert_eq!(summary["remove"][0]["name"], "x");
    let result = run(root, "dedupe");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("ENOLOCK"));
    assert!(nested.exists() && !path.exists());
    fs::write(&path, "bad data").unwrap();
    assert!(!run(root, "find-dupes").status.success());
    for action in ["find-dupes", "dedupe"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([action, "--offline", "--json", "--dry-run"])
            .arg("--no-package-lock")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["removed"], 1);
        assert_eq!(report["remove"][0]["name"], "x");
        assert!(nested.exists());
    }
    assert_eq!(fs::read_to_string(path).unwrap(), "bad data");
}

#[test]
fn preview_reports_paths_without_modifying_disk() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for (loc, pkg) in [
        (
            "",
            json!({"name":"project","dependencies":{"a":"1","x":"1"}}),
        ),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"x":"1"}}),
        ),
        ("node_modules/x", json!({"name":"x","version":"1.0.0"})),
        (
            "node_modules/a/node_modules/x",
            json!({"name":"x","version":"1.1.0"}),
        ),
    ] {
        fs::create_dir_all(root.join(loc)).unwrap();
        fs::write(root.join(loc).join("package.json"), pkg.to_string()).unwrap();
    }
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    for flags in [
        vec!["find-dupes"],
        vec!["dedupe", "--dry-run"],
        vec!["dedupe", "--dry-run", "--long"],
    ] {
        let invoke = |extra: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(&flags)
                .arg("--offline")
                .args(extra)
                .output()
                .unwrap()
        };
        let out = invoke(&[]);
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .starts_with("remove x 1.1.0\n\nremoved 1 package in "),
            "{out:?}"
        );
        let out = invoke(&["--json"]);
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["remove"][0]["name"], "x");
        assert_eq!(report["remove"][0]["version"], "1.1.0");
        assert!(
            Path::new(report["remove"][0]["path"].as_str().unwrap())
                .ends_with("node_modules/a/node_modules/x")
        );
        assert_eq!(
            report["remove"].as_array().unwrap().len(),
            report["removed"].as_u64().unwrap() as usize
        );
        // npm/cli 7acc3775 dedupe.js and find-dupes.js dispatch without
        // positional arguments. Literal switches do not change the plan.
        let literal = invoke(&["--json", "--", "--no-dry-run", "--no-json", "--global"]);
        assert!(literal.status.success(), "{literal:?}");
        let data: Value = serde_json::from_slice(&literal.stdout).unwrap();
        assert_eq!(data, report);
        // npm/cli 7acc3775 dedupe.js and find-dupes.js preview npm.prefix.
        let nested = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&child)
            .args(&flags)
            .args(["--json", "--offline"])
            .output()
            .unwrap();
        assert!(nested.status.success(), "{nested:?}");
        let preview: Value = serde_json::from_slice(&nested.stdout).unwrap();
        assert_eq!(preview, report);
        assert!(!child.join("node_modules").exists());
        assert!(!child.join("package-lock.json").exists());
        assert!(invoke(&["--silent"]).stdout.is_empty());
        assert!(
            root.join("node_modules/a/node_modules/x/package.json")
                .is_file()
        );
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn global_scope_fails_before_loading_the_tree() {
    let root = tempfile::tempdir().unwrap();
    let lock = root.path().join("package-lock.json");
    fs::write(&lock, "not a lockfile").unwrap();
    for args in [
        ["--global", "true", "ddp"],
        ["find-dupes", "--location", "global"],
        ["-L", "global", "dedupe"],
        ["dedupe", "--no-global", "false"],
        ["find-dupes", "--local", "--global"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .env("PREFIX", root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("EDEDUPEGLOBAL"));
        assert_eq!(fs::read_to_string(&lock).unwrap(), "not a lockfile");
    }
}

// npm/cli test/lib/commands/dedupe.js: should throw in global mode.
#[test]
fn should_throw_in_global_mode() {
    let dir = tempfile::tempdir().unwrap();
    for (key, value) in [
        ("npm_config_global", "true"),
        ("npm_config_location", "global"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("PREFIX", dir.path())
            .env(key, value)
            .arg("dedupe")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("EDEDUPEGLOBAL"));
    }
}

#[test]
fn local_cli_overrides_the_corresponding_inherited_global_setting() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    for (key, value, flag) in [
        ("npm_config_global", "true", "--local"),
        ("npm_config_location", "global", "--location=project"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("PREFIX", dir.path())
            .env(key, value)
            .args(["find-dupes", flag, "--offline", "--json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

// npm/cli 7acc3775 lib/commands/dedupe.js passes flatOptions to
// Arborist reify.js. packageLockOnly enables saving despite --no-package-lock.
#[test]
fn dedupe_serializes_the_requested_lock_format_and_omits_registry_urls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({"name":"fixture","dependencies":{"x":"1.0.0","a":"1"}});
    let lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":owner,
            "node_modules/x":{
                "version":"1.0.0",
                "resolved":"https://registry.npmjs.org/x/-/x-1.0.0.tgz"
            },
            "node_modules/a":{"version":"1.0.0","dependencies":{"x":"1.0.0"}},
            "node_modules/a/node_modules/x":{"version":"1.0.0"}
        }
    });
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let file = root.join("package-lock.json");
    let original = format!("{lock:#}\n");
    fs::write(&file, &original).unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    let hidden = modules.join(".package-lock.json");
    fs::write(&hidden, "{}").unwrap();
    for action in ["find-dupes", "dedupe"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([action, "--offline"])
            .args(["--package-lock-only", "--no-package-lock"])
            .args(["--lockfile-version=2", "--no-format-package-lock"])
            .arg("--omit-lockfile-registry-resolved")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body = fs::read_to_string(&file).unwrap();
        if action == "find-dupes" {
            assert_eq!(body, original);
            assert_eq!(fs::read_to_string(&hidden).unwrap(), "{}");
            continue;
        }
        assert!(!body.contains('\n'));
        let after: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(after["lockfileVersion"], 2);
        assert_eq!(after["dependencies"]["x"]["version"], "1.0.0");
        assert_eq!(after["packages"]["node_modules/x"]["version"], "1.0.0");
        assert!(
            after["packages"]["node_modules/x"]
                .get("resolved")
                .is_none()
        );
        let duplicate = "node_modules/a/node_modules/x";
        assert!(after["packages"].get(duplicate).is_none());
        let cache = fs::read_to_string(&hidden).unwrap();
        assert!(cache.ends_with('\n'));
        let snapshot: Value = serde_json::from_str(&cache).unwrap();
        assert_eq!(snapshot["lockfileVersion"], 3);
        assert!(snapshot["packages"].get(duplicate).is_none());
        let entry = &snapshot["packages"]["node_modules/x"];
        assert_eq!(entry["version"], "1.0.0");
        assert!(entry.get("resolved").is_none(), "{entry}");
        assert!(!modules.join("x").exists());
    }
}

// Both prune and dedupe use the same public/hidden publication transaction.
// A failed public save must leave neither a new cache nor a retired old one.
#[test]
fn lock_only_publication_rolls_back_hidden_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({"name":"app","version":"1.0.0"});
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let lock = json!({"lockfileVersion":3,"requires":true,"packages":{"":owner}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = modpkg_arborist::Arborist::new(root);
    let tree = arb.load_virtual().unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    let hidden = modules.join(".package-lock.json");
    for existing in [false, true] {
        if existing {
            fs::write(&hidden, "previous").unwrap();
        }
        let err = arb
            .save_lock_only(&tree, || {
                let data: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
                assert_eq!(data["lockfileVersion"], 3);
                Err(modpkg_arborist::Error::new(
                    "EIO",
                    "cannot save public lock",
                ))
            })
            .unwrap_err();
        assert_eq!(err.code, "EIO");
        if existing {
            assert_eq!(fs::read_to_string(&hidden).unwrap(), "previous");
        } else {
            assert!(!hidden.exists());
        }
    }
}

// npm/cli@7acc3775 BaseCommand.checkDevEngines runs before prune, dedupe
// and the find-dupes preview. Failures use the same config as success.
#[test]
fn project_json_and_silent_apply_before_prune_or_dedupe() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name": "app",
        "devEngines": {"runtime": {"name":"node","version":">=500.0.0"}}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    for name in ["prune", "dedupe", "find-dupes"] {
        for json in [true, false] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.24.0")
                .env("npm_config_cache", root.join("cache"))
                .env_remove("npm_config_json")
                .env_remove("NPM_CONFIG_JSON")
                .env_remove("npm_config_loglevel")
                .env_remove("NPM_CONFIG_LOGLEVEL")
                .args([name, "--dry-run", "--offline", "--ignore-scripts"]);
            if !json {
                cmd.arg("--no-json");
            }
            let out = cmd.output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{name}: {out:?}");
            assert!(out.stderr.is_empty(), "{name}: {out:?}");
            if json {
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(report["error"]["code"], "EBADDEVENGINES");
            } else {
                assert!(out.stdout.is_empty(), "{name}: {out:?}");
            }
        }
    }
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}
