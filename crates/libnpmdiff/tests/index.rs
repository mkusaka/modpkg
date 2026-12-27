//! npm/cli workspaces/libnpmdiff/test/index.js and its TAP snapshots.
use modpkg_libnpmdiff::{Options, diff};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn package(dir: &Path, pkg: Value, file: &str, data: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), format!("{pkg:#}\n")).unwrap();
    fs::write(dir.join(file), data).unwrap();
}
fn compare(root: &Path, paths: [&str; 2], absolute: bool, case: &str) {
    let specs = paths.map(|name| {
        if absolute {
            format!("file:{}", root.join(name).display())
        } else {
            format!("file:./{name}")
        }
    });
    let out = diff(&specs, root, &Options::default()).unwrap();
    let snapshots: Value = serde_json::from_str(include_str!("fixtures/index.json")).unwrap();
    assert_eq!(out.replace('\\', "/"), snapshots[case], "{case}");
}

#[test]
fn compare_two_specs() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 1..=2 {
        package(
            &tmp.path().join(format!("a{i}")),
            json!({"name":"a","version":format!("{i}.0.0")}),
            "index.js",
            &format!("module.exports =\n  \"a{i}\"\n"),
        );
    }
    compare(tmp.path(), ["a1", "a2"], true, "compare two diff specs");
}

#[test]
fn wrong_spec_count() {
    for args in [
        vec!["abbrev@1.0.3".into()],
        vec![
            "abbrev@1.0.3".into(),
            "abbrev@1.0.4".into(),
            "abbrev@1.0.5".into(),
        ],
    ] {
        assert_eq!(
            diff(&args, Path::new("."), &Options::default()).unwrap_err(),
            "EDIFFARGS: libnpmdiff needs two arguments to compare"
        );
    }
}

#[test]
fn top_level_and_nested_installed_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"my-project","version":"1.0.0"}"#,
    )
    .unwrap();
    for (name, major, installed, local, level) in [
        ("a", 1, "node_modules/a", "packages/a", "top-level"),
        (
            "b",
            2,
            "node_modules/a/node_modules/b",
            "packages/b",
            "nested",
        ),
    ] {
        for (path, patch, data) in [(installed, 0, "throw new Error(\"ERR\")"), (local, 1, "")] {
            package(
                &root.join(path),
                json!({"name":name,"version":format!("{major}.0.{patch}"),"scripts":{"prepare":"node prepare.js"}}),
                "prepare.js",
                data,
            );
        }
        for (absolute, kind) in [(false, "relative"), (true, "absolute")] {
            compare(
                root,
                [installed, local],
                absolute,
                &format!("folder in node_modules {level}, {kind} path"),
            );
        }
    }
}
