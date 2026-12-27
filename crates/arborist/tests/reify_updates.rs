//! Translated from npm/cli workspaces/arborist/test/arborist/reify.js.
//! Lock from test/fixtures/reify-cases/once-outdated.js.
use modpkg_arborist::{Arborist, EdgeType, ReifyOptions};
use serde_json::json;
use std::fs;

#[test]
fn update_a_node_without_updating_its_children() {
    let temp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(temp.path())
        .with_named_update(true)
        .with_save(false);
    let root = json!({"dependencies":{"once":"^1.3.1"}});
    let lock = include_str!("fixtures/once-outdated.json");
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    fs::write(arb.path.join("package-lock.json"), lock).unwrap();
    let old = arb.load_virtual().unwrap();
    let once = "node_modules/once";
    let wrappy = "node_modules/once/node_modules/wrappy";
    let child = old.inventory.get(wrappy).unwrap();
    assert_eq!(old.inventory.get(once).unwrap().package["version"], "1.3.1");
    let ideal = arb
        .build_ideal_tree_at(root, Some(&old), &["once".into()], |edge| {
            if edge.name == "wrappy" {
                assert_eq!(edge.spec, "1.0.2");
                let mut pkg = child.package.clone();
                pkg["name"] = json!("wrappy");
                return Ok(pkg);
            }
            assert_eq!(edge.name, "once");
            Ok(json!({
                "name":"once","version":"1.4.0","dependencies":{"wrappy":"1"},
                "resolved":"https://registry.npmjs.org/once/-/once-1.4.0.tgz",
                "integrity":"sha512-fixture"
            }))
        })
        .unwrap();
    let tree = arb
        .reify_tree(ideal, ReifyOptions::default(), |node, dest| {
            let mut pkg = node.package.clone();
            pkg["name"] = json!(node.name);
            fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 3);
    for (from, name, spec, to, version) in [
        ("", "once", "^1.3.1", once, "1.4.0"),
        (once, "wrappy", "1", wrappy, "1.0.2"),
    ] {
        let edge = &tree.inventory.get(from).unwrap().edges_out[name];
        assert_eq!(edge.kind, EdgeType::Prod);
        assert_eq!(edge.spec, spec);
        assert_eq!(edge.to.as_deref(), Some(to));
        let node = tree.inventory.get(to).unwrap();
        assert_eq!(node.edges_in, [(from.to_owned(), name.to_owned())]);
        assert_eq!(node.version.as_deref(), Some(version));
        assert_eq!(
            node.package["resolved"],
            format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz")
        );
        assert!(arb.path.join(to).join("package.json").is_file());
    }
    assert_eq!(
        tree.inventory.get(wrappy).unwrap().package["integrity"],
        child.package["integrity"]
    );
    assert_eq!(
        fs::read(arb.path.join("package-lock.json")).unwrap(),
        lock.as_bytes()
    );
}
