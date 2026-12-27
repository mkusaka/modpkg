//! npm/cli workspaces/arborist/test/arborist/reify.js, conflict-bundle-file-dep.
use modpkg_arborist::{Arborist, EdgeType, Flags, ReifyOptions};
use serde_json::json;
use std::fs;

#[test]
fn bundled_file_dep_with_same_name_as_other_dep() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let target = "fixtures-has-package-exports";
    let alias = "@fixtures/has-package-exports";
    let name = "has-package-exports";
    let patterns = "@ljharb/has-package-exports-patterns";
    let local = json!({
        "bundleDependencies":true,
        "dependencies":{"abbrev":"1.1.1"},
        "devDependencies":{(name):"file:."}
    });
    let root =
        json!({"dependencies":{(alias):"file:fixtures-has-package-exports",(name):"^1.3.0"}});
    fs::create_dir(dir.join(target)).unwrap();
    fs::write(dir.join(target).join("package.json"), local.to_string()).unwrap();
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, None, &[], |edge| {
            let mut pkg = if edge.name == name {
                json!({"name":name,"version":"1.3.0","dependencies":{(patterns):"^0.0.2"}})
            } else {
                assert_eq!(edge.name, patterns);
                json!({"name":patterns,"version":"0.0.2"})
            };
            let base = edge.name.rsplit('/').next().unwrap();
            let version = pkg["version"].as_str().unwrap();
            let key = &edge.name;
            let url = format!("https://registry.npmjs.org/{key}/-/{base}-{version}.tgz");
            pkg["resolved"] = json!(url);
            pkg["integrity"] = json!("sha512-fixture");
            Ok(pkg)
        })
        .unwrap();
    let lock = ideal.lockfile_v3().unwrap();
    let tree = arb
        .reify_tree(ideal, ReifyOptions::default(), |node, dest| {
            fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 6);
    let outer = format!("node_modules/{alias}");
    let nested = format!("{target}/node_modules/{name}");
    let flags = tree.calc_dep_flags(Flags::default());
    assert!(flags[nested.as_str()].dev);
    assert!(!flags[outer.as_str()].dev);
    for (loc, resolved) in [
        (&outer, "file:../../fixtures-has-package-exports"),
        (&nested, "file:.."),
    ] {
        let link = tree.link(loc).unwrap();
        assert_eq!(link.resolved().as_deref(), Some(resolved));
        assert_eq!(link.target().name, alias);
        assert!(link.target().bundles("abbrev"));
        assert_eq!(
            dir.join(loc).canonicalize().unwrap(),
            dir.join(target).canonicalize().unwrap()
        );
    }
    let member = tree.inventory.get(target).unwrap();
    assert!(member.edges_out["abbrev"].to.is_none());
    assert_eq!(member.edges_out[name].kind, EdgeType::Dev);
    assert_eq!(member.edges_out[name].to.as_ref(), Some(&nested));
    let registry = tree
        .inventory
        .get("node_modules/has-package-exports")
        .unwrap();
    assert!(registry.target.is_none());
    assert_eq!(registry.version.as_deref(), Some("1.3.0"));
    assert_eq!(
        registry.edges_out[patterns].to.as_deref(),
        Some("node_modules/@ljharb/has-package-exports-patterns")
    );
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    arb.frozen_tree().unwrap();
}
