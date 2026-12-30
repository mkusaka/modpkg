//! Test tables transcribed from npm-package-arg/test/*.js (ISC, see LICENSE).
use modpkg_npm_package_arg::{Kind, npa, resolve, to_purl};
use serde_json::Value;
use std::path::Path;

// npm-package-arg e63b9418 lib/npa.js npa, resolve and fromRegistry.
#[test]
fn implicit_wildcards_and_empty_selectors_keep_their_original_spelling() {
    let base = Path::new(".");
    for (request, raw, spec) in [
        (npa("pkg", base), "pkg", "*"),
        (npa("pkg@", base), "pkg@", "*"),
        (npa("@org/pkg", base), "@org/pkg", "*"),
        (npa("", base), "", ""),
        (resolve(Some("pkg"), "", base), "pkg@", ""),
        (resolve(None, "*", base), "*", "*"),
    ] {
        let parsed = request.unwrap();
        assert_eq!(parsed.raw, raw);
        assert_eq!(parsed.raw_spec, spec);
        assert_eq!(parsed.fetch_spec.as_deref(), Some(spec));
        assert_eq!(parsed.registry, Some(true));
        assert_eq!(parsed.kind, Kind::Range);
    }
    let alias = npa("x@npm:foo", base).unwrap();
    assert_eq!(alias.kind, Kind::Alias);
    assert_eq!(*alias.sub_spec.unwrap(), npa("foo", base).unwrap());
}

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
// npm/npm-package-arg e63b9418 test/basic.js "foo@npm:bar" and
// lib/npa.js Result.toJSON. Check own JSON properties, not just indexing.
#[test]
fn result_json_distinguishes_missing_fields_from_explicit_nulls() {
    let parse = |arg: &str| serde_json::to_value(npa(arg, Path::new(".")).unwrap()).unwrap();
    assert_eq!(
        parse("foo@npm:bar"),
        serde_json::json!({
            "type":"alias", "registry":true, "raw":"foo@npm:bar",
            "name":"foo", "escapedName":"foo", "rawSpec":"npm:bar",
            "saveSpec":null, "fetchSpec":null,
            "subSpec":{
                "type":"range", "registry":true, "raw":"bar",
                "name":"bar", "escapedName":"bar", "rawSpec":"*",
                "saveSpec":null, "fetchSpec":"*"
            }
        })
    );
    assert_eq!(
        parse("foo/bar"),
        serde_json::json!({
            "type":"git", "raw":"foo/bar", "rawSpec":"foo/bar",
            "saveSpec":"github:foo/bar", "fetchSpec":null, "gitCommittish":null
        })
    );
    for suffix in ["path:dist", "semver:2", "other:unused"] {
        let spec = parse(&format!("github:foo/bar#{suffix}"));
        assert!(spec.get("gitCommittish").is_none(), "{suffix}");
        assert!(spec.get("hosted").is_none());
    }
    assert_eq!(parse("foo/bar#::semver:1")["gitCommittish"], "");

    // npm-package-arg e63b9418 fromHostedGit uses hosted.committish,
    // even when decoding the project introduces a '#' in saveSpec.
    let escaped = parse("github:org/foo%23name");
    assert_eq!(escaped["saveSpec"], "github:org/foo#name");
    assert_eq!(escaped.get("gitCommittish"), Some(&serde_json::Value::Null));
    let subdir = parse("github:org/foo%23name#path:lib");
    assert_eq!(subdir["gitSubdir"], "/lib");
    assert!(subdir.get("gitCommittish").is_none());

    // lib/npa.js fromHostedGit passes the /tree/ ref to setGitAttrs.
    for suffix in ["semver:v2", "path:pkg", "other:unused"] {
        let spec = parse(&format!("https://github.com/org/project/tree/{suffix}"));
        assert!(spec.get("gitCommittish").is_none(), "{suffix}");
        assert_eq!(
            spec["saveSpec"],
            format!("git+https://github.com/org/project.git#{suffix}")
        );
    }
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

// npm-package-arg lib/npa.js resolves a falsy where to process.cwd().
#[test]
fn empty_file_base_uses_current_directory() {
    let cwd = std::env::current_dir().unwrap();
    let spec = npa("file:./test", Path::new("")).unwrap();
    assert_eq!(spec.base.as_deref(), Some(cwd.as_path()));
    assert_eq!(spec, npa("file:./test", &cwd).unwrap());
}

#[test]
fn reuse_parsed_spec() {
    use std::borrow::Cow;
    // npm-package-arg/test/basic.js:667-755. The Rust object API takes
    // the spec fields directly, with an explicit working directory.
    let root = std::env::current_dir().unwrap();
    let stored = root.join("here");
    let overriding = root.join("whatnot");
    let version = resolve(Some("foo"), "1.2.3", &overriding).unwrap();
    assert_eq!(version.to_string(), "foo@1.2.3");
    assert_eq!(version.reparse(None).unwrap().to_string(), "foo@1.2.3");
    let git = "git+http://foo.com/bar";
    assert_eq!(npa(git, &root).unwrap().to_string(), git);
    let local = npa("./foo/bar", &stored).unwrap();
    for (base, expected) in [(None, &stored), (Some(overriding.as_path()), &overriding)] {
        let parsed = local.reparse(base).unwrap();
        let path = Path::new(parsed.fetch_spec.as_deref().unwrap());
        assert_eq!(path, expected.join("foo/bar"));
    }

    for (name, raw, expected) in [
        (Some("bar"), "./foo/bar", "bar@./foo/bar"),
        (None, "./x/y", "./x/y"),
        (None, "", ""),
    ] {
        let mut result = resolve(name, raw, &root).unwrap();
        result.save_spec = None;
        result.fetch_spec = None;
        assert_eq!(result.to_string(), expected);
    }
    let input = npa("foo@1.2.3", &root).unwrap();
    assert_eq!(input.reparse(None).unwrap().to_string(), "foo@1.2.3");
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
    assert_ne!(moved.fetch_spec.as_deref(), Some("/there/foo"));

    for bad in [
        "this is not a \0 valid package name or url",
        "gopher://yea right",
        "foo@npm:bar@npm:baz",
        "foo@npm:",
        "foo@npm:foo/bar",
    ] {
        assert!(npa(bad, &root).is_err(), "{bad:?}");
    }
    assert!(resolve(Some("invalid/name"), "1.0.0", &root).is_err());

    let base = root.join("test/a/b");
    let resolve_foo = |spec| resolve(Some("foo"), spec, &base).unwrap();
    assert_eq!(resolve_foo("^1.2.3").kind, Kind::Range);
    let file = resolve_foo("file:foo");
    assert_eq!(file.kind, Kind::Directory);
    let fetched = Path::new(file.fetch_spec.as_deref().unwrap());
    assert_eq!(fetched, base.join("foo"));
    for spec in ["../foo/bar", "file:../foo/bar"] {
        assert_eq!(resolve_foo(spec).kind, Kind::Directory);
    }
    assert_eq!(resolve_foo("file:../foo/bar.tgz").kind, Kind::File);
    let unnamed = resolve(None, "4.0.0", &base).unwrap();
    assert_eq!(unnamed.kind, Kind::Version);
    assert!(unnamed.name.is_none());
    let abc = resolve_foo("file:abc");
    assert_eq!(abc.kind, Kind::Directory);
    assert_eq!(abc.raw, "foo@file:abc");
    for path in [
        "./path/to/thing/package@1.2.3/",
        "path/to/thing/package@1.2.3",
    ] {
        let dir = npa(path, &base).unwrap();
        assert!(dir.name.is_none());
        assert_eq!(dir.kind, Kind::Directory);
    }

    let named = resolve(Some("foo"), "1.2.3", here).unwrap();
    assert_eq!(named.reparse(None).unwrap().to_string(), "foo@1.2.3");
    assert_eq!(named.reparse(Some(there)).unwrap().to_string(), "foo@1.2.3");
}
