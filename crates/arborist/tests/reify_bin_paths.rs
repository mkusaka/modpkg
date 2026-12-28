//! npm/cli workspaces/arborist/test/arborist/reify.js:642,689.
//! Both the project and the sibling preservation check live in a temporary
//! directory. The extractor never contacts a registry or runs a command.
use modpkg_arborist::{Arborist, Error, InstallStrategy, ReifyOptions};
use serde_json::json;
use std::{fs, io::ErrorKind, path::Path};

fn fixture(root: &Path, strategy: InstallStrategy, bin: &str, optional: bool) -> Arborist {
    fs::create_dir(root).unwrap();
    let field = if optional {
        "optionalDependencies"
    } else {
        "dependencies"
    };
    let manifest = json!({(field): {"abbrev": "1.1.1"}});
    let mut package = json!({
        "version": "1.1.1",
        "resolved": "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
        "bin": {(bin): "bin/abbrev.js"}
    });
    if optional {
        package["optional"] = true.into();
    }
    // The Rust installer requires the pin even when extraction returns
    // a 404. Use the same abbrev tarball integrity as the linked fixture.
    let integrity = concat!(
        "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pO",
        "Fkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q=="
    );
    package["integrity"] = integrity.into();
    let lock = json!({
        "lockfileVersion": 3, "requires": true,
        "packages": {"": manifest, "node_modules/abbrev": package}
    });
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    Arborist::new(root).with_install_strategy(strategy)
}

fn optional_failure(strategy: InstallStrategy, label: &str) {
    let sandbox = tempfile::tempdir().unwrap();
    let root = sandbox.path().join("project");
    let name = format!("arborist-bin-path-sentinel-{label}");
    let sibling = sandbox.path().join(&name);
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("keep"), "keep").unwrap();
    let arb = fixture(&root, strategy, &format!("../../../{name}"), true);
    let tree = arb.load_virtual_for_install().unwrap();
    let options = ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    let mut requests = Vec::new();
    arb.reify_tree(tree, options, |node, _| {
        requests.push(node.location.clone());
        Err(Error::new("E404", "not found"))
    })
    .unwrap();
    assert_eq!(requests, ["node_modules/abbrev"]);
    let path = root.join("node_modules/abbrev");
    let error = path.symlink_metadata().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(fs::read_to_string(sibling.join("keep")).unwrap(), "keep");
}

#[test]
fn hoisted_optional_failure_preserves_sibling() {
    optional_failure(InstallStrategy::Hoisted, "hoisted");
}

#[test]
fn linked_optional_failure_preserves_sibling() {
    optional_failure(InstallStrategy::Linked, "linked");
}

#[test]
fn linked_ideal_tree_normalizes_bin_paths() {
    let sandbox = tempfile::tempdir().unwrap();
    let root = sandbox.path().join("project");
    let arb = fixture(&root, InstallStrategy::Linked, "../../../sentinel", false);
    let tree = arb.load_virtual_for_install().unwrap();
    let plan = tree
        .isolated_tree_at(&root, Default::default(), &Default::default())
        .unwrap();
    let target = &plan.links["node_modules/abbrev"];
    let source = &plan.packages[target];
    let node = tree.inventory.get(source).unwrap();
    let dir = root.join("node_modules/.bin");
    let mut expected = vec![dir.join("sentinel")];
    if cfg!(windows) {
        expected.extend([dir.join("sentinel.cmd"), dir.join("sentinel.ps1")]);
    }
    assert_eq!(tree.bin_paths(node, &root, false).unwrap(), expected);
    assert!(!root.join("node_modules").exists());
}
