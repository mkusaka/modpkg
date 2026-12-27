//! npm/cli workspaces/arborist/test/script-allowed.js.
use modpkg_arborist::{script_allowed::is_script_allowed, Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

fn registry(name: &str, version: &str, policy: Value) -> Option<bool> {
    let resolved = format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz");
    is_script_allowed(&policy, &resolved, true)
}

#[test]
fn registry_decisions() {
    for policy in [Value::Null, json!({})] {
        assert_eq!(registry("canvas", "2.11.0", policy), None);
    }
    assert_eq!(
        registry("canvas", "2.11.0", json!({"canvas":true})),
        Some(true)
    );
    assert_eq!(registry("other", "1.0.0", json!({"canvas":true})), None);
    for (version, expected) in [("2.11.0", Some(true)), ("2.11.1", None), ("3.0.0", None)] {
        assert_eq!(
            registry("canvas", version, json!({"canvas@2.11.0":true})),
            expected
        );
    }
    for (version, expected) in [
        ("0.33.2", Some(true)),
        ("0.34.0", Some(true)),
        ("0.33.3", None),
    ] {
        assert_eq!(
            registry("sharp", version, json!({"sharp@0.33.2 || 0.34.0":true})),
            expected
        );
    }
    assert_eq!(
        registry("pkg", "1.0.0", json!({"@@@invalid":true,"pkg":true})),
        Some(true)
    );
    assert_eq!(
        is_script_allowed(
            &json!({"pkg":true}),
            "git+ssh://git@github.com/foo/bar.git#deadbeefcafebabe1234567890abcdef12345678",
            false
        ),
        None
    );
}

#[test]
fn deny_precedes_allow() {
    for policy in [
        json!({"pkg@1.0.0 || 2.0.0":true,"pkg@2.0.0 || 3.0.0":false}),
        json!({"pkg":true,"pkg@2.0.0":false}),
        json!({"pkg@2.0.0":false,"pkg":true}),
    ] {
        assert_eq!(registry("pkg", "2.0.0", policy), Some(false));
    }
    assert_eq!(
        registry("core-js", "3.0.0", json!({"core-js":false})),
        Some(false)
    );
}

fn omitted(alias: &str, name: &str, version: &str, policy: Value) -> Option<bool> {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("node_modules").join(alias);
    let spec = if alias == name {
        version.to_owned()
    } else {
        format!("npm:{name}@{version}")
    };
    let pkg = json!({"name":"app","dependencies":{(alias):spec},"allowScripts":policy});
    let lock = json!({"lockfileVersion":3,"packages":{"":pkg,(format!("node_modules/{alias}")):{"name":name,"version":version,"integrity":"sha512-fixture","hasInstallScript":true}}});
    fs::create_dir_all(&path).unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(
        path.join("package.json"),
        json!({"name":name,"version":version,"scripts":{"install":"echo ran > marker"}})
            .to_string(),
    )
    .unwrap();
    let arb = Arborist::new(root);
    let entries = arb.install_scripts().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, name);
    let decision = entries[0].decision(&policy);
    let report = arb.rebuild(ReifyOptions::default(), &[]).unwrap();
    assert_eq!(report.unreviewed.is_empty(), decision.is_some(), "{policy}");
    assert_eq!(
        path.join("marker").exists(),
        decision == Some(true),
        "{policy}"
    );
    decision
}

#[test]
fn omitted_registry_name_only() {
    for (policy, expected) in [
        (json!({"canvas":true}), Some(true)),
        (json!({"canvas@2.11.0":true}), None),
        (json!({"canvas@3":true}), None),
    ] {
        assert_eq!(omitted("canvas", "canvas", "2.11.0", policy), expected);
    }
}
#[test]
fn omitted_pinned_deny() {
    for (policy, expected) in [
        (json!({"evilpkg@1.0.0":false}), Some(false)),
        (json!({"evilpkg@1.0.0 || 2.0.0":false}), Some(false)),
        (json!({"evilpkg":true,"evilpkg@1.0.0":false}), Some(false)),
        (json!({"evilpkg@1.0.0 || 2.0.0":true}), None),
        (json!({"otherpkg@1.0.0":false}), None),
    ] {
        assert_eq!(omitted("evilpkg", "evilpkg", "1.0.0", policy), expected);
    }
}

#[test]
fn omitted_alias_uses_underlying_name() {
    for (policy, expected) in [
        (json!({"naughty@1.0.0":false}), Some(false)),
        (json!({"trusted@1.0.0":false}), None),
        (json!({"trusted":true}), None),
        (json!({"naughty":true}), Some(true)),
    ] {
        assert_eq!(omitted("trusted", "naughty", "1.0.0", policy), expected);
    }
}

#[test]
fn git_policy_origin_and_pin() {
    let resolved = "git+ssh://git@github.com/foo/bar.git#deadbeefcafebabe1234567890abcdef12345678";
    for (key, expected) in [
        ("github:foo/bar", Some(true)),
        ("github:foo/other", None),
        ("github:foo/bar#deadbeef", Some(true)),
        ("github:foo/bar#deadbee", Some(true)),
        ("github:foo/bar#deadbe", None),
        ("github:foo/bar#abcdef0", None),
        ("github:foo/bar#main", None),
    ] {
        assert_eq!(
            is_script_allowed(&json!({(key):true}), resolved, false),
            expected,
            "{key}"
        );
    }
    let policy = json!({"github:foo/bar":true});
    assert_eq!(is_script_allowed(&policy, "", false), None);
    assert_eq!(registry("bar", "1.0.0", policy.clone()), None);
    let no_pin = resolved.split_once('#').unwrap().0;
    assert_eq!(is_script_allowed(&policy, no_pin, false), Some(true));
    assert_eq!(
        is_script_allowed(&json!({"github:foo/bar#deadbeef":true}), no_pin, false),
        None
    );
    assert_eq!(
        is_script_allowed(
            &json!({"github:foo/bar#deadbeef":true}),
            &format!("{no_pin}#deadbee"),
            false
        ),
        None
    );
    let other = "git+ssh://git.example.com/foo/bar.git#deadbeefcafebabe1234567890abcdef12345678";
    assert_eq!(is_script_allowed(&policy, other, false), None);
    assert_eq!(
        is_script_allowed(
            &json!({"git+ssh://git.example.com/foo/bar.git":true}),
            other,
            false
        ),
        Some(true)
    );
    assert_eq!(
        is_script_allowed(
            &json!({"git+ssh://git.example.com/foo/other.git":true}),
            other,
            false
        ),
        None
    );
}

#[test]
fn exact_remote_and_file_sources() {
    for (policy, source, expected) in [
        (
            "https://example.com/pkg.tgz",
            "https://example.com/pkg.tgz",
            Some(true),
        ),
        (
            "https://example.com/other.tgz",
            "https://example.com/pkg.tgz",
            None,
        ),
        (
            "https://example.com/pkg.tgz",
            "file:https://example.com/pkg.tgz",
            None,
        ),
        ("file:../local-pkg", "file:../local-pkg", Some(true)),
        ("file:../other", "file:../local-pkg", None),
    ] {
        assert_eq!(
            is_script_allowed(&json!({(policy):true}), source, false),
            expected,
            "{source}"
        );
    }
}

#[test]
fn registry_rejects_alias_and_tag_policy_keys() {
    assert_eq!(
        registry("bar", "1.0.0", json!({"foo@npm:bar@1.0.0":true})),
        None
    );
    for key in ["canvas@latest", "other@latest"] {
        assert_eq!(registry("canvas", "2.11.0", json!({(key):true})), None);
    }
}
