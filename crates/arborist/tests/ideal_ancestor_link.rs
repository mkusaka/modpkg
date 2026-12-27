//! npm/cli test/arborist/build-ideal-tree.js "pathologically nested dependency cycle".
use modpkg_arborist::{Arborist, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

const A: &str = "@isaacs/pathological-dep-nesting-a";
const B: &str = "@isaacs/pathological-dep-nesting-b";
fn root() -> Value {
    json!({"dependencies":{(A):"^1.0.0"}})
}
fn build(dir: &Path) -> Tree {
    let mut calls = 0;
    Arborist::new(dir)
        .build_ideal_tree_at(root(), None, &[], |edge| {
            calls += 1;
            assert!(
                calls < 12,
                "dependency nesting did not terminate: {}",
                edge.from
            );
            let name = &edge.name;
            let major = if edge.spec == "2" { 2 } else { 1 };
            let child = if name == A { B } else { A };
            let range = if name == A { major } else { 3 - major };
            let version = format!("{major}.0.0");
            let file = name.split('/').next_back().unwrap();
            let url = format!("https://registry.npmjs.org/{name}/-/{file}-{version}.tgz");
            Ok(json!({
                "name":name, "version":version, "dependencies":{(child):range.to_string()},
                "resolved":url,
                "integrity":modpkg_ssri::from_data(url.as_bytes(),"sha512").unwrap().to_string()
            }))
        })
        .unwrap()
}
fn locations() -> [String; 6] {
    let a = format!("node_modules/{A}");
    let b = format!("node_modules/{B}");
    [
        a.clone(),
        b.clone(),
        format!("{b}/{a}"),
        format!("{b}/{b}"),
        format!("{b}/{b}/{a}"),
        format!("{b}/{b}/{b}"),
    ]
}
#[test]
fn pathological_nesting_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let tree = build(dir.path());
    let loc = locations();
    assert_eq!(tree.inventory.iter().len(), 7);
    for (i, path) in loc.iter().enumerate() {
        let node = tree
            .inventory
            .get(path)
            .unwrap_or_else(|| panic!("missing {path}"));
        let version = if matches!(i, 2 | 3) { "2.0.0" } else { "1.0.0" };
        assert_eq!(node.version.as_deref(), Some(version));
        if i < 5 {
            let edge = node.edges_out.values().next().unwrap();
            assert_eq!(edge.to.as_deref(), Some(loc[i + 1].as_str()));
            assert!(tree.edge_valid(edge));
        } else {
            assert_eq!(node.target.as_ref(), Some(&loc[1]));
            assert!(node.edges_out.is_empty());
        }
    }
}

#[test]
fn cycle_install_and_frozen_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("package.json"), root().to_string()).unwrap();
    let arb = Arborist::new(dir);
    let tree = build(dir);
    let lock = tree.lockfile_v3().unwrap();
    let loc = locations();
    assert_eq!(
        lock["packages"][&loc[5]],
        json!({"resolved":loc[1],"link":true})
    );
    let extract = |node: &modpkg_arborist::Node, path: &Path| {
        assert!(node.target.is_none());
        fs::write(path.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    };
    arb.reify_tree(tree, Default::default(), extract).unwrap();
    let verify = || {
        let link = dir.join(&loc[5]);
        assert!(link.is_symlink());
        assert_eq!(
            link.canonicalize().unwrap(),
            dir.join(&loc[1]).canonicalize().unwrap()
        );
    };
    verify();
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    arb.reify(extract).unwrap();
    verify();
}
#[test]
fn invalid_cycle_links_fail_before_extraction() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("package.json"), root().to_string()).unwrap();
    let arb = Arborist::new(dir);
    let lock = build(dir).lockfile_v3().unwrap();
    let loc = locations();
    for target in ["../outside", &loc[2], &loc[4], ""] {
        let mut bad = lock.clone();
        bad["packages"][&loc[5]]["resolved"] = json!(target);
        fs::write(dir.join("package-lock.json"), bad.to_string()).unwrap();
        arb.reify(|_, _| panic!("invalid target reached extraction"))
            .unwrap_err();
    }
    let mut bad = lock;
    bad["packages"][format!("{}/node_modules/child", loc[5])] = json!({"version":"1.0.0"});
    fs::write(dir.join("package-lock.json"), bad.to_string()).unwrap();
    arb.reify(|_, _| panic!("descendant reached extraction"))
        .unwrap_err();
}
