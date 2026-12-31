//! Translated from npm/cli workspaces/arborist/test/arborist/reify.js.
//! Lock data from test/fixtures/reify-cases/testing-rebuild-bundle.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const A: &str = "node_modules/@isaacs/testing-rebuild-bundle-a";
const B: &str = "node_modules/@isaacs/testing-rebuild-bundle-b";

fn install(arb: Arborist, options: ReifyOptions<'_>, runs: bool) {
    let lock = include_str!("fixtures/reify-rebuild-bundle.json");
    let root = &serde_json::from_str::<Value>(lock).unwrap()["packages"][""];
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    fs::write(arb.path.join("package-lock.json"), lock).unwrap();
    let tree = arb
        .reify_with_options(options, |node, dest| {
            let mut package = node.package.clone();
            package["name"] = json!(node.name);
            fs::write(dest.join("package.json"), package.to_string()).unwrap();
            if node.location == A {
                let child = dest.join(B);
                fs::create_dir_all(&child).unwrap();
                let manifest = json!({
                    "name":"@isaacs/testing-rebuild-bundle-b","version":"1.0.1",
                    "scripts":{"install":"node write-cwd.js"}
                });
                fs::write(child.join("package.json"), manifest.to_string()).unwrap();
                fs::write(
                    child.join("write-cwd.js"),
                    "require('fs').writeFileSync('cwd', process.cwd())",
                )
                .unwrap();
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 4);
    let child = arb.path.join(A).join(B);
    assert!(child.join("package.json").is_file());
    let marker = child.join("cwd");
    if runs {
        let cwd = fs::read_to_string(marker).unwrap();
        assert_eq!(
            Path::new(&cwd).canonicalize().unwrap(),
            child.canonicalize().unwrap()
        );
    } else {
        assert!(!marker.try_exists().unwrap());
    }
}

#[test]
fn rebuild_the_bundle() {
    let temp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(temp.path()).with_allow_all_scripts(true);
    install(arb, ReifyOptions::default(), true);
}

#[test]
fn do_not_rebuild_the_bundle() {
    for allow in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let arb = Arborist::new(temp.path())
            .with_rebuild_bundle(false)
            .with_allow_all_scripts(allow);
        install(arb, ReifyOptions::default(), false);
    }
}

#[test]
fn bundled_scripts_cannot_be_approved_by_name() {
    for ignore_scripts in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let arb = Arborist::new(temp.path())
            .with_allow_all_scripts(ignore_scripts)
            .with_script_policy(json!({"@isaacs/testing-rebuild-bundle-b":true}));
        let options = ReifyOptions {
            strict_allow_scripts: true,
            ignore_scripts,
            ..Default::default()
        };
        install(arb, options, false);
    }
}

#[path = "support/frozen_omitted_bundles.rs"]
mod frozen_omitted_bundles;
