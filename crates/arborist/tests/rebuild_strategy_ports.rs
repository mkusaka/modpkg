//! npm/cli workspaces/arborist/test/arborist/rebuild.js, dynamic strategy
//! and policy cases. Only scripts authored here run, inside temp projects.
#[path = "support/native_stub.rs"]
mod native;
use modpkg_arborist::{Arborist, Error, InstallStrategy, ReifyOptions};
use native::{assert_native, native_stub};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn manifest(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn options(strict: bool) -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: strict,
        ..Default::default()
    }
}

fn install(arb: &Arborist, strict: bool) -> Result<(), Error> {
    let tree = arb.build_ideal_tree_from_disk(&[], |_| panic!("unexpected fetch"))?;
    arb.reify_tree(tree, options(strict), |_, _| panic!("unexpected archive"))?;
    Ok(())
}

#[test]
fn linked_root_lifecycle_belongs_to_the_command() {
    for strict in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let pkg = json!({"name":"project","version":"1.0.0","scripts":{
            "preinstall":"echo pre >> ran","install":"echo install >> ran",
            "postinstall":"echo post >> ran"
        }});
        manifest(root, &pkg);
        let arb = Arborist::new(root).with_install_strategy(InstallStrategy::Linked);
        install(&arb, strict).unwrap();
        assert!(!root.join("ran").exists());
    }
}

fn local(root: &Path) {
    manifest(
        root,
        &json!({"name":"project","dependencies":{"other":"file:other"}}),
    );
    let other = json!({"name":"other","version":"1.0.0","scripts":{
        "postinstall":"echo postinstall >> ran"
    }});
    manifest(&root.join("other"), &other);
}

#[test]
fn strict_local_approval() {
    for strategy in [InstallStrategy::Hoisted, InstallStrategy::Linked] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        local(root);
        let arb = Arborist::new(root).with_install_strategy(strategy);
        let err = install(&arb, true).unwrap_err();
        assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
        let hint = "Matching source policy keys:\n  other: file:./other";
        assert!(err.message.contains(hint), "{err}");
        let marker = root.join("other/ran");
        assert!(!marker.exists());
        let approved = arb.with_script_policy(json!({"file:other":true}));
        install(&approved, true).unwrap();
        assert_eq!(fs::read_to_string(marker).unwrap().trim(), "postinstall");
    }
}

#[test]
fn strict_linked_review_requires_the_declared_directory() {
    for policy in [
        json!({"other":true}),
        json!({"file:unrelated":true}),
        json!({"file:other":false}),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        local(root);
        let denied = policy["file:other"] == false;
        let arb = Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .with_script_policy(policy);
        let result = install(&arb, true);
        if denied {
            result.unwrap();
        } else {
            assert_eq!(result.unwrap_err().code, "ESTRICTALLOWSCRIPTS");
        }
        assert!(!root.join("other/ran").exists());
    }
}

#[test]
fn linked_distinguishes_owner_from_local() {
    for dependency in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        local(root);
        let mut pkg = json!({
            "name":"project","workspaces":["packages/*"],"dependencies":{"owner":"*"}
        });
        if dependency {
            pkg["dependencies"]["other"] = "file:other".into();
        }
        manifest(root, &pkg);
        let owner = root.join("packages/owner");
        let member = json!({"name":"owner","version":"1.0.0","scripts":{
            "prepare":"echo prepare >> ran","postinstall":"echo postinstall >> ran"
        }});
        manifest(&owner, &member);
        let arb = Arborist::new(root).with_install_strategy(InstallStrategy::Linked);
        let result = install(&arb, true);
        if dependency {
            assert_eq!(result.unwrap_err().code, "ESTRICTALLOWSCRIPTS");
        } else {
            result.unwrap();
        }
        assert!(!owner.join("ran").exists());
        assert!(!root.join("other/ran").exists());
    }
}

#[test]
fn linked_native_local_policy() {
    for decision in [None, Some(false), Some(true)] {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let root = project.as_path();
        local(root);
        let other = root.join("other");
        manifest(&other, &json!({"name":"other","version":"1.0.0"}));
        native_stub(&other);
        // Keep the recorder on the ancestor bin path outside the install
        // transaction so publishing a workspace cannot move or replace it.
        let from = other.join("node_modules");
        fs::rename(from, temp.path().join("node_modules")).unwrap();
        let mut arb = Arborist::new(root).with_install_strategy(InstallStrategy::Linked);
        if let Some(value) = decision {
            arb = arb.with_script_policy(json!({"file:other":value}));
        }
        let result = install(&arb, true);
        if decision.is_some() {
            result.unwrap();
        } else {
            assert_eq!(result.unwrap_err().code, "ESTRICTALLOWSCRIPTS");
        }
        if decision == Some(true) {
            assert_native(&other);
        } else {
            assert!(!other.join("probe.json").exists());
        }
    }
}

#[test]
fn declared_bundle_and_nested_native_payload() {
    for (root_bundle, reviewed) in [(true, true), (true, false), (false, true)] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let carrier = if root_bundle {
            root.to_owned()
        } else {
            let pkg = json!({"name":"project","dependencies":{"carrier":"1"}});
            manifest(root, &pkg);
            root.join("node_modules/carrier")
        };
        let owner = if root_bundle { "project" } else { "carrier" };
        let pkg = json!({
            "name":owner,"version":"1.0.0","dependencies":{"native":"1"},
            "bundleDependencies":["native"]
        });
        manifest(&carrier, &pkg);
        let native = carrier.join("node_modules/native");
        manifest(&native, &json!({"name":"native","version":"1.0.0"}));
        native_stub(&native);
        let mut arb = Arborist::new(root);
        if reviewed {
            arb = arb.with_script_policy(json!({"native":true}));
        }
        let report = arb.rebuild(options(true), &[]).unwrap();
        assert!(report.scripts_run.is_empty());
        assert!(!native.join("probe.json").exists());
    }
}

#[test]
fn recorded_payload_ignores_name_approval_but_links_bins() {
    for (strict, bypass) in [(false, false), (true, false), (false, true)] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let pkg = json!({"name":"project","dependencies":{"carrier":"1"}});
        manifest(root, &pkg);
        let carrier = root.join("node_modules/carrier");
        let pkg = json!({"name":"carrier","version":"1.0.0","dependencies":{"trusted":"1"}});
        manifest(&carrier, &pkg);
        let location = "node_modules/carrier/node_modules/trusted";
        let payload = root.join(location);
        let pkg = json!({
            "name":"trusted","version":"1.0.0","bin":{"trusted":"cli.js"},
            "scripts":{"install":"echo ran >> marker"}
        });
        manifest(&payload, &pkg);
        fs::write(payload.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
        let report = Arborist::new(root)
            .with_script_policy(json!({"trusted":true}))
            .with_allow_all_scripts(bypass)
            .rebuild_with_payloads(options(strict), &[location])
            .unwrap();
        if bypass {
            assert_eq!(report.scripts_run.len(), 1);
            assert_eq!(report.scripts_run[0].0, location);
            assert_eq!(report.scripts_run[0].1, "install");
        } else {
            assert!(report.scripts_run.is_empty());
        }
        assert_eq!(payload.join("marker").is_file(), bypass);
        let bin = carrier.join("node_modules/.bin/trusted");
        #[cfg(windows)]
        let bin = bin.with_extension("cmd");
        assert!(bin.is_file());
    }
}
