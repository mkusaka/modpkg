//! npm/cli workspaces/arborist/test/arborist/audit.js:168,232 (ISC).
//! Package-lock-only repairs with the pinned synthetic package histories.
use modpkg_arborist::{audit_report::AuditReport, Arborist, Tree};
use serde_json::{json, Value};
use std::fs;

fn repair(nested: bool, candidate: bool) -> Result<Tree, modpkg_arborist::Error> {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = if nested {
        "audit-metavuln-downgrade"
    } else {
        "audit-safe-downgrade"
    };
    let pkg = json!({"name":name,"version":"1.0.0","devDependencies":{"a":"^1.0.0"}});
    let spec = if nested { "^1.0.0" } else { "~1.0.0" };
    let mut lock = json!({
        "name":name,"version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":pkg,
            "node_modules/a":{"version":"1.0.0","dev":true,"dependencies":{"b":spec}},
            "node_modules/b":{"version":"1.0.2","dev":true}
        }
    });
    let mut registry = json!({
        "a":{"1.0.0":{"dependencies":{"b":spec}}}
    });
    let bulk = if nested {
        lock["packages"]["node_modules/b"] =
            json!({"version":"1.2.0","dev":true,"dependencies":{"c":"^1.0.0"}});
        lock["packages"]["node_modules/c"] = json!({"version":"1.0.0","dev":true});
        registry["b"] = json!({"1.0.0":{},"1.2.0":{"dependencies":{"c":"^1.0.0"}}});
        registry["c"] = json!({"1.0.0":{}});
        json!({"c":[{
            "id":2,"url":"https://example.test/advisories/2","title":"Test vulnerability in c",
            "severity":"moderate","vulnerable_versions":"<2.0.0"
        }]})
    } else {
        registry["a"]["1.1.0"] = json!({"dependencies":{"b":"~1.1.0"}});
        registry["b"] = json!({"1.0.2":{},"1.1.0":{}});
        if candidate {
            registry["b"]["1.0.1"] = json!({});
        }
        json!({"b":[{
            "id":1,"url":"https://example.test/advisories/1","title":"Test vulnerability in b",
            "severity":"low","vulnerable_versions":">=1.0.2 <1.1.0"
        }]})
    };
    let pack = |name: &str| {
        let mut versions = registry[name].clone();
        for (version, manifest) in versions.as_object_mut().unwrap() {
            manifest["name"] = json!(name);
            manifest["version"] = json!(version);
        }
        json!({"name":name,"versions":versions})
    };
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root);
    let tree = arb.load_audit_tree(true)?;
    let report = AuditReport::new(&tree, &[]);
    let summary = report.calculate(&bulk, 0, |name| Ok(Some(pack(name))))?;
    let fetch = |name: &str| Ok(pack(name));
    let next = arb.build_audit_transitive_update(tree, &summary, "b", fetch)?;
    let report = AuditReport::new(&next, &[]);
    let after = report.calculate(&bulk, 0, |name| Ok(Some(pack(name))))?;
    assert_eq!(after.json["vulnerabilities"], json!({}));
    assert!(!root.join("node_modules").exists());
    Ok(next)
}

fn version<'a>(tree: &'a Tree, name: &str) -> &'a str {
    let key = format!("node_modules/{name}");
    tree.inventory.get(&key).unwrap().version()
}

#[test]
fn audit_fix_installs_highest_safe_version_in_range() {
    let tree = repair(false, true).unwrap();
    assert_eq!(version(&tree, "a"), "1.0.0");
    assert_eq!(version(&tree, "b"), "1.0.1");
}

#[test]
fn audit_fix_prunes_transitive_dependency_after_downgrade() {
    let tree = repair(true, true).unwrap();
    assert_eq!(version(&tree, "a"), "1.0.0");
    assert_eq!(version(&tree, "b"), "1.0.0");
    assert!(tree.inventory.get("node_modules/c").is_none());
}

#[test]
fn transitive_repair_never_widens_the_parent_range() {
    let error = repair(false, false).unwrap_err();
    assert_eq!(error.code, "EAUDIT");
}
