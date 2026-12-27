//! npm/cli workspaces/arborist/test/arborist/reify.js, link-meta-deps
//! and link-meta-deps-empty. Model the package tarballs in the extractor.
use modpkg_arborist::{Arborist, Edge, Error, Node, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const DEP: &str = "@isaacs/testing-link-dep";
const DEV: &str = "@isaacs/testing-link-dev-dep";
const OWNER: &str = "node_modules/@isaacs/testing-link-dep";
const TARGET: &str = "node_modules/@isaacs/testing-link-dep/target";
const NESTED: &str = "node_modules/@isaacs/testing-link-dep/node_modules/linked-dep";
const HOISTED: &str = "node_modules/linked-dep";
const LOCK: &str = include_str!("fixtures/link-meta-deps.json");

fn project(update: bool) -> Value {
    if update {
        json!({"dependencies":{(DEP):"^2.0.0",(DEV):"^2.0.1"}})
    } else {
        json!({"dependencies":{(DEP):"^1.0.0",(DEV):"^1.0.1"}})
    }
}

fn manifest(edge: &Edge) -> Result<Value, Error> {
    let name = &edge.name;
    let base = name.rsplit('/').next().unwrap();
    let version = edge.spec.trim_start_matches('^');
    let mut pkg = json!({
        "name":name,"version":version,
        "resolved":format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz"),
        "integrity":"sha512-pcFALrJNXI/F0WXRtSUdyJEwdmUV6IwQrTmFwDASfNTv6/fZTyUgXpUtmKGrpFnvzj+mU/2U12lKOVjSErlFNg=="
    });
    if name == DEP {
        pkg["dependencies"] = json!({"linked-dep":"file:target"});
    } else {
        assert_eq!(name, DEV);
        pkg["devDependencies"] = json!({"linked-dev-dep":"file:target"});
    }
    Ok(pkg)
}

fn unpack(node: &Node, dest: &Path) -> Result<(), Error> {
    assert!(matches!(node.name.as_str(), DEP | DEV));
    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
    fs::create_dir(dest.join("target")).unwrap();
    fs::write(
        dest.join("target/package.json"),
        r#"{"name":"linked-dep","version":"1.2.3"}"#,
    )
    .unwrap();
    Ok(())
}

fn install(update: bool) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let old = update.then(|| {
        fs::write(dir.join("package.json"), project(false).to_string()).unwrap();
        fs::write(dir.join("package-lock.json"), LOCK).unwrap();
        let tree = arb.load_virtual_for_install().unwrap();
        assert_eq!(tree.link(NESTED).unwrap().target().location, TARGET);
        tree
    });
    let root = project(update);
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let requests = if update {
        vec![DEP.to_owned(), DEV.to_owned()]
    } else {
        vec![]
    };
    let ideal = arb
        .build_ideal_tree_with_bundles(root, old.as_ref(), &requests, manifest, unpack)
        .unwrap();
    let lock = ideal.lockfile_v3().unwrap();
    let tree = arb
        .reify_tree(ideal, ReifyOptions::default(), unpack)
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 5);
    assert!(tree.inventory.get("node_modules/linked-dev-dep").is_none());
    for name in [DEP, DEV] {
        let request = &tree.root().unwrap().edges_out[name];
        let owner = tree.inventory.get(request.to.as_ref().unwrap()).unwrap();
        assert_eq!(project(update)["dependencies"][name], request.spec);
        assert_eq!(
            owner.version.as_deref(),
            Some(request.spec.trim_start_matches('^'))
        );
    }
    let slot = if update { NESTED } else { HOISTED };
    let edge = &tree.inventory.get(OWNER).unwrap().edges_out["linked-dep"];
    assert_eq!(edge.spec, "file:target");
    assert_eq!(edge.to.as_deref(), Some(slot));
    assert!(tree.edge_valid(edge));
    let link = tree.link(slot).unwrap();
    assert_eq!(link.target().location, TARGET);
    if update {
        assert_eq!(link.resolved().as_deref(), Some("file:../target"));
        assert_eq!(link.target().name, "target");
        assert_eq!(link.target().package_name(), "linked-dep");
        assert_eq!(link.version(), "1.2.3");
    } else {
        assert_eq!(
            link.resolved().as_deref(),
            Some("file:@isaacs/testing-link-dep/target")
        );
        assert_eq!(link.target().name, "linked-dep");
        assert!(link.target().version.is_none());
    }
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    arb.load_virtual_for_install().unwrap();
    for replay in [false, true] {
        if replay {
            arb.reify(unpack).unwrap();
        }
        assert!(dir.join(slot).is_symlink());
        assert_eq!(
            dir.join(slot).canonicalize().unwrap(),
            dir.join(TARGET).canonicalize().unwrap()
        );
    }
}

#[test]
fn link_meta_deps_fresh_install() {
    install(false);
}

#[test]
fn link_meta_deps_update() {
    install(true);
}

#[test]
fn archive_leaf_cannot_gain_hooks_at_reify() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir).with_allow_all_scripts(true);
    let root = project(false);
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let ideal = arb
        .build_ideal_tree_with_bundles(root, None, &[], manifest, unpack)
        .unwrap();
    let err = arb
        .reify_tree(ideal, ReifyOptions::default(), |node, dest| {
            unpack(node, dest)?;
            fs::write(
                dest.join("target/package.json"),
                r#"{"name":"linked-dep","version":"1.2.3","scripts":{"install":"exit 1"}}"#,
            )
            .unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDPACKAGEDATA");
    assert!(!dir.join("node_modules").exists());
}

#[test]
fn reject_archive_leaf_symlinks_and_parent_traversal() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let err = arb
        .build_ideal_tree_with_bundles(
            project(false),
            None,
            &[],
            manifest,
            |_, dest| {
                #[cfg(unix)]
                std::os::unix::fs::symlink(dir, dest.join("target")).unwrap();
                #[cfg(windows)]
                std::os::windows::fs::symlink_dir(dir, dest.join("target")).unwrap();
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    for spec in ["file:../target", "file:node_modules", "file:/target"] {
        let err = arb
            .build_ideal_tree_with_bundles(
                project(false),
                None,
                &[],
                |edge| {
                    let mut pkg = manifest(edge)?;
                    if edge.name == DEP {
                        pkg["dependencies"]["linked-dep"] = json!(spec);
                    }
                    Ok(pkg)
                },
                |_, _| panic!("unexpected extraction"),
            )
            .unwrap_err();
        assert_eq!(err.code, "ERESOLVE");
    }
}
