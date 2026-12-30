//! Request selection from npm/cli workspaces/arborist/lib/spec-from-lock.js.
use crate::node::truthy;
use modpkg_npm_package_arg::{resolve, Kind, PackageSpec};
use serde_json::Value;
use std::path::Path;

pub fn spec_from_lock(name: &str, lock: &Value, base: &Path) -> Option<PackageSpec> {
    let field = |key: &str| lock[key].as_str().filter(|s| !s.is_empty());
    let parse = |raw: &str| resolve(Some(name), raw, base).ok();
    let version = match field("version") {
        Some(raw) => {
            let spec = parse(raw)?;
            if truthy(&lock["integrity"]) || spec.kind == Kind::Git {
                return Some(spec);
            }
            Some(spec)
        }
        // A truthy non-string fails both npa.resolve attempts. Do not
        // fall through to a different origin from the same record.
        None if truthy(&lock["version"]) => return None,
        None => None,
    };
    // npm's final npa.resolve(name, lock.version, where) still produces
    // an empty registry range when version was omitted. The raw request
    // retains JS's distinction between an absent, null and empty field.
    let fallback = || {
        let raw = match lock.get("version") {
            None => "undefined",
            Some(Value::Null) => "null",
            Some(Value::Bool(false)) => "false",
            Some(Value::Number(n)) if n.as_f64() == Some(0.0) => "0",
            Some(Value::String(s)) if s.is_empty() => "",
            _ => return None,
        };
        let mut spec = parse("")?;
        spec.raw = format!("{name}@{raw}");
        Some(spec)
    };
    let resolved = field("resolved");
    if truthy(&lock["from"]) {
        let Some(from) = field("from").and_then(parse) else {
            return version.or_else(fallback);
        };
        if from.registry == Some(true) && version.is_some() {
            return version;
        }
        if !truthy(&lock["resolved"]) {
            return Some(from);
        }
    }
    resolved.and_then(parse).or(version).or_else(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Pinned npm/cli tap-snapshots/test/spec-from-lock.js.test.cjs in
    // declaration order. JS undefined projects to null and hosted Git
    // objects project to the provider supported by PackageSpec.hosted.
    fn snapshot(spec: Option<&PackageSpec>, cwd: &Path) -> Value {
        let Some(spec) = spec else {
            return json!({});
        };
        let mut out = serde_json::to_value(spec).unwrap();
        assert_eq!(
            out.as_object_mut().unwrap().shift_remove("subSpec"),
            Some(Value::Null)
        );
        out["hosted"] = json!(spec.hosted);
        let normalize = |value: &str| {
            let mut text = value.replace('\\', "/");
            let start = if text.starts_with("file:") { 5 } else { 0 };
            if text.as_bytes().get(start + 1) == Some(&b':')
                && text.as_bytes()[start].is_ascii_alphabetic()
            {
                text.replace_range(start..start + 2, "");
            }
            text
        };
        let here = normalize(&cwd.to_string_lossy());
        let parent = normalize(&cwd.parent().unwrap().to_string_lossy());
        for field in ["where", "fetchSpec", "saveSpec"] {
            if let Some(text) = out[field].as_str() {
                out[field] = normalize(text)
                    .replace(&here, "{CWD}")
                    .replace(&parent, "{..}")
                    .into();
            }
        }
        out
    }

    #[test]
    fn omitted_version_falls_back_to_an_empty_request() {
        let cwd = Path::new(".");
        for (metadata, raw) in [
            (json!({}), "x@undefined"),
            (json!({"version":null}), "x@null"),
            (json!({"version":false}), "x@false"),
            (json!({"version":0}), "x@0"),
            (json!({"version":""}), "x@"),
            (json!({"from":"bad:request"}), "x@undefined"),
            (json!({"resolved":"bad:request"}), "x@undefined"),
        ] {
            let result = spec_from_lock("x", &metadata, cwd).unwrap();
            assert_eq!(result.raw, raw);
            assert_eq!(result.raw_spec, "");
            assert_eq!(result.kind, Kind::Range);
            assert_eq!(result.registry, Some(true));
            assert_eq!(result.fetch_spec.as_deref(), Some(""));
        }
        // A missing version cannot shadow a valid legacy selector.
        let from = spec_from_lock("x", &json!({"from":"^1"}), cwd).unwrap();
        assert_eq!(from.raw_spec, "^1");
        assert!(spec_from_lock("x", &json!({"version":"bad:request"}), cwd).is_none());
    }

    // npm/cli@7acc3775 test/spec-from-lock.js "version and integrity"
    // and lib/spec-from-lock.js. Malformed fields exercise its two tries.
    #[test]
    fn non_string_legacy_fields_observe_npa_fallback_order() {
        let cwd = Path::new(".");
        let url = "https://example.test/x.tgz";
        for value in [json!(true), json!(1), json!([]), json!({})] {
            let invalid = json!({"version":value,"resolved":url});
            assert!(spec_from_lock("x", &invalid, cwd).is_none());
            for field in ["from", "integrity"] {
                let data = json!({"version":"1.0.0","resolved":url,(field):value});
                let chosen = spec_from_lock("x", &data, cwd).unwrap();
                assert_eq!(chosen.kind, Kind::Version);
            }
            let data = json!({"version":"1.0.0","from":"file:other","resolved":value});
            let chosen = spec_from_lock("x", &data, cwd).unwrap();
            assert_eq!(chosen.kind, Kind::Version);
        }
        for field in ["version", "from", "integrity"] {
            let mut data = json!({"version":"1.0.0","resolved":url});
            data[field] = json!(false);
            let chosen = spec_from_lock("x", &data, cwd).unwrap();
            assert_eq!(chosen.kind, Kind::Remote);
        }
    }

    #[test]
    fn legacy_sources() {
        let cwd = std::env::current_dir().unwrap();
        let git = concat!(
            "git+ssh://git@github.com/isaacs/abbrev-js#",
            "a9ee72ebc8fe3975f1b0c7aeb3a8f2a806a432eb"
        );
        let file = "file:x-1.2.3.tgz";
        let path = "/path/to/x-1.2.3.tgz";
        let directory = "file:../some/path";
        let mut expected_cases = serde_json::from_str::<Vec<Value>>(include_str!(
            "../tests/fixtures/spec-from-lock.json"
        ))
        .unwrap()
        .into_iter();
        let mut check = |name: &str, lock: Value, expected: &str, kind: Kind| {
            let actual = spec_from_lock(name, &lock, &cwd).unwrap();
            assert_eq!(actual.kind, kind);
            assert_eq!(actual.raw_spec, expected);
            assert_eq!(
                snapshot(Some(&actual), &cwd),
                expected_cases.next().unwrap()
            );
            assert_eq!(actual, resolve(Some(name), expected, &cwd).unwrap());
        };
        let pin = json!({"version":"1.2.3","integrity":"integral"});
        check("x", pin, "1.2.3", Kind::Version);
        let repo = json!({"version":git,"from":"github:isaacs/abbrev-js#some-ref"});
        check("gitthing", repo, git, Kind::Git);
        check("legacy", json!({"from":"1.2.3"}), "1.2.3", Kind::Version);
        let local = json!({"version":"foo.tgz","integrity":"integral"});
        check("x", local, "foo.tgz", Kind::File);
        let registry = json!({
            "version":"1.2.3","from":"^1.2.0","shasum":"deadbeef0cafebad",
            "resolved":"https://registry.npmjs.org/x/-/x-1.2.3.tgz"
        });
        check("x", registry, "1.2.3", Kind::Version);
        let from = json!({"version":file,"from":"x-1.2.3.tgz"});
        check("x", from, "x-1.2.3.tgz", Kind::File);
        let resolved = json!({"version":file,"resolved":path});
        check("x", resolved, path, Kind::File);
        let both = json!({"version":file,"from":file,"resolved":path});
        check("x", both, path, Kind::File);
        let dir = json!({"version":directory});
        check("x", dir, directory, Kind::Directory);
        let bad = json!({
            "version":"url:// not even close to a ! valid @ npm @ specifier",
            "resolved":"this: is: also: not: valid!"
        });
        let invalid = spec_from_lock("really bad and invalid", &bad, &cwd);
        assert!(invalid.is_none());
        assert_eq!(
            snapshot(invalid.as_ref(), &cwd),
            expected_cases.next().unwrap()
        );
        assert_eq!(expected_cases.next(), None);
    }
}
