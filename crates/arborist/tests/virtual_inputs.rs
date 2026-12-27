//! Ports of workspaces/arborist/test/arborist/load-virtual.js.
use modpkg_arborist::{Arborist, Flags, Shrinkwrap};
use serde_json::json;
use std::fs;
use tempfile::tempdir;

#[test]
fn workspace_with_overrides() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let manifest =
        json!({"name":"workspace-with-overrides","workspaces":["ws"],"overrides":{"arg":"4.1.3"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let data = json!({"name":"workspace-with-overrides","lockfileVersion":3,"requires":true,"packages":{
    "":{"name":"workspace-with-overrides","workspaces":["ws"]},
    "node_modules/arg":{"version":"4.1.3","resolved":"https://registry.npmjs.org/arg/-/arg-4.1.3.tgz","integrity":"sha512-58S9QDqG0Xx27YwPSt9fJxivjYl432YCwfDMfZ+71RAqUrZef7LrKQZ3LHLOwCS4FLNBplP533Zx895SeOCHvA==","license":"MIT"},
    "node_modules/ws":{"resolved":"ws","link":true},
    "ws":{"version":"1.0.0","dependencies":{"arg":"4.1.2"}}
    }});
    fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
    let tree = Arborist::new(root).load_virtual().unwrap();
    let edge = &tree.inventory.get("ws").unwrap().edges_out["arg"];
    assert_eq!(edge.spec, "4.1.3");
    assert_eq!(edge.raw_spec, "4.1.2");
    assert!(tree.edge_valid(edge));
    assert_eq!(
        tree.inventory
            .get("node_modules/ws")
            .unwrap()
            .target
            .as_deref(),
        Some("ws")
    );
    assert_eq!(tree.lockfile().unwrap(), data);
}

#[test]
fn supplied_root_flags() {
    let manifest = json!({"name":"@isaacs/test-package-with-shrinkwrap","version":"1.0.0","dependencies":{"abbrev":"^1.1.1"}});
    let abbrev = json!({"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz","integrity":"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q=="});
    let lock=Shrinkwrap::from_json(json!({"name":manifest["name"],"version":"1.0.0","lockfileVersion":2,"requires":true,"packages":{"":manifest,"node_modules/abbrev":abbrev},"dependencies":{"abbrev":abbrev}})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, Some(manifest)).unwrap();
    let root = Flags {
        dev: true,
        dev_optional: true,
        ..Flags::default()
    };
    let flags = tree.calc_dep_flags(root);
    assert_eq!(flags[""], root);
    assert!(flags["node_modules/abbrev"].dev);
}

#[test]
fn virtual_without_root_manifest() {
    // Nested scoped positions from the install-types-sw-only v1 fixture.
    let tmp = tempdir().unwrap();
    let data = json!({"name":"a","version":"1.2.3","lockfileVersion":1,"requires":true,
 "dependencies":{"abbrev":{"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
 "dependencies":{"@scope/name":{"requires":{"@otherscope/othername":"1.2.3","a-thing-which-is-not-here":"2.4.5"},"dependencies":{"@otherscope/othername":{"resolved":"fake resolved value","integrity":"the integrity is not valid, clearly"}}}}}}});
    fs::write(tmp.path().join("package-lock.json"), data.to_string()).unwrap();
    let tree = Arborist::new(tmp.path()).load_virtual().unwrap();
    let parent = tree
        .inventory
        .get("node_modules/abbrev/node_modules/@scope/name")
        .unwrap();
    let child = tree
        .inventory
        .get("node_modules/abbrev/node_modules/@scope/name/node_modules/@otherscope/othername")
        .unwrap();
    assert_eq!(
        parent.edges_out["@otherscope/othername"].to.as_ref(),
        Some(&child.location)
    );
    assert_eq!(child.package["resolved"], "fake resolved value");
    assert!(parent.edges_out["a-thing-which-is-not-here"].missing());
    assert!(!tmp.path().join("package.json").exists());
}
