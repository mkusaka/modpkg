//! npm/cli workspaces/arborist testing-peer-deps-overlap. Version pins,
//! dependency ranges and installation locations are taken from the snapshot.
use modpkg_arborist::{Arborist, Edge, Error};
use serde_json::{json, Value};

const SLIDER: &str = "@angular-slider/ngx-slider";
const FORMS: &str = "@angular/forms";
const COMMON: &str = "@angular/common";
const CORE: &str = "@angular/core";
const BROWSER: &str = "@angular/platform-browser";

fn registry(edge: &Edge) -> Result<Value, Error> {
    let mut pkg = match edge.name.as_str() {
        SLIDER => json!({"version":"2.0.3",
            "peerDependencies":{(COMMON):">=6.1.0",(CORE):">=6.1.0",(FORMS):">=6.1.0"},
            "dependencies":{"detect-passive-events":"^1.0.4","rxjs":"^6.5.2","rxjs-compat":"^6.5.2","tslib":"^1.9.0"}}),
        COMMON | CORE | BROWSER | FORMS => {
            let peers = match edge.name.as_str() {
                COMMON => json!({(CORE):"10.2.5","rxjs":"^6.5.3"}),
                CORE => json!({"rxjs":"^6.5.3","zone.js":"~0.10.3"}),
                BROWSER => json!({(COMMON):"10.2.5",(CORE):"10.2.5"}),
                FORMS => {
                    json!({(COMMON):"10.2.5",(CORE):"10.2.5",(BROWSER):"10.2.5","rxjs":"^6.5.3"})
                }
                _ => unreachable!(),
            };
            json!({"version":"10.2.5","peerDependencies":peers,"dependencies":{"tslib":"^2.0.0"}})
        }
        "detect-passive-events" => json!({"version":"1.0.5"}),
        "rxjs" => json!({"version":"6.6.3","dependencies":{"tslib":"^1.9.0"}}),
        "rxjs-compat" => json!({"version":"6.6.7"}),
        "tslib" if edge.spec == "^2.0.0" => json!({"version":"2.0.3"}),
        "tslib" => json!({"version":"1.14.1"}),
        "zone.js" => json!({"version":"0.10.3"}),
        _ => panic!("unexpected request {edge:?}"),
    };
    pkg["name"] = edge.name.clone().into();
    Ok(pkg)
}

#[test]
fn overlapping_angular_ranges() {
    let root = json!({"name":"testing-peer-deps-overlap","dependencies":{(SLIDER):"^2.0.3",(FORMS):"^10.2.4"}});
    let tree = Arborist::build_ideal_tree(root.clone(), registry).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    let packages = &lock["packages"];
    assert_eq!(packages.as_object().unwrap().len(), 15);
    for (name, version) in [
        (SLIDER, "2.0.3"),
        ("rxjs", "6.6.3"),
        ("rxjs-compat", "6.6.7"),
        ("tslib", "1.14.1"),
        ("zone.js", "0.10.3"),
        ("detect-passive-events", "1.0.5"),
    ] {
        assert_eq!(packages[format!("node_modules/{name}")]["version"], version);
    }
    for name in [COMMON, CORE, FORMS, BROWSER] {
        let loc = format!("node_modules/{name}");
        assert_eq!(packages[&loc]["version"], "10.2.5");
        assert_eq!(packages[&loc]["peer"] == true, name != FORMS);
        assert_eq!(
            packages[format!("{loc}/node_modules/tslib")]["version"],
            "2.0.3"
        );
    }
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
    let again = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |edge| {
        panic!("unexpected request {edge:?}")
    })
    .unwrap();
    assert_eq!(again.lockfile_v3().unwrap(), lock);
}
