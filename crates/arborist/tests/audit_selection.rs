//! npm/cli workspaces/arborist/test/arborist/audit.js:41,69,122.
//! Local package graphs and synthetic response records only.
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport},
    Arborist, Error, Tree,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write(path: &Path, value: &Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, value.to_string()).unwrap();
}

#[test]
fn unlocked_audit_uses_installed_and_newly_resolved_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"dependencies":{"fixture-package":"^0.5.1","fixture-present":"1"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,"node_modules/fixture-package":{"version":"0.5.1"}
    }});
    let path = root.join("package-lock.json");
    write(&root.join("package.json"), &pkg);
    write(&path, &lock);
    write(
        &root.join("node_modules/fixture-present/package.json"),
        &json!({"name":"fixture-present","version":"1.0.0"}),
    );
    let tree = Arborist::new(root)
        .build_unlocked_audit_tree(|edge| match edge.name.as_str() {
            "fixture-package" => Ok(json!({
                "name":"fixture-package","version":"0.5.5",
                "dependencies":{"fixture-child":"^1.2.5"}
            })),
            "fixture-child" => Ok(json!({"name":"fixture-child","version":"1.2.5"})),
            _ => panic!("unexpected request {edge:?}"),
        })
        .unwrap();
    let report = AuditReport::new(&tree, &[]);
    let expected = json!({
        "fixture-present":["1.0.0"],"fixture-package":["0.5.5"],"fixture-child":["1.2.5"]
    });
    assert_eq!(json!(report.prepare_bulk_data()), expected);
    let (result, failed) = report.report(&json!({}), 0).unwrap();
    assert!(!failed);
    assert_eq!(result["vulnerabilities"], json!({}));
    assert_eq!(fs::read_to_string(path).unwrap(), lock.to_string());
    assert!(!root.join("node_modules/fixture-package").exists());
}

fn workspaces(root: &Path) -> (Arborist, Tree) {
    let pkg = json!({"workspaces":["packages/*"],"dependencies":{"fixture-package":"1"}});
    let mut packages = json!({
        "":pkg, "node_modules/fixture-package":{"version":"1.0.0"},
        "node_modules/fixture-child":{"version":"0.0.8"}
    });
    write(&root.join("package.json"), &pkg);
    for name in ["a", "b"] {
        let dir = format!("packages/{name}");
        let member = json!({
            "name":name,"version":"1.2.3","dependencies":{"fixture-package":"0.5.0"}
        });
        write(&root.join(&dir).join("package.json"), &member);
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":dir});
        packages[&dir] = member;
        packages[format!("{dir}/node_modules/fixture-package")] = json!({
            "version":"0.5.0","dependencies":{"fixture-child":"0.0.8"}
        });
    }
    let lock = json!({"lockfileVersion":3,"packages":packages});
    write(&root.join("package-lock.json"), &lock);
    let arb = Arborist::new(root);
    let tree = arb.load_audit_tree(false).unwrap();
    (arb, tree)
}

fn records(report: &AuditReport<'_>) -> Value {
    let bulk = json!({
        "fixture-package":[{"id":1,"severity":"low","vulnerable_versions":"0.5.0"}],
        "fixture-child":[{"id":2,"severity":"low","vulnerable_versions":"0.0.8"}]
    });
    report.report(&bulk, 0).unwrap().0["vulnerabilities"].clone()
}

#[test]
fn selected_workspace_includes_only_its_copy_and_hoisted_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let (arb, tree) = workspaces(tmp.path());
    let options = AuditOptions::default();
    fn unexpected(_: &str, message: &str) {
        panic!("{message}");
    }
    let report = arb.workspace_audit_report(&tree, options, &["a"], true, unexpected);
    let expected = json!({"fixture-package":["0.5.0"],"fixture-child":["0.0.8"]});
    assert_eq!(json!(report.prepare_bulk_data()), expected);
    let result = records(&report);
    let nested = json!(["packages/a/node_modules/fixture-package"]);
    assert_eq!(result["fixture-package"]["nodes"], nested);
    let shared = json!(["node_modules/fixture-child"]);
    assert_eq!(result["fixture-child"]["nodes"], shared);

    // A caller-approved change to B must not rewrite A's nested pin.
    let mut member = tree.inventory.get("packages/b").unwrap().package.clone();
    member["dependencies"]["fixture-package"] = "0.5.5".into();
    let arb = arb.with_workspace_manifest("packages/b", member).unwrap();
    let root = tree.root().unwrap().package.clone();
    let updated = arb
        .build_ideal_tree_at(root, Some(&tree), &[], |edge| {
            if edge.name != "fixture-package" || edge.from != "packages/b" {
                return Err(Error::new("EFETCH", "unexpected fixture request"));
            }
            Ok(json!({"name":"fixture-package","version":"0.5.5"}))
        })
        .unwrap();
    for (member, version) in [("a", "0.5.0"), ("b", "0.5.5")] {
        let loc = format!("packages/{member}/node_modules/fixture-package");
        assert_eq!(updated.inventory.get(&loc).unwrap().version(), version);
    }
}

#[test]
fn disabled_workspaces_exclude_both_private_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let (arb, tree) = workspaces(tmp.path());
    let options = AuditOptions::default();
    let report = arb.workspace_audit_report(&tree, options, &[], false, |_, _| {});
    let expected = json!({"fixture-package":["1.0.0"]});
    assert_eq!(json!(report.prepare_bulk_data()), expected);
    assert_eq!(records(&report), json!({}));

    let mut warnings = Vec::new();
    let warn = |_: &str, msg: &str| warnings.push(msg.to_owned());
    let empty = arb.workspace_audit_report(&tree, options, &["missing"], true, warn);
    assert_eq!(warnings.len(), 1);
    assert!(empty.prepare_bulk_data().is_empty());
}

#[test]
fn include_root_keeps_both_versions_but_not_the_other_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let (arb, tree) = workspaces(tmp.path());
    let arb = arb.with_workspace_root(true);
    let options = AuditOptions::default();
    let report = arb.workspace_audit_report(&tree, options, &["a"], true, |_, _| {});
    let expected = json!({
        "fixture-package":["0.5.0","1.0.0"],"fixture-child":["0.0.8"]
    });
    assert_eq!(json!(report.prepare_bulk_data()), expected);
    let nested = json!(["packages/a/node_modules/fixture-package"]);
    assert_eq!(records(&report)["fixture-package"]["nodes"], nested);
}
