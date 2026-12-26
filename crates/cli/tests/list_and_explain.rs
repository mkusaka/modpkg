//! Port of selected test/lib/commands/{ls,explain}.js cases.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn manifest(base: &Path, key: &str, pkg: Value) {
    let path = base.join(key);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn run(base: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(args)
        .current_dir(base)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}
fn read_json(base: &Path, args: &[&str], success: bool) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_str(&run(base, &args, success)).unwrap()
}

#[test]
fn explain_some_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    for (location, pkg) in [
        ("", json!({"dependencies":{"baz":"1"}})),
        (
            "node_modules/foo",
            json!({"name":"foo","version":"1.2.3","dependencies":{"bar":"*"}}),
        ),
        ("node_modules/bar", json!({"name":"bar","version":"1.2.3"})),
        (
            "node_modules/baz",
            json!({"name":"baz","version":"1.2.3","dependencies":{"foo":"*","bar":"2"}}),
        ),
        (
            "node_modules/baz/node_modules/bar",
            json!({"name":"bar","version":"2.3.4"}),
        ),
        (
            "node_modules/baz/node_modules/extra",
            json!({"name":"extra","version":"99.9999.999999","description":"extraneous package"}),
        ),
    ] {
        manifest(base, location, pkg);
    }
    let path = base.join("node_modules/foo");
    for arg in ["node_modules/foo", path.to_str().unwrap()] {
        let output = read_json(base, &["explain", arg], true);
        assert_eq!(output[0]["name"], "foo");
        assert_eq!(output[0]["version"], "1.2.3");
        assert_eq!(output[0]["dependents"][0]["from"]["name"], "baz");
    }
    let all = read_json(base, &["explain", "bar"], true);
    assert_eq!(all.as_array().unwrap().len(), 2);
    assert_eq!(all[0]["version"], "1.2.3");
    assert_eq!(all[1]["version"], "2.3.4");
    let selected = read_json(base, &["explain", "bar@1"], true);
    assert_eq!(selected, json!([all[0]]));
    let extra = read_json(base, &["explain", "extra"], true);
    assert_eq!(extra[0]["extraneous"], true);
    assert!(run(base, &["explain", "foo"], true).contains("foo@\"*\" from baz@1.2.3"));
    run(base, &["explain"], false);
    run(base, &["explain", "absent"], false);
}

#[test]
fn depth_dedupe_and_missing() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    manifest(
        base,
        "",
        json!({"name":"foo","version":"1.0.0","dependencies":{"a":"1","b":"2"},"optionalDependencies":{"opt":"*"}}),
    );
    manifest(
        base,
        "node_modules/a",
        json!({"name":"a","version":"1.0.0","dependencies":{"b":"2"}}),
    );
    manifest(
        base,
        "node_modules/b",
        json!({"name":"b","version":"2.0.0","dependencies":{"a":"1"}}),
    );
    let mut output = json!({"version":"1.0.0","name":"foo","dependencies":{"a":{"version":"1.0.0","overridden":false},"b":{"version":"2.0.0","overridden":false},"opt":{}}});
    assert_eq!(read_json(base, &["ls"], true), output);
    output["dependencies"]["a"]["dependencies"] = json!({"b":{"version":"2.0.0"}});
    output["dependencies"]["b"]["dependencies"] = json!({"a":{"version":"1.0.0"}});
    assert_eq!(read_json(base, &["ls", "--all"], true), output);
    assert_eq!(read_json(base, &["ls", "--depth=1"], true), output);
    let text = run(base, &["ls", "--all"], true);
    assert!(text.contains("b@2.0.0 deduped"));
    assert!(text.contains("UNMET OPTIONAL DEPENDENCY opt@*"));
    manifest(
        base,
        "",
        json!({"name":"foo","version":"1.0.0","dependencies":{"a":"2","z":"1"}}),
    );
    let result = read_json(base, &["ls"], false);
    assert_eq!(
        result["dependencies"]["a"]["invalid"],
        "\"2\" from the root project"
    );
    assert_eq!(result["dependencies"]["z"]["missing"], true);
    assert_eq!(result["error"]["code"], "ELSPROBLEMS");
}

#[test]
fn lockfile_only() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let root = json!({"name":"foo","version":"1.0.0","dependencies":{"a":"1"}});
    manifest(base, "", root.clone());
    fs::write(
        base.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":root,"node_modules/a":{"version":"1.0.0"}}})
            .to_string(),
    )
    .unwrap();
    let result = read_json(base, &["ls", "--package-lock-only"], true);
    assert_eq!(result["dependencies"]["a"]["version"], "1.0.0");
}

#[test]
fn normalized_location_separators() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    manifest(base, "", json!({"name":"root","dependencies":{"foo":"1"}}));
    manifest(
        base,
        "node_modules/foo",
        json!({"name":"foo","version":"1.0.0"}),
    );
    let out = read_json(base, &["explain", r".\node_modules\foo\"], true);
    assert_eq!(out[0]["location"], "node_modules/foo");
}

#[cfg(unix)]
#[test]
fn absolute_location_under_symlinked_root() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("real");
    let alias = dir.path().join("alias");
    manifest(&base, "", json!({"name":"root","dependencies":{"foo":"1"}}));
    manifest(
        &base,
        "node_modules/foo",
        json!({"name":"foo","version":"1.0.0"}),
    );
    std::os::unix::fs::symlink(&base, &alias).unwrap();
    let path = alias.join("node_modules/foo");
    let out = read_json(&base, &["explain", path.to_str().unwrap()], true);
    assert_eq!(out[0]["location"], "node_modules/foo");
}

#[test]
fn ll_and_parseable_paths() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    manifest(
        base,
        "",
        json!({"name":"app","version":"1.0.0","dependencies":{"dep":"1"}}),
    );
    manifest(
        base,
        "node_modules/dep",
        json!({"name":"dep","version":"1.2.0","license":"MIT"}),
    );
    let long = read_json(base, &["ll"], true);
    assert_eq!(long, read_json(base, &["ls", "-l"], true));
    assert_eq!(long["_dependencies"]["dep"], "1");
    assert_eq!(long["dependencies"]["dep"]["license"], "MIT");
    let paths = run(base, &["la", "--parseable"], true);
    assert!(paths.lines().next().unwrap().ends_with(":app@1.0.0"));
    assert!(paths.lines().nth(1).unwrap().ends_with("dep:dep@1.2.0"));
}
