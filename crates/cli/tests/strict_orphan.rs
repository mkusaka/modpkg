//! npm/cli test/lib/utils/strict-allow-scripts-preflight.js and
//! test/fixtures/allow-scripts-orphan.js. The virtual graph is inspected
//! before pruning, then each strategy installs the same offline lock.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::{fs, path::Path, process::Command};

const ORPHAN: &str = "app/node_modules/abbrev/node_modules/orphan";

fn run(root: &Path, args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn check(strategy: &str, installed: &str) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("app")).unwrap();
    fs::create_dir(root.join("source")).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"abbrev":"1.0.0"}});
    let project = json!({"name":"project","version":"1.0.0","workspaces":["app"]});
    let mut manifest = project.clone();
    manifest["allowScripts"] = json!({"orphan":false});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("app/package.json"), app.to_string()).unwrap();
    let abbrev = json!({"name":"abbrev","version":"1.0.0"});
    fs::write(root.join("source/package.json"), abbrev.to_string()).unwrap();
    run(root, &["pack", "./source", "--ignore-scripts"]);
    let archive = fs::read(root.join("abbrev-1.0.0.tgz")).unwrap();
    let sri = modpkg_ssri::from_data(&archive, "sha512")
        .unwrap()
        .to_string();
    let digest = modpkg_ssri::Integrity::parse(&sri).unwrap();
    modpkg_cacache::write(&root.join("cache/_cacache"), &digest, &archive).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":project,"app":app,"node_modules/app":{"resolved":"app","link":true},
        "node_modules/abbrev":{
            "version":"1.0.0","integrity":sri,
            "resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.0.0.tgz"
        },
        (ORPHAN):{
            "version":"1.0.0","hasInstallScript":true,"extraneous":true,
            "resolved":"https://registry.npmjs.org/orphan/-/orphan-1.0.0.tgz"
        }
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root)
        .with_install_strategy(strategy.parse().unwrap())
        .with_script_policy(json!({"orphan":false}));
    // Loading the virtual tree directly retains disconnected inventory
    // entries which a normal ideal-tree build is free to discard.
    let tree = arb.load_virtual().unwrap();
    assert!(tree.virtual_flags().unwrap()[ORPHAN].extraneous);
    let orphan = tree.inventory.get(ORPHAN).unwrap();
    assert_eq!(orphan.package["hasInstallScript"], true);
    assert!(tree.inventory.get("app/node_modules/abbrev").is_none());
    assert!(
        tree.inventory
            .iter()
            .all(|(_, node)| node.target.as_deref() != Some(ORPHAN))
    );
    tree.preflight_scripts(
        &arb,
        ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        },
    )
    .unwrap();

    // If a lifecycle command starts, even a successful shell command
    // would fail at spawn. The missing orphan is never cached.
    fs::write(root.join(".npmrc"), "script-shell=./missing-script-shell\n").unwrap();
    run(
        root,
        &[
            "install",
            "--offline",
            "--no-audit",
            "--no-fund",
            "--strict-allow-scripts",
            &format!("--install-strategy={strategy}"),
        ],
    );
    let bytes = fs::read(root.join(installed).join("package.json")).unwrap();
    let installed_manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(installed_manifest, abbrev);
    assert!(!root.join(ORPHAN).exists());
    let actual = arb.load_actual().unwrap();
    assert!(
        actual
            .inventory
            .iter()
            .all(|(_, node)| node.name != "orphan")
    );
}

#[test]
fn hoisted() {
    check("hoisted", "node_modules/abbrev");
}

#[test]
fn linked() {
    check("linked", "app/node_modules/abbrev");
}
