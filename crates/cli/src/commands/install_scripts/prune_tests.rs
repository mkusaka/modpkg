//! npm/cli test/lib/utils/allow-scripts-prune.js.
use super::*;

fn node(name: &str, version: &str, has_scripts: bool) -> InstallScripts {
    let mut scripts = serde_json::Map::new();
    if has_scripts {
        scripts.insert("install".into(), "echo test".into());
    }
    InstallScripts {
        name: name.into(),
        key: name.into(),
        version: Some(version.into()),
        scripts,
        resolved: Some(format!(
            "https://registry.npmjs.org/{name}/-/{name}-{version}.tgz"
        )),
    }
}

fn check(mut policy: Value, nodes: &[InstallScripts], kept: Value, removed: Value) {
    assert_eq!(Value::Array(prune(&mut policy, nodes)), removed);
    assert_eq!(policy, kept);
}

#[test]
fn empty() {
    check(json!({}), &[], json!({}), json!([]));
    check(Value::Null, &[], json!({}), json!([]));
    check(
        Value::Null,
        &[node("pkg", "1.0.0", true)],
        json!({}),
        json!([]),
    );
}
#[test]
fn active_and_pinned() {
    let policy = json!({"canvas":true,"esbuild@1.0.0":true});
    check(
        policy.clone(),
        &[
            node("canvas", "1.0.0", true),
            node("esbuild", "1.0.0", true),
        ],
        policy,
        json!([]),
    );
}
#[test]
fn file_source() {
    let root = tempfile::tempdir().unwrap();
    let key = format!("file:{}", root.path().join("local.tgz").display());
    let policy = json!({(key.clone()):true});
    let mut local = node("local", "1.0.0", true);
    local.version = None;
    local.key = key.clone();
    local.resolved = Some(key);
    check(policy.clone(), &[local], policy, json!([]));
}
#[test]
fn absent_and_invalid() {
    for keep in ["canvas", "a b"] {
        check(
            json!({(keep):true,"gone":true}),
            &[node("canvas", "1.0.0", true)],
            json!({(keep):true}),
            json!([{"key":"gone","value":true,"reason":"not-installed"}]),
        );
    }
}
#[test]
fn no_scripts_and_multi_version() {
    let policy = json!({"canvas":true});
    check(
        policy.clone(),
        &[node("canvas", "1.0.0", false)],
        json!({}),
        json!([{"key":"canvas","value":true,"reason":"no-scripts"}]),
    );
    check(
        policy.clone(),
        &[
            node("canvas", "1.0.0", false),
            node("canvas", "2.0.0", true),
        ],
        policy,
        json!([]),
    );
}
#[test]
fn obsolete_pin() {
    check(
        json!({"canvas@1.0.0":true}),
        &[node("canvas", "2.0.0", true)],
        json!({}),
        json!([{"key":"canvas@1.0.0","value":true,"reason":"not-installed"}]),
    );
}
#[test]
fn stale_denials() {
    check(
        json!({"denied-gone":false,"denied-here":false}),
        &[node("denied-here", "1.0.0", true)],
        json!({"denied-here":false}),
        json!([{"key":"denied-gone","value":false,"reason":"not-installed"}]),
    );
}
