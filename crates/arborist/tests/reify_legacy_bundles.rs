//! npm/cli workspaces/arborist/test/arborist/reify.js, using the v1 locks
//! from test/fixtures/reify-cases/testing-bundledeps-{legacy-bundling,3}.js.
use modpkg_arborist::{Arborist, EdgeType, InstallStrategy, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const PARENT: &str = "@isaacs/testing-bundledeps-parent";
const OWNER: &str = "@isaacs/testing-bundledeps";
const A: &str = "@isaacs/testing-bundledeps-a";
const B: &str = "@isaacs/testing-bundledeps-b";
const C: &str = "@isaacs/testing-bundledeps-c";
const NESTED: &str = include_str!("fixtures/testing-bundledeps-legacy-bundling.json");
const HOISTED: &str = include_str!("fixtures/testing-bundledeps-3.json");

fn tarball(name: &str, version: &str) -> String {
    let base = name.rsplit('/').next().unwrap();
    format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz")
}

fn manifest(name: &str, version: &str) -> Value {
    let mut pkg = json!({"name":name,"version":version});
    match name {
        PARENT => pkg["dependencies"] = json!({(OWNER):"^1.0.0"}),
        OWNER => {
            pkg["dependencies"] = json!({(A):"*",(C):"*"});
            pkg["bundleDependencies"] = json!([A]);
        }
        A | C => pkg["dependencies"] = json!({(B):"*"}),
        B => (),
        _ => panic!("unexpected package {name}"),
    }
    pkg
}

fn write_package(dir: &Path, name: &str, version: &str) {
    fs::create_dir_all(dir).unwrap();
    let pkg = manifest(name, version);
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn fixture(dir: &Path, lock: &str, direct: &str) -> Value {
    let data: Value = serde_json::from_str(lock).unwrap();
    let root = json!({
        "name":data["name"],"version":data["version"],"dependencies":{(direct):"*"}
    });
    fs::write(dir.join("package-lock.json"), lock).unwrap();
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    root
}

fn update(update_parent: bool) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir).with_named_update(true);
    let (arb, root, requested) = if update_parent {
        (arb.with_save(false), fixture(dir, HOISTED, PARENT), PARENT)
    } else {
        (
            arb.with_install_strategy(InstallStrategy::Nested),
            fixture(dir, NESTED, OWNER),
            C,
        )
    };
    let old = arb.load_virtual().unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, Some(&old), &[requested.into()], |edge| {
            let name = edge.name.as_str();
            let (_, source) = old.inventory.iter().find(|(_, n)| n.name == name).unwrap();
            let mut pkg = if name == requested {
                assert_eq!(source.package["version"], "1.0.0");
                let mut pkg = manifest(name, "2.0.0");
                pkg["integrity"] = json!("sha512-fixture");
                pkg
            } else {
                assert_eq!(edge.spec, source.version.as_deref().unwrap());
                let mut pkg = manifest(name, &edge.spec);
                pkg["integrity"] = source.package["integrity"].clone();
                pkg
            };
            pkg["resolved"] = json!(tarball(name, pkg["version"].as_str().unwrap()));
            Ok(pkg)
        })
        .unwrap();
    let tree = arb
        .reify_tree(ideal, ReifyOptions::default(), |node, dest| {
            let name = node.name.as_str();
            assert!(!matches!(name, A | B), "embedded node fetched");
            write_package(dest, name, node.version.as_deref().unwrap());
            if name == OWNER {
                for bundled in [A, B] {
                    write_package(&dest.join("node_modules").join(bundled), bundled, "1.0.0");
                }
            }
            Ok(())
        })
        .unwrap();
    let parent = format!("node_modules/{PARENT}");
    let owner = if update_parent {
        format!("{parent}/node_modules/{OWNER}")
    } else {
        format!("node_modules/{OWNER}")
    };
    let a = format!("{owner}/node_modules/{A}");
    let b = format!("{owner}/node_modules/{B}");
    let c = format!("{owner}/node_modules/{C}");
    let mut expected = vec![
        (owner.as_str(), A, "*", a.as_str()),
        (owner.as_str(), C, "*", c.as_str()),
        (a.as_str(), B, "*", b.as_str()),
        (c.as_str(), B, "*", b.as_str()),
    ];
    if update_parent {
        expected.push(("", PARENT, "*", &parent));
        expected.push((&parent, OWNER, "^1.0.0", &owner));
        assert_eq!(tree.inventory.iter().len(), 6);
    } else {
        expected.push(("", OWNER, "*", &owner));
        assert_eq!(tree.inventory.iter().len(), 5);
    }
    let lock = tree.lockfile_v3().unwrap();
    for (from, name, spec, to) in expected {
        let edge = &tree.inventory.get(from).unwrap().edges_out[name];
        assert_eq!(edge.kind, EdgeType::Prod);
        assert_eq!(edge.spec, spec);
        assert_eq!(edge.to.as_deref(), Some(to));
        let node = tree.inventory.get(to).unwrap();
        let version = if matches!(name, PARENT | C) {
            "2.0.0"
        } else {
            "1.0.0"
        };
        assert_eq!(node.version.as_deref(), Some(version));
        assert_eq!(node.package["resolved"], tarball(name, version));
        assert_eq!(tree.is_archive_member(node), matches!(name, A | B));
        assert!(dir.join(to).join("package.json").is_file());
        if matches!(name, A | B) {
            assert_eq!(lock["packages"][to]["inBundle"], true);
            assert!(lock["packages"][to].get("resolved").is_none());
            assert!(lock["packages"][to].get("integrity").is_none());
        }
    }
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    arb.frozen_tree().unwrap();
}

#[test]
fn update_child_of_bundler() {
    update(false);
}

#[test]
fn update_parent_of_bundler() {
    update(true);
}

#[test]
fn legacy_members_must_match_the_original_tarball() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let lock = HOISTED.replace(&tarball(A, "1.0.0"), &tarball(A, "2.0.0"));
    let _ = fixture(dir, &lock, PARENT);
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EINVALIDBUNDLE");
}
