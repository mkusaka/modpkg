//! A simple removal leaves unrelated verified package files in place.
#![cfg(target_os = "linux")]
use modpkg_arborist::{Arborist, Node, ReifyOptions};
use modpkg_pacote::extracted::{extract_verified, VerifiedContent};
use modpkg_ssri::{from_data, Integrity};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

fn archive(name: &str) -> &'static [u8] {
    match name {
        "abbrev" => include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz"),
        "@npmcli/libnpmpublish-test" => {
            include_bytes!("../../libnpmpublish/tests/npmcli-libnpmpublish-test-1.0.0.tgz")
        }
        _ => unreachable!(),
    }
}
fn verified(node: &Node) -> Option<VerifiedContent> {
    let pin = Integrity::parse(node.package["integrity"].as_str()?).ok()?;
    VerifiedContent::from_reader(archive(&node.name), &pin, None).ok()
}
fn install(path: &Path, options: ReifyOptions, damage: bool) -> usize {
    install_with_verifier(path, options, damage, true)
}
fn install_with_verifier(path: &Path, options: ReifyOptions, damage: bool, offline: bool) -> usize {
    let arb = Arborist::new(path).with_cache_only_retired_registry(offline);
    let bytes = fs::read(path.join("package-lock.json")).unwrap();
    let (input, reference) = arb.load_install_snapshot(&bytes).unwrap();
    let package = serde_json::from_slice(&fs::read(path.join("package.json")).unwrap()).unwrap();
    let ideal = arb
        .build_ideal_tree_at(package, Some(&input), &[], |_| panic!("unexpected fetch"))
        .unwrap();
    let candidate = arb.lockfile_for_install(&ideal, None, false).unwrap();
    if damage {
        let public = path.join("package-lock.json");
        let mut lock: Value = serde_json::from_slice(&fs::read(&public).unwrap()).unwrap();
        lock["packages"]["node_modules/abbrev"]["version"] = json!("1.1.2");
        fs::write(public, lock.to_string()).unwrap();
    }
    let extracts = AtomicUsize::new(0);
    arb.reify_parallel_verified(
        Some(ideal),
        options,
        2,
        |node, dest, _| {
            extracts.fetch_add(1, Ordering::Relaxed);
            let pin = node.package["integrity"].as_str().unwrap();
            extract_verified(verified(node).unwrap(), pin, dest, None).unwrap();
            Ok(())
        },
        |node| {
            // CLI shared_registry requires its identity to come from a
            // dependency edge. Reading the SRI alone hid the lost identity.
            (node.registry_names.as_slice() == [node.package_name()])
                .then(|| verified(node))
                .flatten()
        },
        |_| panic!("unexpected fetch"),
    )
    .unwrap();
    if let Some(lock) = reference.render_if_changed(candidate).unwrap() {
        fs::write(path.join("package-lock.json"), lock).unwrap();
    }
    extracts.load(Ordering::Relaxed)
}
fn prepare() -> tempfile::TempDir {
    let src = tempfile::tempdir().unwrap();
    let root = src.path();
    let mut lock = json!({"lockfileVersion":3,"requires":true,"name":"project","version":"1.0.0","packages":{"":{"name":"project","version":"1.0.0","devDependencies":{"abbrev":"^1.1.1","@npmcli/libnpmpublish-test":"1.0.0"}}}});
    for (name, version) in [("abbrev", "1.1.1"), ("@npmcli/libnpmpublish-test", "1.0.0")] {
        let leaf = name.rsplit('/').next().unwrap();
        lock["packages"][format!("node_modules/{name}")] = json!({"version":version,"dev":true,"resolved":format!("https://registry.npmjs.org/{name}/-/{leaf}-{version}.tgz"),"integrity":from_data(archive(name),"sha512").unwrap().to_string()});
    }
    let manifest = &mut lock["packages"][""].clone();
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    assert_eq!(
        install(
            root,
            ReifyOptions {
                ignore_scripts: true,
                ..Default::default()
            },
            false
        ),
        2
    );
    manifest["devDependencies"]
        .as_object_mut()
        .unwrap()
        .remove("abbrev");
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    src
}
#[test]
fn unchanged_verified_file_survives_pure_direct_dev_removal() {
    let project = prepare();
    let root = project.path();
    let file = root.join("node_modules/@npmcli/libnpmpublish-test/index.js");
    let before = file.metadata().unwrap().ino();
    assert_eq!(
        install(
            root,
            ReifyOptions {
                ignore_scripts: true,
                ..Default::default()
            },
            false
        ),
        0
    );
    assert_eq!(file.metadata().unwrap().ino(), before);
    assert!(!root.join("node_modules/abbrev").exists());
    for name in ["package-lock.json", "node_modules/.package-lock.json"] {
        let data: Value = serde_json::from_slice(&fs::read(root.join(name)).unwrap()).unwrap();
        assert!(data["packages"].get("node_modules/abbrev").is_none());
        assert_eq!(
            data["packages"]["node_modules/@npmcli/libnpmpublish-test"]["version"],
            "1.0.0"
        );
    }
}
#[test]
fn divergent_on_disk_public_table_requires_normal_extraction() {
    let project = prepare();
    assert_eq!(
        install(
            project.path(),
            ReifyOptions {
                ignore_scripts: true,
                ..Default::default()
            },
            true
        ),
        1
    );
}
#[test]
fn unsupported_bin_policy_or_changed_javascript_requires_normal_extraction() {
    for disabled in [true, false] {
        let project = prepare();
        let root = project.path();
        let file = root.join("node_modules/@npmcli/libnpmpublish-test/index.js");
        let source = fs::read(&file).unwrap();
        if !disabled {
            fs::write(&file, b"local code change").unwrap();
        }
        assert_eq!(
            install(
                root,
                ReifyOptions {
                    ignore_scripts: true,
                    no_bin_links: disabled,
                    ..Default::default()
                },
                false
            ),
            1
        );
        assert_eq!(fs::read(file).unwrap(), source);
    }
}

#[test]
fn online_verifier_cannot_use_a_prior_edge_as_new_fetch_authority() {
    let project = prepare();
    assert_eq!(
        install_with_verifier(
            project.path(),
            ReifyOptions {
                ignore_scripts: true,
                ..Default::default()
            },
            false,
            false
        ),
        1
    );
}
