//! Workspace dependencies on the project root, reduced from 11ty/eleventy.
use modpkg_arborist::Arborist;
use serde_json::{json, Value};
use std::fs;

fn fixture() -> (tempfile::TempDir, Arborist, Value) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let root = json!({"name":"@scope/project","version":"1.0.0","workspaces":["packages/*"],"bin":{"project":"cli.js"}});
    fs::write(base.join("package.json"), root.to_string()).unwrap();
    fs::write(base.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    fs::create_dir_all(base.join("packages/app")).unwrap();
    fs::write(
        base.join("packages/app/package.json"),
        json!({"name":"app","version":"1.0.0","dependencies":{"@scope/project":"file:../../"}})
            .to_string(),
    )
    .unwrap();
    let arb = Arborist::new(base);
    let tree = arb
        .build_ideal_tree_at(root, None, &[], |_| panic!("no registry"))
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    fs::write(base.join("package-lock.json"), lock.to_string()).unwrap();
    (dir, arb, lock)
}

#[cfg(unix)]
#[test]
fn workspace_can_link_back_to_root_and_replay() {
    let (_tmp, arb, lock) = fixture();
    let path = arb.path.join("node_modules/@scope/project");
    let expected = json!({"resolved":"","link":true});
    assert_eq!(lock["packages"]["node_modules/@scope/project"], expected);
    for _ in 0..2 {
        let tree = arb.reify(|_, _| panic!("no tarballs")).unwrap();
        assert_eq!(fs::read_link(&path).unwrap().as_os_str(), "../..");
        assert_eq!(
            path.canonicalize().unwrap(),
            arb.path.canonicalize().unwrap()
        );
        assert_eq!(
            arb.path
                .join("node_modules/.bin/project")
                .canonicalize()
                .unwrap(),
            arb.path.join("cli.js").canonicalize().unwrap()
        );
        let hidden: Value = serde_json::from_slice(
            &fs::read(arb.path.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(hidden["packages"]["node_modules/@scope/project"], expected);
        assert!(tree
            .edge_valid(&tree.inventory.get("packages/app").unwrap().edges_out["@scope/project"]));
        assert_eq!(
            arb.load_actual()
                .unwrap()
                .inventory
                .get("node_modules/@scope/project")
                .unwrap()
                .target
                .as_deref(),
            Some("")
        );
    }
}

#[test]
fn root_link_requires_exact_in_project_workspace_spec() {
    let (_tmp, arb, mut lock) = fixture();
    let pkg = arb.path.join("packages/app/package.json");
    for value in [
        "file:../../../",
        "file:../",
        "file:../../other/..",
        "file:/",
        "file:..\\..",
        "*",
    ] {
        lock["packages"]["packages/app"]["dependencies"]["@scope/project"] = value.into();
        fs::write(&pkg, lock["packages"]["packages/app"].to_string()).unwrap();
        fs::write(arb.path.join("package-lock.json"), lock.to_string()).unwrap();
        assert!(arb.frozen_tree().is_err(), "{value}");
        assert!(!arb.path.join("node_modules").exists());
    }
}

// npm/cli test/arborist/reify.js: workspaces, root as-a-workspace.
#[cfg(unix)]
#[test]
fn root_as_a_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = Arborist::new(root);
    let pkg = json!({"name":"workspaces-root-linked","version":"1.0.0","workspaces":[".","a","b"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for (name, manifest) in [
        (
            "a",
            json!({"name":"a","version":"1.0.0","dependencies":{"abbrev":"^1.0.0"}}),
        ),
        ("b", json!({"name":"b","version":"1.0.0"})),
    ] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("package.json"), manifest.to_string()).unwrap();
    }
    let abbrev = json!({"version":"1.1.1","license":"ISC","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz","integrity":"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q=="});
    let tree = arb
        .build_ideal_tree_at(pkg.clone(), None, &[], |edge| {
            assert_eq!(edge.name, "abbrev");
            Ok(abbrev.clone())
        })
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock,
        json!({"name":"workspaces-root-linked","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
            "":pkg,
            "a":{"version":"1.0.0","dependencies":{"abbrev":"^1.0.0"}},
            "b":{"version":"1.0.0"},
            "node_modules/a":{"resolved":"a","link":true},
            "node_modules/b":{"resolved":"b","link":true},
            "node_modules/workspaces-root-linked":{"resolved":"","link":true},
            "node_modules/abbrev":abbrev
        }})
    );
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    arb.reify(|node, dest| {
        assert_eq!(node.name, "abbrev");
        fs::write(
            dest.join("package.json"),
            r#"{"name":"abbrev","version":"1.1.1"}"#,
        )
        .unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(
        root.join("node_modules/workspaces-root-linked")
            .canonicalize()
            .unwrap(),
        root.canonicalize().unwrap()
    );
}
