//! Snapshots translated from libnpmdiff/test/format-diff.js.
use modpkg_libnpmdiff::{Options, diff};
use std::fs;

const OLD: &str = "\"use strict\"\nmodule.exports = \"foo\"\n";
const NEW: &str = "\"use strict\"\nmodule.exports = \"foobar\"\n";

fn compare(name: &str, a: Option<&str>, b: Option<&str>, opts: Options) -> String {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (dir, version, source) in [("a", "1.0.0", a), ("b", "2.0.0", b)] {
        let dir = root.join(dir);
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            serde_json::json!({"name":"fixture","version":version}).to_string(),
        )
        .unwrap();
        if let Some(source) = source {
            fs::write(dir.join(name), source).unwrap()
        }
    }
    diff(
        &["./a".into(), "./b".into()],
        root,
        &Options {
            files: vec![name.into()],
            ..opts
        },
    )
    .unwrap()
}

#[test]
fn format_simple_diff() {
    assert_eq!(
        compare("foo.js", Some(OLD), Some(NEW), Options::default()),
        "diff --git a/foo.js b/foo.js\nindex v1.0.0..v2.0.0 100644\n--- a/foo.js\n+++ b/foo.js\n@@ -1,2 +1,2 @@\n \"use strict\"\n-module.exports = \"foo\"\n+module.exports = \"foobar\""
    );
    assert_eq!(
        compare("foo.js", Some(OLD), Some(OLD), Options::default()),
        ""
    );
}

#[test]
fn added_and_removed() {
    assert_eq!(
        compare("foo.js", Some(OLD), None, Options::default()),
        "diff --git a/foo.js b/foo.js\ndeleted file mode 100644\nindex v1.0.0..v2.0.0 \n--- a/foo.js\n+++ b/foo.js\n@@ -1,2 +0,0 @@\n-\"use strict\"\n-module.exports = \"foo\""
    );
    assert_eq!(
        compare("foo.js", None, Some(OLD), Options::default()),
        "diff --git a/foo.js b/foo.js\nnew file mode 100644\nindex v1.0.0..v2.0.0 \n--- a/foo.js\n+++ b/foo.js\n@@ -0,0 +1,2 @@\n+\"use strict\"\n+module.exports = \"foo\""
    );
}

#[test]
fn binary_file() {
    assert_eq!(
        compare("foo.jpg", Some(OLD), Some(NEW), Options::default()),
        "diff --git a/foo.jpg b/foo.jpg\nindex v1.0.0..v2.0.0 100644\n--- a/foo.jpg\n+++ b/foo.jpg"
    );
    assert!(
        compare(
            "foo.jpg",
            Some(OLD),
            Some(NEW),
            Options {
                text: true,
                ..Default::default()
            }
        )
        .contains("@@ -1,2 +1,2 @@")
    );
}

#[test]
fn zero_context_and_space() {
    let result = compare(
        "foo.js",
        Some(OLD),
        Some(NEW),
        Options {
            unified: 0,
            ..Default::default()
        },
    );
    assert!(result.contains("@@ -2,1 +2,1 @@"), "{result}");
    assert!(!result.contains("strict"));
    let result = compare(
        "foo.js",
        Some(OLD),
        Some(&format!("  {OLD}")),
        Options {
            ignore_space: true,
            ..Default::default()
        },
    );
    assert!(!result.contains("@@"));
}

#[test]
fn invalid_args() {
    assert!(
        diff(&[], std::path::Path::new("."), &Options::default())
            .unwrap_err()
            .starts_with("EDIFFARGS")
    );
}
