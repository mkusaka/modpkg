//! Translated from workspaces/libnpmdiff/test/format-diff.js and
//! should-print-patch.js. Expected output is from the pinned TAP snapshots.
use super::{
    Options,
    format_diff::{binary, format},
    untar::{File, Source},
};
const OLD: &str = "\"use strict\"\nmodule.exports = \"foo\"\n";
const NEW: &str = "\"use strict\"\nmodule.exports = \"foobar\"\n";

fn source(version: &str, files: &[(&str, &str, &str)]) -> Source {
    let mut source = Source {
        version: version.into(),
        ..Default::default()
    };
    for &(name, mode, data) in files {
        source.files.push(name.into());
        source.refs.insert(
            name.into(),
            File {
                mode: mode.into(),
                data: data.into(),
            },
        );
    }
    source
}
fn check(case: &str, a: &Source, b: &Source, opts: Options) {
    let snapshots: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/format-diff.json")).unwrap();
    assert_eq!(format(a, b, &opts), snapshots[case], "{case}");
}

#[test]
fn filename_extensions() {
    for name in [
        "LICENSE",
        ".gitignore",
        "foo.md",
        "./bar.txt",
        "/a/b/c/bar.html",
    ] {
        assert!(!binary(name));
    }
    for name in ["foo.exe", "./foo.jpg", "/a/b/c/bar.bin"] {
        assert!(binary(name));
        let a = source("1.0.0", &[(name, "100644", OLD)]);
        let b = source("2.0.0", &[(name, "100644", NEW)]);
        assert!(!format(&a, &b, &Default::default()).contains("@@"));
        assert!(
            format(
                &a,
                &b,
                &Options {
                    text: true,
                    ..Default::default()
                }
            )
            .contains("@@")
        );
    }
}

#[test]
fn executable_mode_changes() {
    let a = source("1.0.0", &[("foo.js", "100644", OLD)]);
    let b = source("2.0.0", &[("foo.js", "100755", OLD)]);
    check("changed file mode", &a, &b, Options::default());
    check("added file", &source("1.0.0", &[]), &b, Options::default());
    let empty = source("1.0.0", &[("foo.jpg", "", "")]);
    assert_eq!(format(&empty, &empty, &Options::default()), "");
}

#[test]
fn output_options() {
    let a = source("1.0.0", &[("foo.js", "100644", OLD)]);
    let b = source("2.0.0", &[("foo.js", "100644", NEW)]);
    check(
        "colored output",
        &a,
        &b,
        Options {
            color: true,
            ..Default::default()
        },
    );
    check(
        "respect --tag-version-prefix option",
        &a,
        &b,
        Options {
            tag_prefix: "b".into(),
            ..Default::default()
        },
    );
    check(
        "noPrefix",
        &a,
        &b,
        Options {
            src_prefix: String::new(),
            dst_prefix: String::new(),
            ..Default::default()
        },
    );
}

#[test]
fn custom_context_and_whitespace() {
    let a = source(
        "1.0.0",
        &[(
            "foo.js",
            "100644",
            "\"use strict\"\nconst a = \"a\"\nconst b = \"b\"\nconst c = \"c\"\nmodule.exports = () => a+\nb+\nc\n",
        )],
    );
    let b = source(
        "2.0.0",
        &[(
            "foo.js",
            "100644",
            "\"use strict\"\nconst a = \"a\"\n  const b = \"b\"\n  const c = \"c\"\n  const d = \"d\"\nmodule.exports = () => a+\nb+\nc+\nd\n",
        )],
    );
    check(
        "diff options",
        &a,
        &b,
        Options {
            src_prefix: "before/".into(),
            dst_prefix: "after/".into(),
            unified: 1,
            ignore_space: true,
            ..Default::default()
        },
    );
    check(
        "diffUnified=0",
        &a,
        &b,
        Options {
            unified: 0,
            ..Default::default()
        },
    );
}

#[test]
fn multiple_files() {
    let bar = (
        "lib/bar.js",
        "100644",
        "\"use strict\"\nmodule.exports = \"bar\"\n",
    );
    let a = source(
        "1.0.0",
        &[
            ("foo.js", "100644", OLD),
            bar,
            (
                "lib/utils.js",
                "100644",
                "\"use strict\"\nconst bar = require(\"./bar.js\")\nmodule.exports = () => bar\n",
            ),
        ],
    );
    let b = source(
        "1.1.1",
        &[
            ("foo.js", "100644", NEW),
            bar,
            (
                "lib/utils.js",
                "100644",
                "\"use strict\"\nconst bar = require(\"./bar.js\")\nmodule.exports =\n  () => bar + \"util\"\n",
            ),
        ],
    );
    check("format multiple files patch", &a, &b, Options::default());
    check(
        "using --name-only option",
        &a,
        &b,
        Options {
            name_only: true,
            ..Default::default()
        },
    );
}

// Rebuild the two upstream tar fixtures from their entry names. The tests
// inspect only LICENSE and lib/utils/b.js; the other file payloads are
// reduced so the 300 KiB fixture lockfile need not be vendored.
fn archive(root: &std::path::Path, files: &[(&str, &str)]) {
    use flate2::{Compression, write::GzEncoder};
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for &(name, text) in files {
        let mut header = tar::Header::new_gnu();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, text.as_bytes()).unwrap();
    }
    std::fs::write(
        root.join("fixture.tgz"),
        tar.into_inner().unwrap().finish().unwrap(),
    )
    .unwrap();
}

fn check_files(root: &std::path::Path, filters: &[&str], expected: &[&str]) -> Source {
    let source = crate::untar::read(
        "./fixture.tgz",
        root,
        &filters.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(source.files, expected);
    assert_eq!(source.refs.len(), expected.len());
    for &name in expected {
        assert!(!source.refs[name].data.is_empty());
    }
    source
}

#[test]
fn simple_tarball_with_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let license = include_str!("../tests/fixtures/LICENSE.simple-output");
    archive(
        root,
        &[
            ("package/LICENSE", license),
            ("package/index.js", "main"),
            ("package/package.json", r#"{"version":"2.2.1"}"#),
            ("package/README.md", "readme"),
        ],
    );
    let all = check_files(
        root,
        &[],
        &["LICENSE", "index.js", "package.json", "README.md"],
    );
    assert_eq!(all.refs["LICENSE"].data, license.as_bytes());
    assert_eq!(all.version, "2.2.1");
    check_files(
        root,
        &["./LICENSE", "missing-file", "README.md"],
        &["LICENSE", "README.md"],
    );
    check_files(root, &["non-matching-pattern"], &[]);
}

#[test]
fn nested_tarball_and_globs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    archive(
        root,
        &[
            ("./lib/index.js", "a"),
            ("./lib/utils/b.js", "module.exports = 'b'\n"),
            ("./package-lock.json", "{}"),
            ("./package.json", r#"{"version":"1.0.0"}"#),
            ("./test/index.js", "c"),
            ("./test/utils/b.js", "d"),
        ],
    );
    let all = check_files(
        root,
        &[],
        &[
            "lib/index.js",
            "lib/utils/b.js",
            "package-lock.json",
            "package.json",
            "test/index.js",
            "test/utils/b.js",
        ],
    );
    assert_eq!(all.refs["lib/utils/b.js"].data, b"module.exports = 'b'\n");
    check_files(
        root,
        &["./lib/**", "*-lock.json", "test\\*"],
        &[
            "lib/index.js",
            "lib/utils/b.js",
            "package-lock.json",
            "test/index.js",
        ],
    );
    check_files(
        root,
        &["*.js"],
        &[
            "lib/index.js",
            "lib/utils/b.js",
            "test/index.js",
            "test/utils/b.js",
        ],
    );
    check_files(root, &["index.js"], &[]);
    check_files(root, &["lib"], &["lib/index.js", "lib/utils/b.js"]);
    check_files(root, &["./test/"], &["test/index.js", "test/utils/b.js"]);
}

#[test]
fn archive_rejects_invalid_names_and_corrupt_trailers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in [
        "package/../other",
        "package/dir\\name",
        "package/a\nb",
        "/absolute",
        "../other",
    ] {
        archive(root, &[("package/package.json", "{}"), (name, "x")]);
        assert!(crate::untar::read("./fixture.tgz", root, &[]).is_err());
    }
    archive(
        root,
        &[
            ("package/package.json", "{}"),
            ("package/x", "first"),
            ("package/x", "last"),
        ],
    );
    let source = check_files(root, &[], &["package.json", "x"]);
    assert_eq!(source.refs["x"].data, b"last");
    let path = root.join("fixture.tgz");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.truncate(bytes.len() - 5);
    std::fs::write(&path, bytes).unwrap();
    assert!(crate::untar::read("./fixture.tgz", root, &[]).is_err());
}

#[test]
fn installed_files_include_executable_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["node_modules/a", "node_modules/@scope/a"] {
        let path = root.join(dir);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("package.json"),
            r#"{"name":"a","version":"1.0.0","bin":{"a":"index.js"}}"#,
        )
        .unwrap();
        std::fs::write(path.join("index.js"), "").unwrap();
        let source = crate::untar::read(&format!("./{dir}"), root, &[]).unwrap();
        assert_eq!(source.files, ["index.js", "package.json"]);
        assert_eq!(source.refs["index.js"].mode, "100755");
    }
}

#[cfg(unix)]
#[test]
fn installed_in_linked_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("packages/a/node_modules/b")).unwrap();
    std::fs::write(
        root.join("packages/a/node_modules/b/package.json"),
        r#"{"name":"b","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../packages/a", root.join("node_modules/a")).unwrap();
    for base in ["node_modules/a", "packages/a"] {
        let source = crate::untar::read(&format!("./{base}/node_modules/b"), root, &[]).unwrap();
        assert_eq!(source.files, ["package.json"]);
    }
}

#[test]
fn only_named_registry_specs_delegate_to_registry_transport() {
    use crate::{RegistryTarball, diff_with_registry};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    archive(
        root,
        &[(
            "package/package.json",
            r#"{"name":"abbrev","version":"1.0.0"}"#,
        )],
    );
    let run = |raw: &str| {
        let calls = std::cell::Cell::new(0);
        let result = diff_with_registry(
            &[raw.into(), "./fixture.tgz".into()],
            root,
            &Options::default(),
            |name, spec| {
                calls.set(calls.get() + 1);
                assert_eq!(name, "abbrev");
                assert_eq!(spec, "1.0.0");
                Ok(RegistryTarball {
                    version: "1.0.0".into(),
                    bytes: std::fs::read(root.join("fixture.tgz")).unwrap(),
                })
            },
        );
        (result, calls.get())
    };
    for raw in ["abbrev@1.0.0", "alias@npm:abbrev@1.0.0"] {
        let (result, calls) = run(raw);
        assert_eq!(result.unwrap(), "");
        assert_eq!(calls, 1);
    }
    for raw in ["https://example.com/foo.tgz", "", "@"] {
        let (result, calls) = run(raw);
        assert!(result.is_err());
        assert_eq!(calls, 0);
    }
    for pkg in [
        r#"{"name":"unrelated","version":"1.0.0"}"#,
        r#"{"name":"abbrev","version":"2.0.0"}"#,
    ] {
        archive(root, &[("package/package.json", pkg)]);
        assert!(
            run("abbrev@1.0.0")
                .0
                .unwrap_err()
                .starts_with("EMANIFESTMISMATCH")
        );
    }
}

#[test]
fn outside_node_modules_uses_packlist_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let package = root.join("packages/a");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::write(package.join("prepare.js"), "").unwrap();
    let source = crate::untar::read("./packages/a", root, &[]).unwrap();
    assert_eq!(source.files, ["prepare.js", "package.json"]);
}
