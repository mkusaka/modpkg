//! npm/cli Arborist workspace4 and testing-asymmetrical-bin fixtures.
//! These are direct file links, without a workspaces declaration.
use modpkg_arborist::{Arborist, Edge, Error, Node, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

const ADDED: &str = "@ruyadorno/package-with-added-bin";

fn manifest(base: &Path, location: &str, pkg: Value) -> Value {
    let dir = base.join(location);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    pkg
}

fn registry(edge: &Edge) -> Result<Value, Error> {
    let version = match (edge.name.as_str(), edge.spec.as_str()) {
        ("mkdirp", "0.x") => "0.5.5",
        ("mkdirp", "1") => "1.0.4",
        ("minimist", _) => "1.2.5",
        (ADDED, "^1.0.0" | "1.0.0") => "1.0.0",
        (ADDED, "^2.0.0" | "2.0.0") => "2.0.0",
        _ => panic!("unexpected request {edge:?}"),
    };
    let mut pkg = json!({"name":edge.name,"version":version,"resolved":format!("https://registry.npmjs.org/{}/-/fixture-{version}.tgz",edge.name),"integrity":"sha512-fixture"});
    if version == "0.5.5" {
        pkg["dependencies"] = json!({"minimist":"^1.2.5"});
    }
    if version == "2.0.0" {
        pkg["bin"] = json!({"added":"file.js"});
    }
    Ok(pkg)
}

fn extract(node: &Node, dir: &Path) -> Result<(), Error> {
    manifest(dir, "", node.package.clone());
    fs::write(dir.join("file.js"), "#!/usr/bin/env node\n").unwrap();
    Ok(())
}

fn workspace4(arb: &Arborist) -> Tree {
    let base = &arb.path;
    let root = manifest(
        base,
        "",
        json!({"dependencies":{"foo":"file:packages/foo","bar":"file:packages/bar"}}),
    );
    manifest(
        base,
        "packages/foo",
        json!({"name":"foo","version":"1.2.3","dependencies":{"mkdirp":"1","bar":"^1.0.0"}}),
    );
    manifest(
        base,
        "packages/bar",
        json!({"name":"bar","version":"1.2.3","dependencies":{"mkdirp":"0.x"}}),
    );
    arb.build_ideal_tree_at(root, None, &[], registry).unwrap()
}

#[test]
fn conflicted_nested_duplicated_dep() {
    let tmp = tempfile::tempdir().unwrap();
    let tree = workspace4(&Arborist::new(tmp.path()));
    let lock = tree.lockfile_v3().unwrap();
    let packages = &lock["packages"];
    assert_eq!(packages["node_modules/mkdirp"]["version"], "0.5.5");
    assert_eq!(packages["node_modules/minimist"]["version"], "1.2.5");
    assert_eq!(
        packages["packages/foo/node_modules/mkdirp"]["version"],
        "1.0.4"
    );
    assert_eq!(packages["node_modules/bar"]["resolved"], "packages/bar");
    assert_eq!(packages.as_object().unwrap().len(), 8);
}

#[test]
fn reify_conflicted_folder_and_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let arb = Arborist::new(base);
    let tree = workspace4(&arb);
    let lock = tree.lockfile_v3().unwrap();
    fs::write(base.join("package-lock.json"), lock.to_string()).unwrap();
    let nested = base.join("packages/foo/node_modules");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join(".gitignore"), "keep").unwrap();
    manifest(
        base,
        "packages/bar/node_modules/unrelated",
        json!({"name":"unrelated"}),
    );
    arb.reify_incremental(tree, Default::default(), extract)
        .unwrap();
    for replay in [false, true] {
        if replay {
            fs::remove_dir_all(nested.join("mkdirp")).unwrap();
            arb.reify(extract).unwrap();
        }
        assert!(base
            .join("packages/bar/node_modules/unrelated/package.json")
            .is_file());
        assert_eq!(
            fs::read_to_string(nested.join(".gitignore")).unwrap(),
            "keep"
        );
        let hidden: Value = serde_json::from_slice(
            &fs::read(base.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        for loc in [
            "node_modules/mkdirp",
            "node_modules/minimist",
            "packages/foo/node_modules/mkdirp",
        ] {
            let pkg: Value =
                serde_json::from_slice(&fs::read(base.join(loc).join("package.json")).unwrap())
                    .unwrap();
            assert_eq!(pkg["version"], lock["packages"][loc]["version"]);
            assert_eq!(hidden["packages"][loc]["version"], pkg["version"]);
        }
    }
}

#[cfg(unix)]
#[test]
fn direct_link_rejects_symlinked_module_root() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let arb = Arborist::new(base);
    let tree = workspace4(&arb);
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), base.join("packages/foo/node_modules")).unwrap();
    let error = arb
        .reify_tree(tree, Default::default(), |_, _| {
            panic!("must reject before extraction")
        })
        .unwrap_err();
    assert_eq!(error.code, "EINVALIDLOCATION");
    assert_eq!(outside.path().read_dir().unwrap().count(), 0);
}

fn asymmetrical(arb: &Arborist, locked: bool) -> Tree {
    let base = &arb.path;
    let root = manifest(
        base,
        "",
        json!({"name":"test-bin-added-transitive-deps","version":"1.0.0","dependencies":{"a":"file:a","b":"file:b"}}),
    );
    let mut lock = json!({"lockfileVersion":1,"requires":true,"dependencies":{}});
    for (name, v) in [("a", 1), ("b", 2)] {
        let deps = json!({(ADDED):format!("^{v}.0.0")});
        let mut pkg = json!({"name":name,"version":"1.0.0","dependencies":deps});
        if name == "b" {
            pkg["bin"] = json!({"b":"file.js"});
        }
        manifest(base, name, pkg);
        fs::write(base.join(name).join("file.js"), "#!/usr/bin/env node\n").unwrap();
        let meta = json!({"version":format!("{v}.0.0"),"resolved":format!("https://registry.npmjs.org/{ADDED}/-/fixture-{v}.0.0.tgz"),"integrity":"sha512-fixture"});
        lock["dependencies"][name] =
            json!({"version":format!("file:{name}"),"requires":deps,"dependencies":{(ADDED):meta}});
    }
    let prior = locked.then(|| {
        fs::write(base.join("package-lock.json"), lock.to_string()).unwrap();
        arb.load_virtual_for_install().unwrap()
    });
    arb.build_ideal_tree_at(root, prior.as_ref(), &[], |edge| {
        if locked {
            assert!(
                matches!(edge.spec.as_str(), "1.0.0" | "2.0.0"),
                "v1 supplemental metadata must use locked versions"
            );
        }
        registry(edge)
    })
    .unwrap()
}

fn check_asymmetrical(locked: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let tree = asymmetrical(&Arborist::new(tmp.path()), locked);
    let packages = &tree.lockfile_v3().unwrap()["packages"];
    let v1 = if locked { "a/" } else { "" };
    assert_eq!(
        packages[format!("{v1}node_modules/{ADDED}")]["version"],
        "1.0.0"
    );
    assert_eq!(
        packages[format!("b/node_modules/{ADDED}")]["version"],
        "2.0.0"
    );
    assert_eq!(packages.as_object().unwrap().len(), 7);
}

#[test]
fn asymmetrical_bin_ideal() {
    check_asymmetrical(false);
}
#[test]
fn asymmetrical_bin_ideal_locked() {
    check_asymmetrical(true);
}

fn install_asymmetrical(locked: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = asymmetrical(&arb, locked);
    arb.reify_tree(tree, Default::default(), extract).unwrap();
    let bin = tmp.path().join("node_modules/.bin");
    #[cfg(unix)]
    assert!(bin.join("b").is_symlink());
    #[cfg(windows)]
    assert!(bin.join("b.cmd").is_file());
    assert_eq!(tmp.path().join("package-lock.json").exists(), locked);
    assert!(tmp
        .path()
        .join(format!("b/node_modules/{ADDED}/package.json"))
        .exists());
}

#[test]
fn asymmetrical_bin_reify() {
    install_asymmetrical(false);
}
#[test]
fn asymmetrical_bin_reify_locked() {
    install_asymmetrical(true);
}

#[test]
fn preserve_unrelated_scoped_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = asymmetrical(&arb, false);
    let sibling = "b/node_modules/@ruyadorno/unrelated";
    let pkg = manifest(
        tmp.path(),
        sibling,
        json!({"name":"@ruyadorno/unrelated","version":"1.0.0"}),
    );
    arb.reify_tree(tree, Default::default(), extract).unwrap();
    let actual: Value =
        serde_json::from_slice(&fs::read(tmp.path().join(sibling).join("package.json")).unwrap())
            .unwrap();
    assert_eq!(actual, pkg);
}

#[cfg(unix)]
#[test]
fn unsafe_existing_scope_leaves_both_installations_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = asymmetrical(&arb, false);
    let outside = tempfile::tempdir().unwrap();
    let modules = tmp.path().join("b/node_modules");
    fs::create_dir(&modules).unwrap();
    let scope = modules.join("@ruyadorno");
    std::os::unix::fs::symlink(outside.path(), &scope).unwrap();
    manifest(tmp.path(), "node_modules/old", json!({"name":"old"}));
    let err = arb
        .reify_tree(tree, Default::default(), extract)
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(tmp.path().join("node_modules/old/package.json").is_file());
    assert!(scope.is_symlink());
    assert_eq!(outside.path().read_dir().unwrap().count(), 0);
}
