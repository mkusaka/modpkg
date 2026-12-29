//! npm/cli test/lib/utils/get-workspaces.js (ISC).
use super::select_at;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

const MEMBERS: [&str; 6] = ["a", "b", "c", "d", "e", "noscripts"];

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        json!({"name":"x","version":"1.2.3","workspaces":["packages/*"]}).to_string(),
    )
    .unwrap();
    for name in MEMBERS {
        let path = tmp.path().join("packages").join(name);
        fs::create_dir_all(&path).unwrap();
        let mut pkg = json!({"name":name});
        if name != "e" {
            pkg["version"] = json!(if name == "b" { "2.0.0" } else { "1.0.0" });
        }
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    tmp
}

fn check(root: &Path, cwd: &Path, filters: &[&str], include: bool, expected: &[&str]) {
    let mut args = filters
        .iter()
        .map(|f| format!("--workspace={f}"))
        .collect::<Vec<_>>();
    if filters.is_empty() {
        args.push("--workspaces".into());
    }
    if include {
        args.push("--include-workspace-root".into());
    }
    let selected = select_at(&args, false, root.to_owned(), cwd).unwrap();
    assert_eq!(selected.workspace_prefix.as_deref(), Some(root));
    let paths: Vec<(Option<String>, PathBuf)> = expected
        .iter()
        .map(|&name| {
            let path = if name == "x" {
                root.to_owned()
            } else {
                root.join("packages").join(name)
            };
            (Some(name.to_string()), path)
        })
        .collect();
    assert_eq!(selected.targets, paths, "{filters:?}");
}

#[test]
fn names() {
    let tmp = fixture();
    let root = tmp.path();
    check(root, root, &["a", "b"], false, &["a", "b"]);
    check(root, root, &["a", "b"], true, &["x", "a", "b"]);
    check(root, root, &["b", "a", "b"], false, &["b", "a"]);
}

#[test]
fn directories() {
    let tmp = fixture();
    let root = tmp.path();
    for f in [
        "./packages/c",
        "packages/c",
        root.join("packages/c").to_str().unwrap(),
    ] {
        check(root, root, &[f], false, &["c"]);
    }
    check(root, &root.join("packages/a"), &["../c"], false, &["c"]);
}

// npm/cli 7acc3775 workspaces/config/test/index.js, "finds other workspace parent".
#[test]
fn sibling_filter_skips_ancestors_that_do_not_own_the_member() {
    let tmp = fixture();
    let root = tmp.path();
    let cwd = root.join("packages/a");
    for manifest in [r#"{"workspaces":["other/*"]}"#, "not json"] {
        fs::write(root.join("packages/package.json"), manifest).unwrap();
        let args = ["--workspace=../b".to_owned()];
        let selected = select_at(&args, true, cwd.clone(), &cwd).unwrap();
        assert_eq!(selected.workspace_prefix.as_deref(), Some(root));
        assert_eq!(
            selected.targets,
            [(Some("b".to_owned()), root.join("packages/b"))]
        );
    }
}

#[test]
fn parents() {
    let tmp = fixture();
    let root = tmp.path();
    for f in [
        "packages",
        "./packages/",
        root.join("packages").to_str().unwrap(),
    ] {
        check(root, root, &[f], false, &MEMBERS);
    }
    check(root, root, &[], false, &MEMBERS);
}

#[test]
fn missing() {
    let tmp = fixture();
    let root = tmp.path();
    let message = |selector: &str| {
        select_at(&[selector.into()], false, root.to_owned(), root)
            .err()
            .unwrap()
    };
    assert_eq!(
        message("--workspace=missing"),
        "No workspaces found:\n  --workspace=missing"
    );
    fs::write(
        root.join("package.json"),
        r#"{"name":"no-configured-workspaces","version":"1.0.0"}"#,
    )
    .unwrap();
    assert_eq!(message("--workspaces"), "No workspaces found!");
}

#[test]
fn parent_from_a_member_matches_siblings_and_not_the_invoking_member() {
    let tmp = fixture();
    let root = tmp.path();
    let cwd = root.join("packages/a");
    check(root, &cwd, &["."], false, &["a"]);
    check(root, &cwd, &[".."], false, &MEMBERS[1..]);
    check(root, &cwd, &["../c"], false, &["c"]);
    for selector in ["packages", "packages/c"] {
        let args = [format!("--workspace={selector}")];
        let error = select_at(&args, false, root.to_owned(), &cwd)
            .err()
            .unwrap();
        assert!(error.starts_with("No workspaces found"), "{error}");
    }
}
