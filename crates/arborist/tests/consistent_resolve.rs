//! npm/cli workspaces/arborist/test/consistent-resolve.js.
use modpkg_arborist::consistent_resolve::consistent_resolve;
use serde_json::json;
use std::path::Path;

fn resolve(raw: &str) -> String {
    consistent_resolve(Some(&json!(raw)), Path::new("."), None, false).unwrap()
}

#[test]
fn file_and_directory_paths() {
    let to = std::path::absolute("/foo").unwrap();
    let from = to.join("bar");
    for (raw, file) in [
        ("/foo/bar/baz", "baz"),
        ("./baz", "baz"),
        ("/foo/bar/baz.tgz", "baz.tgz"),
        ("baz.tgz", "baz.tgz"),
        ("file:/foo/bar/baz", "baz"),
        ("file:baz", "baz"),
        ("file:/foo/bar/baz.tgz", "baz.tgz"),
        ("file:baz.tgz", "baz.tgz"),
    ] {
        let value = json!(raw);
        let cr = |base, rel| consistent_resolve(Some(&value), &from, base, rel).unwrap();
        let absolute = format!("file:{}", from.join(file).display());
        assert_eq!(cr(Some(&to), true), format!("file:bar/{file}"), "{raw}");
        assert_eq!(cr(Some(&to), false), absolute, "{raw}");
        for rel in [true, false] {
            assert_eq!(cr(None, rel), absolute, "{raw}");
            // npm/cli 7acc3775 treats an empty toPath as unset too.
            assert_eq!(cr(Some(Path::new("")), rel), absolute, "{raw}");
        }
    }
}

#[test]
fn hosted_git() {
    let ssh = "git+ssh://git@github.com/a/b.git";
    let https = "git+https://github.com/a/b.git";
    let hash = "#0000000000000000000000000000000000000000";
    for (raw, url) in [
        ("a/b", ssh),
        ("github:a/b", ssh),
        ("git+https://github.com/a/b", https),
        ("git://github.com/a/b", ssh),
        ("git+ssh://git@github.com/a/b", ssh),
        (https, https),
        ("git://github.com/a/b.git", ssh),
        (ssh, ssh),
    ] {
        assert_eq!(resolve(raw), url);
        let expected = format!("{url}{hash}");
        assert_eq!(resolve(&format!("{raw}{hash}")), expected);
        assert_eq!(resolve(&format!("xyz@{raw}{hash}")), expected);
    }
    let auth = "git+https://user:pass@github.com/a/b.git";
    assert_eq!(resolve(auth), auth);
}

#[test]
fn other_urls() {
    for raw in [
        "git+https://x.com/y.git#0000000000000000000000000000000000000000",
        "http://x.com/y.tgz",
    ] {
        assert_eq!(resolve(raw), raw);
        assert_eq!(resolve(&format!("xyz@{raw}")), raw);
    }
}

#[test]
fn falsey_inputs() {
    for raw in [None, Some(json!(null)), Some(json!(0)), Some(json!(false))] {
        let result = consistent_resolve(raw.as_ref(), Path::new("."), None, false);
        assert_eq!(result, None);
    }
}

#[test]
fn registry_and_invalid_inputs() {
    assert_eq!(resolve("foo@latest"), "latest");
    assert_eq!(resolve("foo"), "foo");
    let invalid = "not ! a : v@lid t*A*g";
    assert_eq!(resolve(invalid), invalid);
}

#[cfg(windows)]
#[test]
fn drive_absolute_and_cross_drive() {
    let raw = json!("file:///C:/foo/bar/baz.tgz");
    let from = Path::new(r"C:\foo\bar");
    let to = Path::new(r"C:\foo");
    let other = Path::new(r"D:\foo");
    let cr = |base| consistent_resolve(Some(&raw), from, Some(base), true).unwrap();
    assert_eq!(cr(to), "file:bar/baz.tgz");
    assert_eq!(cr(other), "file:C:/foo/bar/baz.tgz");
}
