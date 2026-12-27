//! Port of npm/cli workspaces/arborist/test/patch.js and patched-dependencies.js.
use modpkg_arborist::{
    apply_patch_to_dir as apply,
    patched_dependencies::{match_selector, parse_selector},
};
use std::fs;

fn patch(file: &str, old: &str, new: &str) -> String {
    if old.is_empty() {
        format!("--- /dev/null\t\n+++ b/{file}\t\n@@ -0,0 +1 @@\n+{new}\n")
    } else if new.is_empty() {
        format!("--- a/{file}\t\n+++ /dev/null\t\n@@ -1 +0,0 @@\n-{old}\n")
    } else {
        format!("--- a/{file}\t\n+++ b/{file}\t\n@@ -1 +1 @@\n-{old}\n+{new}\n")
    }
}

#[test]
fn file_operations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (file, old, new) in [
        ("index.js", "const v = 1", "const v = 2"),
        ("added.js", "", "new"),
        ("gone.js", "bye", ""),
        ("lib/deep/x.js", "", "deep"),
    ] {
        let path = root.join(file);
        if !old.is_empty() {
            fs::write(&path, format!("{old}\n")).unwrap();
        }
        apply(root, &patch(file, old, new)).unwrap();
        if new.is_empty() {
            assert!(!path.exists())
        } else {
            assert_eq!(fs::read_to_string(path).unwrap(), format!("{new}\n"))
        }
    }
}
#[test]
fn empty_patch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.js");
    fs::write(&path, "unchanged\n").unwrap();
    apply(dir.path(), "").unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "unchanged\n");
    assert!(apply(dir.path(), "diff --git a/index.js b/index.js\n").is_err());
}
#[test]
fn failed_context() {
    for (file, initial, old, new) in [
        (
            "index.js",
            Some("totally different content"),
            "const v = 1",
            "const v = 2",
        ),
        ("gone.js", Some("different content"), "original", ""),
        ("gone.js", None, "original", ""),
        ("added.js", Some("already here"), "", "new"),
        ("index.js", None, "a", "b"),
        ("foo/bar.js", None, "", "new"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(file);
        fs::write(dir.path().join("foo"), "file").unwrap();
        if let Some(s) = initial {
            fs::write(&path, format!("{s}\n")).unwrap();
        }
        assert_eq!(
            apply(dir.path(), &patch(file, old, new)).unwrap_err().code,
            "EPATCHFAILED"
        );
        assert_eq!(
            fs::read_to_string(path).ok(),
            initial.map(|s| format!("{s}\n"))
        );
    }
}
#[test]
fn confined_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("package");
    fs::create_dir(&root).unwrap();
    let outside = dir.path().join("escape.js");
    for name in ["../escape.js", outside.to_str().unwrap()] {
        assert_eq!(
            apply(&root, &patch(name, "", "content")).unwrap_err().code,
            "EPATCHUNSAFE"
        );
        assert!(!outside.exists());
    }
    fs::write(&outside, "secret\n").unwrap();
    assert_eq!(
        apply(&root, &patch("../escape.js", "secret", ""))
            .unwrap_err()
            .code,
        "EPATCHUNSAFE"
    );
    assert_eq!(fs::read_to_string(outside).unwrap(), "secret\n");
}
#[test]
fn multi_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("a.js"), "aaa\n").unwrap();
    fs::write(root.join("del.js"), "d\n").unwrap();
    apply(
        root,
        &(patch("a.js", "aaa", "AAA") + &patch("b.js", "", "bbb") + &patch("del.js", "d", "")),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(root.join("a.js")).unwrap(), "AAA\n");
    assert_eq!(fs::read_to_string(root.join("b.js")).unwrap(), "bbb\n");
    assert!(!root.join("del.js").exists());
}

#[test]
fn selectors() {
    for (key, name, spec) in [
        ("lodash", "lodash", None),
        ("lodash@4.17.21", "lodash", Some("4.17.21")),
        ("lodash@^4.0.0", "lodash", Some("^4.0.0")),
        ("@babel/core@7.23.0", "@babel/core", Some("7.23.0")),
        ("@babel/core", "@babel/core", None),
    ] {
        assert_eq!(parse_selector(key), (name, spec));
    }
    let keys = ["lodash@4.17.21", "lodash@^4.0.0", "lodash"];
    for (i, version) in ["4.17.21", "4.5.0", "3.0.0"].into_iter().enumerate() {
        assert_eq!(
            match_selector(keys[i..].iter().copied(), "lodash", version),
            Ok(Some(keys[i]))
        );
    }
    for (name, v) in [("lodash", "5.0.0"), ("other", "1.0.0")] {
        assert_eq!(match_selector(keys[..1].iter().copied(), name, v), Ok(None));
    }
}
#[test]
fn overlapping_ranges() {
    let wide = "x@>=1.0.0 <3.0.0";
    let narrow = "x@>=1.5.0 <2.0.0";
    for keys in [[wide, narrow], [narrow, wide]] {
        assert_eq!(
            match_selector(keys.into_iter(), "x", "1.7.0"),
            Ok(Some(narrow))
        );
    }
    let ambiguous = ["x@>=1.0.0 <2.0.0", "x@>=1.5.0 <3.0.0"];
    assert_eq!(
        match_selector(ambiguous.into_iter(), "x", "1.7.0"),
        Err(ambiguous.to_vec())
    );
}
