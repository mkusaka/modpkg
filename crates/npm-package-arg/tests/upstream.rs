//! Test tables transcribed from npm-package-arg/test/*.js (ISC, see LICENSE).
use modpkg_npm_package_arg::{Kind, npa, resolve, to_purl};
use serde_json::Value;
use std::path::Path;

fn has(actual: &Value, expected: &Value, arg: &str) {
    if let Some(map) = expected.as_object() {
        for (field, value) in map {
            let key = format!("{arg}.{field}");
            if key == "file:path/to/foo.tar.gz.saveSpec" {
                // Upstream uses tap.match with a substring for this path.
                assert_eq!(value, "file:path/to/foo");
                assert_eq!(actual[field], "file:path/to/foo.tar.gz");
            } else {
                has(&actual[field], value, &key);
            }
        }
    } else if let Some(path) = expected.as_str().and_then(|s| s.strip_prefix("$HOME/")) {
        assert_eq!(
            actual,
            std::env::home_dir().unwrap().join(path).to_str().unwrap(),
            "{arg}"
        );
    } else {
        assert_eq!(actual, expected, "{arg}");
    }
}

fn table(data: &str, base: &str) {
    let cases: Value = serde_json::from_str(data).unwrap();
    for (arg, expected) in cases.as_object().unwrap() {
        let actual = npa(arg, Path::new(base)).unwrap_or_else(|e| panic!("{arg} {e}"));
        has(&serde_json::to_value(actual).unwrap(), expected, arg);
    }
}

#[cfg(unix)]
#[test]
fn basic() {
    table(include_str!("basic.json"), "/test/a/b");
}
#[cfg(windows)]
#[test]
fn windows() {
    table(include_str!("windows.json"), r"C:\test\path");
}
#[test]
fn github() {
    table(include_str!("github.json"), ".");
}
#[test]
fn gitlab() {
    table(include_str!("gitlab.json"), ".");
}
#[test]
fn bitbucket() {
    table(include_str!("bitbucket.json"), ".");
}

#[test]
fn invalid_url() {
    assert_eq!(
        npa("foo@gopher://goodluckwiththat", Path::new("."))
            .unwrap_err()
            .code,
        "EUNSUPPORTEDPROTOCOL"
    );
}

#[test]
fn purl() {
    let base = Path::new(".");
    for (arg, registry, expected) in [
        ("foo@1.2.3", None, "pkg:npm/foo@1.2.3"),
        (
            "@foo/bar@1.2.3-alpha.1",
            None,
            "pkg:npm/%40foo/bar@1.2.3-alpha.1",
        ),
        (
            "@foo/bar@1.0.0",
            Some("https://npm.pkg.github.com"),
            "pkg:npm/%40foo/bar@1.0.0?repository_url=https://npm.pkg.github.com",
        ),
        (
            "@foo/bar@1.0.0",
            Some("https://registry.npmjs.org"),
            "pkg:npm/%40foo/bar@1.0.0",
        ),
    ] {
        assert_eq!(
            to_purl(&npa(arg, base).unwrap(), registry).unwrap(),
            expected
        );
    }
    assert_eq!(
        resolve(Some("foo/bar"), "1.0.0", base).unwrap_err().code,
        "EINVALIDPACKAGENAME"
    );
    for arg in ["foo@a.b.c", "git+ssh://git@github.com/user/foo#1.2.3"] {
        assert_eq!(
            to_purl(&npa(arg, base).unwrap(), None).unwrap_err().code,
            "EINVALIDPURLTYPE"
        );
    }
}

#[test]
fn realize_package_specifier() {
    use Kind::*;
    let base = Path::new("/test/a/b");
    for (arg, kind) in [
        ("a.tar.gz", File),
        ("a.tar.zst", File),
        ("d", Range),
        ("file:./a.tar.gz", File),
        ("file:./b", Directory),
        ("file:./c", Directory),
        ("file:./d", Directory),
        ("a@a.tar.gz", File),
        ("d@d", Tag),
        ("a@file:./a.tar.gz", File),
        ("b@file:./b", Directory),
        ("c@file:./c", Directory),
        ("d@file:./d", Directory),
        ("e@e/2", Git),
        ("e@1", Range),
        ("e@1.0.0", Version),
    ] {
        assert_eq!(npa(arg, base).unwrap().kind, kind, "{arg}");
    }
    assert_eq!(npa("e@e/2", base).unwrap().hosted, Some("github"));
}

#[test]
fn error_messages() {
    for (arg, message) in [
        (
            "lodash.has@>=^4",
            r#"Invalid tag name ">=^4" of package "lodash.has@>=^4": Tags may not have any characters that encodeURIComponent encodes."#,
        ),
        (
            "lodash.has @^4",
            r#"Invalid package name "lodash.has " of package "lodash.has @^4": name cannot contain leading or trailing spaces; name can only contain URL-friendly characters."#,
        ),
        (
            "user/foo#1234::semver:^1.2.3",
            "cannot override existing committish with a semver range",
        ),
        (
            "user/foo#semver:^1.2.3::1234",
            "cannot override existing semver range with a committish",
        ),
        (
            "user/foo#path:skipped::path:dist",
            "cannot override existing path with a second path",
        ),
        (
            "user/foo#1234::5678",
            "cannot override existing committish with a second committish",
        ),
        (
            "user/foo#semver:^1.0.0::semver:^2.0.0",
            "cannot override existing semver range with a second semver range",
        ),
        ("foo@npm:bar@npm:baz", "nested aliases not supported"),
        ("foo@npm:", "aliases must have a name"),
        ("foo@npm:foo/bar", "aliases only work for registry deps"),
    ] {
        assert_eq!(
            npa(arg, Path::new(".")).unwrap_err().message,
            message,
            "{arg}"
        );
    }
}

#[test]
fn tarball_regex_only_matches_literal_dots() {
    for ext in [
        ".tar.gz", ".tgz", ".tar", ".tar.zst", ".tzst", ".tarXgz", ".tarXzst", ".tar_gz", ".tar gz",
    ] {
        let result = npa(&format!("./package{ext}"), Path::new(".")).unwrap();
        assert_eq!(
            result.kind,
            if ext.contains(['X', '_', ' ']) {
                Kind::Directory
            } else {
                Kind::File
            }
        );
        assert_eq!(result.name, None);
    }
}

#[test]
fn posix() {
    let base = Path::new(".");
    let result = npa("./local", base).unwrap();
    assert_eq!(result.kind, Kind::Directory);
    assert_eq!(result.raw, "./local");
    assert_eq!(
        npa(r"./path\backslash", base).unwrap().raw_spec,
        r"./path\backslash"
    );
}

#[cfg(unix)]
#[test]
fn non_uri_directory_components() {
    for arg in ["/test%dir", "file:/test%dir"] {
        let spec = npa(arg, Path::new("/test/a/b")).unwrap();
        assert_eq!(spec.kind, Kind::Directory);
        assert_eq!(spec.name, None);
        assert_eq!(spec.raw_spec, arg);
        assert_eq!(spec.fetch_spec.as_deref(), Some("/test%dir"));
        assert_eq!(spec.save_spec.as_deref(), Some("file:/test%dir"));
    }
}

#[cfg(unix)]
#[test]
fn non_uri_directory_cwd() {
    let cwd = r#"/tmp/ !"$%&'()*+,-.0123456789:;<=>@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\]^_`abcdefghijklmnopqrstuvwxyz{|}~"#;
    let spec = npa("./", Path::new(cwd)).unwrap();
    assert_eq!(spec.kind, Kind::Directory);
    assert_eq!(spec.base.as_deref(), Some(Path::new(cwd)));
    assert_eq!(spec.name, None);
    assert_eq!(spec.raw_spec, "./");
    assert_eq!(spec.fetch_spec.as_deref(), Some(cwd));
}

// test/basic.js injects a failing URL constructor. An empty base makes
// std::path::absolute fail at the corresponding step in the Rust port.
#[test]
fn invalid_file_url() {
    let err = npa("file:./test", Path::new("")).unwrap_err();
    assert_eq!(err.code, "EINVALIDFILE");
    assert_eq!(err.message, "Invalid file: URL, must comply with RFC 8089");
}

#[test]
fn reuse_parsed_spec() {
    use std::borrow::Cow;
    let here = Path::new("./here");
    let there = Path::new("./there");
    let spec = npa("./foo", here).unwrap();
    for base in [None, Some(here)] {
        let parsed = spec.reparse(base).unwrap();
        assert!(matches!(parsed, Cow::Borrowed(s) if std::ptr::eq(&spec, s)));
    }
    let moved = spec.reparse(Some(there)).unwrap();
    assert!(matches!(moved, Cow::Owned(_)));
    assert_eq!(moved.as_ref(), &npa("./foo", there).unwrap());
    assert_ne!(spec.fetch_spec, moved.fetch_spec);
    let named = resolve(Some("foo"), "1.2.3", here).unwrap();
    assert_eq!(named.reparse(None).unwrap().to_string(), "foo@1.2.3");
    assert_eq!(named.reparse(Some(there)).unwrap().to_string(), "foo@1.2.3");
}
