use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn query_lock() {
    let path = tempfile::tempdir().unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{"":{"name":"project","dependencies":{"a":"*"}},"node_modules/a":{"version":"1.0.0","dependencies":{"b":"*"}},"node_modules/b":{"version":"1.2.3"}}});
    fs::write(path.path().join("package-lock.json"), lock.to_string()).unwrap();
    let run = |s: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(["query", s, "--package-lock-only"])
            .current_dir(path.path())
            .output()
            .unwrap()
    };
    for (q, n) in [
        (":root > *", 1),
        (":root > #b", 0),
        ("#a, #b, #a", 2),
        ("[version=1.2.3]", 1),
        ("*", 3),
    ] {
        let result = run(q);
        assert!(result.status.success(), "{result:?}");
        let items: Vec<Value> = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(items.len(), n, "{q}");
    }
    assert!(!run(":unsupported").status.success());
}

#[test]
fn nested_relationships_and_expectations() {
    let path = tempfile::tempdir().unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":{"name":"project","dependencies":{"foo":"1","absent":"^1","blank":""}},
        "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"*"}},
        "node_modules/bar":{"version":"2.3.0"}
    }});
    fs::write(path.path().join("package-lock.json"), lock.to_string()).unwrap();
    let run = |q: &str, flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(path.path())
            .args(["query", q, "--package-lock-only", flag])
            .output()
            .unwrap()
    };
    let result = run(":root > :has(> #bar:semver(^2))", "--expect-results");
    assert!(result.status.success(), "{result:?}");
    let items: Vec<Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(items[0]["name"], "foo");
    assert!(!run("#other", "--expect-results").status.success());
    // npm/cli 7acc3775 missingPseudo. npm 11.21.3 returns a pkgid
    // but no _id for a missing dependency with an empty spec.
    let result = run(":missing#blank", "--expect-result-count=1");
    assert!(result.status.success(), "{result:?}");
    let items: Vec<Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(items[0]["pkgid"], "blank@");
    assert!(items[0].get("_id").is_none());
    let result = run(":missing[_id]", "--expect-result-count=1");
    assert!(result.status.success(), "{result:?}");
    let items: Vec<Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(items[0]["pkgid"], "absent@^1");
    assert_eq!(items[0]["_id"], "absent@^1");
    assert_eq!(items[0]["queryContext"], json!({"missing":true}));
    assert!(items[0]["path"].is_null());
}

fn workspace_query(root: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["query", ".workspace", "--package-lock-only"])
        .output()
        .unwrap()
}

fn workspace_project(root: &std::path::Path) {
    let pkg = json!({"name":"app","workspaces":["packages/*"]});
    fs::create_dir_all(root.join("packages")).unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{
            "":pkg, "packages/workspace":{"name":"@org/demo","version":"1.2.3"},
            "node_modules/@org/demo":{"link":true,"resolved":"packages/workspace"}
        }})
        .to_string(),
    )
    .unwrap();
}

#[test]
fn lock_query_reads_workspace_manifest_without_changing_lock() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    workspace_project(root);
    let before = fs::read(root.join("package-lock.json")).unwrap();
    fs::create_dir(root.join("packages/workspace")).unwrap();
    fs::write(root.join("packages/workspace/package.json"),r#"{"name":"@org/demo","version":"1.2.4","private":true,"scripts":{"test":"exit 1"},"funding":"https://example.invalid"}"#).unwrap();
    let out = workspace_query(root);
    assert!(out.status.success(), "{out:?}");
    let items: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(items[0]["private"], true);
    assert_eq!(items[0]["pkgid"], "workspace@npm:@org/demo@1.2.4");
    assert_eq!(items[0]["scripts"]["test"], "exit 1");
    assert_eq!(items[0]["funding"]["url"], "https://example.invalid");
    assert_eq!(before, fs::read(root.join("package-lock.json")).unwrap());
}

#[test]
#[cfg(unix)]
fn virtual_workspace_paths_cannot_read_external_files() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    workspace_project(&root);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(
        outside.join("package.json"),
        r#"{"name":"@org/demo","description":"external-fixture"}"#,
    )
    .unwrap();
    let path = root.join("packages/workspace");
    symlink(&outside, &path).unwrap();
    let out = workspace_query(&root);
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("external-fixture"));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    symlink(outside.join("package.json"), path.join("package.json")).unwrap();
    let out = workspace_query(&root);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("external-fixture"));
}

#[test]
fn bundled_selector_matches_workspace_link_but_reports_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","workspaces":["packages/*"],"dependencies":{"@org/a":"1"},"bundleDependencies":["@org/a"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{
            "":pkg,
            "node_modules/@org/a":{"link":true,"resolved":"packages/a"},
            "packages/a":{"name":"@org/a","version":"1.0.0"},
            "node_modules/b":{"link":true,"resolved":"packages/b"},
            "packages/b":{"name":"b","version":"1.0.0"}
        }})
        .to_string(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "query",
            ".bundled",
            "--package-lock-only",
            "--expect-result-count=1",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let items: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(items[0]["location"], "packages/a");
    assert_eq!(items[0]["inBundle"], false);
}

// npm/cli 7acc3775 test/lib/commands/query.js "simple query" and
// "package-lock-only" run after the owner's developer engine check.
#[test]
fn query_forces_json_before_engine_validation_and_lock_loading() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(tmp.path().join("package.json"), owner).unwrap();
    for args in [
        &["query"][..],
        &["query", ":root"],
        &["query", ":root", "--package-lock-only"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(args)
            .args(["--offline", "--silent"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["error"]["code"], "EBADDEVENGINES");
        assert!(out.stderr.is_empty(), "{args:?} {out:?}");
    }
}

// npm/cli 7acc3775 lib/commands/{query,explain}.js output.buffer and
// lib/utils/format.js render DEL and C1 after JSON.stringify escapes C0.
#[test]
fn inspection_json_formats_controls_without_changing_the_installed_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/item");
    fs::create_dir_all(&dep).unwrap();
    let text = "1.0.0\u{7f}mid\u{85}end\u{1}";
    let owner = json!({"name":"app","description":text,"dependencies":{"item":"1.0.0"}});
    let pkg = json!({"name":"item","version":text}).to_string();
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    fs::write(dep.join("package.json"), &pkg).unwrap();
    for (cmd, selector, field) in [
        ("query", ":root", "description"),
        ("explain", "item", "version"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([cmd, selector, "--json", "--offline", "--no-color"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows[0][field], "1.0.0^?mid^Eend\u{1}", "{cmd}");
        assert_eq!(fs::read_to_string(dep.join("package.json")).unwrap(), pkg);
    }
}

// npm/cli 7acc3775 lib/commands/query.js QuerySelectorItem uses
// node.target.pkgid, including the alias and the raw version value.
#[test]
fn query_interpolates_root_and_alias_versions_in_package_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/other");
    fs::create_dir_all(&dep).unwrap();
    let owner = json!({"name":"app","version":42,"dependencies":{"other":"*"}});
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let package = json!({"name":"alias","version":true});
    fs::write(dep.join("package.json"), package.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(["query", "*", "--offline"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let items: Vec<Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert!(items.iter().any(|item| item["pkgid"] == "app@42"));
    let alias = "other@npm:alias@true";
    assert!(items.iter().any(|item| item["pkgid"] == alias));
}

// npm/cli 7acc3775 lib/utils/explain-dep.js printNode interpolates
// node.version, even when that value makes the manifest invalid.
#[test]
fn explain_keeps_boolean_versions_in_json_and_interpolates_them_in_text() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let dep = root.join("node_modules/empty");
    fs::create_dir_all(&dep).unwrap();
    let package = json!({"name":"empty","version":false});
    fs::write(dep.join("package.json"), package.to_string()).unwrap();
    let run = |mode| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["explain", "empty", "--offline", "--no-color", mode])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let rows: Value = serde_json::from_slice(&run("--json")).unwrap();
    assert_eq!(rows[0]["version"], false);
    assert_eq!(rows[0]["package"], package);
    let text = String::from_utf8(run("--no-json")).unwrap();
    assert!(text.starts_with("empty@false extraneous\n"), "{text:?}");
}

// npm/cli 7acc3775 lib/commands/explain.js and Arborist Node.getBundler.
// A nested dependency cannot declare its own bundle membership.
#[test]
fn explain_checks_the_owners_bundle_list_for_installed_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = root.join("node_modules/a");
    let child = owner.join("node_modules/b");
    fs::create_dir_all(&child).unwrap();
    let pkg = r#"{"name":"root","dependencies":{"a":"*"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let dep = r#"{"name":"b","version":"1.0.0","inBundle":true}"#;
    fs::write(child.join("package.json"), dep).unwrap();
    for (list, expected) in [(json!([]), false), (json!(["b"]), true)] {
        let parent = json!({
            "name":"a","version":"1.0.0",
            "dependencies":{"b":"*"},"bundleDependencies":list
        });
        fs::write(owner.join("package.json"), parent.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["explain", "b", "--offline", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows[0]["location"], "node_modules/a/node_modules/b");
        assert_eq!(rows[0]["bundled"], expected);
    }
}

// npm/cli 7acc3775 test/lib/commands/query.js "false, has entries"
// and "false, no entries", extended to the nullable Boolean in nopt.
#[test]
fn explicit_null_expectation_checks_the_result_without_becoming_a_selector() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"owner"}"#).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["query", "--expect-results=null", ":root"][..],
        &["query", "--no-expect-results", "null", ":root"],
        &["--expect-results", "null", "query", ":root"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        let rows: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows.len(), 1);
        let warning = String::from_utf8(out.stderr).unwrap();
        assert!(warning.contains("Expected no results, got 1"), "{warning}");
    }
    let empty = run(&["query", "--expect-results", "null", "#absent"]);
    assert!(empty.status.success(), "{empty:?}");
    assert_eq!(String::from_utf8(empty.stdout).unwrap().trim(), "[]");
    let normal = run(&["query", "--yes=null", ":root"]);
    assert!(normal.status.success(), "{normal:?}");
    let rows: Vec<Value> = serde_json::from_slice(&normal.stdout).unwrap();
    assert_eq!(rows.len(), 1);
}
