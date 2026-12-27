//! npm/cli Arborist build-ideal-tree.js dedupe-tests and dedupe-tests-2.
use modpkg_arborist::{Arborist, InstallStrategy};
use serde_json::json;

const A: &str = "@isaacs/dedupe-tests-a";
const B: &str = "@isaacs/dedupe-tests-b";

fn check(request: &str, prefer: bool, strategy: InstallStrategy, nested: bool) {
    let name = if request == "1" {
        "@isaacs/dedupe-tests-2"
    } else {
        "@isaacs/dedupe-tests"
    };
    let root = json!({"name":name,"version":"1.0.0","dependencies":{(A):"1.0.1",(B):request}});
    let tree = Arborist::new(".")
        .with_prefer_dedupe(prefer)
        .with_install_strategy(strategy)
        .build_ideal_tree_at(root, None, &[], |edge| {
            Ok(match (edge.name.as_str(), edge.spec.as_str()) {
                (A, "1.0.1") => json!({"name":A,"version":"1.0.1","dependencies":{(B):"1"}}),
                (B, "1||2" | "2") => json!({"name":B,"version":"2.0.0"}),
                (B, "1") => json!({"name":B,"version":"1.0.0"}),
                _ => panic!("unexpected request {edge:?}"),
            })
        })
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    let packages = &lock["packages"];
    assert_eq!(packages[format!("node_modules/{A}")]["version"], "1.0.1");
    assert_eq!(
        packages[format!("node_modules/{B}")]["version"],
        if nested { "2.0.0" } else { "1.0.0" }
    );
    let child = format!("node_modules/{A}/node_modules/{B}");
    if nested {
        assert_eq!(packages[child]["version"], "1.0.0");
    } else {
        assert!(packages.get(child).is_none());
    }
    assert_eq!(packages.as_object().unwrap().len(), 3 + usize::from(nested));
}

#[test]
fn prefer_newer_by_default() {
    check("1||2", false, InstallStrategy::Hoisted, true);
}
#[test]
fn prefer_shared_version() {
    check("1||2", true, InstallStrategy::Hoisted, false);
}
#[test]
fn nested_keeps_both() {
    check("1||2", true, InstallStrategy::Nested, true);
}
#[test]
fn same_version_dedupes_by_default() {
    check("1", false, InstallStrategy::Hoisted, false);
}
#[test]
fn incompatible_direct_range_prevents_downgrade() {
    check("2", true, InstallStrategy::Hoisted, true);
}
