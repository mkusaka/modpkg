//! npm/cli workspaces/arborist/test/{patched-dependencies-resolve,arborist/reify-patch}.js.
//! In-memory registry manifests and deterministic extracted files replace HTTP mocks.
use modpkg_arborist::{Arborist, Edge, Error, InstallStrategy, Node, ReifyOptions, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

const PATCH: &str = "--- a/index.js\n+++ b/index.js\n@@ -1 +1 @@\n-old\n+new\n";
fn fixture() -> (tempfile::TempDir, Arborist) {
    let d = tempfile::tempdir().unwrap();
    let a = Arborist::new(d.path());
    fs::write(a.path.join("fix.patch"), PATCH).unwrap();
    (d, a)
}
fn root() -> Value {
    json!({"name":"root","version":"1.0.0","dependencies":{"dep":"^1.0.0"},"patchedDependencies":{"dep@1.0.0":"fix.patch"}})
}
fn source(e: &Edge) -> Result<Value, Error> {
    let mut v = json!({"name":e.name,"version":"1.0.0","resolved":format!("https://registry.invalid/{}/-/{}-1.0.0.tgz",e.name,e.name),"integrity":modpkg_ssri::from_data(e.name.as_bytes(),"sha512").unwrap().to_string()});
    if e.name == "parent" {
        v["dependencies"] = json!({"dep":"1.0.0"});
    }
    Ok(v)
}
fn build(a: &Arborist, manifest: Value) -> Result<Tree, Error> {
    fs::write(a.path.join("package.json"), manifest.to_string()).unwrap();
    a.build_ideal_tree_at(manifest, None, &[], source)
}
fn unpack(n: &Node, p: &Path) -> Result<(), Error> {
    fs::create_dir_all(p).unwrap();
    fs::write(
        p.join("package.json"),
        json!({"name":n.name,"version":n.version}).to_string(),
    )
    .unwrap();
    fs::write(p.join("index.js"), "old\n").unwrap();
    Ok(())
}
fn metadata<'a>(t: &'a Tree, name: &str) -> &'a Value {
    &t.inventory
        .get(&format!("node_modules/{name}"))
        .unwrap()
        .package["patched"]
}
#[test]
fn exact_and_shared_file() {
    let (_d, a) = fixture();
    let t = build(&a, root()).unwrap();
    let meta = metadata(&t, "dep");
    assert_eq!(meta["path"], "fix.patch");
    assert!(meta["integrity"].as_str().unwrap().starts_with("sha512-"));
    let shared=build(&a,json!({"dependencies":{"a":"1","b":"1"},"patchedDependencies":{"a@1.0.0":"fix.patch","b@1.0.0":"fix.patch"}})).unwrap();
    for name in ["a", "b"] {
        assert_eq!(metadata(&shared, name), meta);
    }
    let mut empty = root();
    empty["patchedDependencies"] = json!({});
    let empty_tree = build(&a, empty).unwrap();
    assert!(empty_tree
        .inventory
        .iter()
        .all(|(_, n)| n.package.get("patched").is_none()));
}

#[test]
fn workspace_and_local_sources() {
    let (_d, a) = fixture();
    let member = a.path.join("workspace-a");
    fs::create_dir(&member).unwrap();
    let mut v = root();
    v["workspaces"] = json!(["workspace-a"]);
    let mut pkg = json!({"name":"workspace-a","version":"1.0.0"});
    fs::write(member.join("package.json"), pkg.to_string()).unwrap();
    let t = build(&a, v.clone()).unwrap();
    assert!(t.inventory.get("workspace-a").is_some());
    assert_eq!(metadata(&t, "dep")["path"], "fix.patch");
    pkg["patchedDependencies"] = json!({"x@1.0.0":"fix.patch"});
    fs::write(member.join("package.json"), pkg.to_string()).unwrap();
    let e = build(&a, v).unwrap_err();
    assert_eq!(e.code, "EPATCHWORKSPACE");
    assert!(e.message.contains("workspace-a"));
    let mut v = root();
    v["dependencies"]["dep"] = json!("file:./workspace-a");
    fs::write(
        member.join("package.json"),
        r#"{"name":"dep","version":"1.0.0"}"#,
    )
    .unwrap();
    let e = build(&a, v).unwrap_err();
    assert_eq!(e.code, "EPATCHNONREGISTRY");
    assert!(e.message.contains("dep"));
}
#[test]
fn unused_missing_and_invalid() {
    let (_d, a) = fixture();
    let mut v = root();
    v["patchedDependencies"] = json!({"ghost@1.0.0":"fix.patch"});
    let e = build(&a, v.clone()).unwrap_err();
    assert_eq!(e.code, "EPATCHUNUSED");
    assert!(e.message.contains("ghost@1.0.0"));
    let t = build(&Arborist::new(&a.path).with_allow_unused_patches(true), v).unwrap();
    assert!(t
        .inventory
        .iter()
        .all(|(_, n)| n.package.get("patched").is_none()));
    for (file, code) in [
        ("missing.patch", "EPATCHNOTFOUND"),
        ("../escape.patch", "EPATCHUNSAFE"),
    ] {
        let mut v = root();
        v["patchedDependencies"]["dep@1.0.0"] = json!(file);
        let e = build(&a, v).unwrap_err();
        assert_eq!(e.code, code);
        assert!(e.message.contains(file));
    }
}
#[test]
fn uninstall_selectors() {
    let (_d, a) = fixture();
    let a = a.with_removal("dep");
    let mut v = root();
    v["dependencies"] = json!({});
    let t = build(&a, v.clone()).unwrap();
    assert!(t.inventory.get("node_modules/dep").is_none());
    assert!(t
        .root()
        .unwrap()
        .package
        .get("patchedDependencies")
        .is_none());
    for name in ["b", "parent"] {
        v["dependencies"] = json!({(name):"1"});
        v["patchedDependencies"] = json!({"dep@1.0.0":"fix.patch"});
        if name == "b" {
            v["patchedDependencies"]["b@1.0.0"] = json!("fix.patch");
        }
        let t = build(&a, v.clone()).unwrap();
        if name == "b" {
            assert!(t.inventory.get("node_modules/dep").is_none());
        }
        let survivor = if name == "b" { "b" } else { "dep" };
        assert_eq!(metadata(&t, survivor)["path"], "fix.patch");
        assert_eq!(
            t.root().unwrap().package["patchedDependencies"],
            json!({(format!("{survivor}@1.0.0")):"fix.patch"})
        );
    }
}

#[test]
fn revalidate_at_reify() {
    let (_d, a) = fixture();
    let tree = build(&a, root()).unwrap();
    let path = a.path.join("fix.patch");
    fs::remove_file(&path).unwrap();
    let e = a.reify_tree(tree, Default::default(), unpack).unwrap_err();
    assert_eq!(e.code, "EPATCHNOTFOUND");
    assert_eq!(build(&a, root()).unwrap_err().code, "EPATCHNOTFOUND");
    let mut optional = root();
    optional["optionalDependencies"] = optional
        .as_object_mut()
        .unwrap()
        .remove("dependencies")
        .unwrap();
    assert_eq!(build(&a, optional).unwrap_err().code, "EPATCHNOTFOUND");
    fs::write(&path, PATCH).unwrap();
    let tree = build(&a, root()).unwrap();
    fs::write(&path, PATCH.replace("+new", "+changed")).unwrap();
    assert_eq!(
        a.reify_tree(tree, Default::default(), unpack)
            .unwrap_err()
            .code,
        "EPATCHINTEGRITY"
    );
    fs::write(&path, PATCH.replace("-old", "-bad")).unwrap();
    let tree = build(&a, root()).unwrap();
    assert_eq!(
        a.reify_tree(tree, Default::default(), unpack)
            .unwrap_err()
            .code,
        "EPATCHFAILED"
    );
}
#[test]
fn strict_node_gyp() {
    let (_d, a) = fixture();
    fs::write(
        a.path.join("fix.patch"),
        "--- /dev/null\t\n+++ b/binding.gyp\t\n@@ -0,0 +1 @@\n+{}\n",
    )
    .unwrap();
    let tree = build(&a, root()).unwrap();
    let e = a
        .reify_tree(
            tree,
            ReifyOptions {
                strict_allow_scripts: true,
                ..Default::default()
            },
            unpack,
        )
        .unwrap_err();
    assert_eq!(e.code, "ESTRICTALLOWSCRIPTS");
    assert!(
        e.message.contains("install: node-gyp rebuild"),
        "{}",
        e.message
    );
    assert!(!a.path.join("node_modules/dep").exists());
}

fn transition(strategy: InstallStrategy) {
    let (_d, a) = fixture();
    let a = a.with_install_strategy(strategy);
    let mut prior = None;
    for active in [false, true, false] {
        let mut v = root();
        if !active {
            v.as_object_mut().unwrap().remove("patchedDependencies");
        }
        fs::write(a.path.join("package.json"), v.to_string()).unwrap();
        let tree = a
            .build_ideal_tree_at(v, prior.as_ref(), &[], source)
            .unwrap();
        assert_eq!(metadata(&tree, "dep").is_object(), active);
        let lock = tree.lockfile().unwrap();
        if active {
            assert!(tree
                .patch_upgrade_warning(&lock)
                .unwrap()
                .contains("requires lockfileVersion 4"));
            assert_eq!(lock["lockfileVersion"], 4);
            let m = &lock["packages"]["node_modules/dep"]["patched"];
            assert_eq!(m["path"], "fix.patch");
            assert!(m["integrity"].as_str().unwrap().starts_with("sha512-"));
        }
        fs::write(a.path.join("package-lock.json"), lock.to_string()).unwrap();
        let mut extracts = 0;
        a.reify_incremental(
            tree,
            ReifyOptions {
                ignore_scripts: true,
                ..Default::default()
            },
            |n, p| {
                extracts += 1;
                unpack(n, p)
            },
        )
        .unwrap();
        assert_eq!(extracts, 1);
        let restored = a.load_virtual_for_install().unwrap();
        assert_eq!(
            metadata(&restored, "dep"),
            &lock["packages"]["node_modules/dep"]["patched"]
        );
        assert!(restored.patch_upgrade_warning(&lock).is_none());
        let hidden: Value = serde_json::from_slice(
            &fs::read(a.path.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(hidden["lockfileVersion"], 3);
        assert!(restored.patch_upgrade_warning(&hidden).is_none());
        prior = Some(restored);
        let text = if active { "new\n" } else { "old\n" };
        assert_eq!(
            fs::read_to_string(a.path.join("node_modules/dep/index.js")).unwrap(),
            text
        );
        if strategy == InstallStrategy::Linked {
            let slot = fs::read_dir(a.path.join("node_modules/.store"))
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.file_name().unwrap().to_string_lossy().ends_with("+patch"));
            assert_eq!(slot.is_some(), active);
            if let Some(slot) = slot {
                assert!(slot
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("dep@1.0.0-"));
                assert_eq!(
                    fs::read_to_string(slot.join("node_modules/dep/index.js")).unwrap(),
                    text
                );
            }
        }
    }
}
#[test]
fn incremental() {
    transition(InstallStrategy::Hoisted);
}
#[cfg(unix)]
#[test]
fn linked() {
    transition(InstallStrategy::Linked);
}

#[test]
fn skip_requires_pristine_restore() {
    let (_d, a) = fixture();
    let a = a.with_ignore_patch_failures(Default::default());
    let invalid = format!("{PATCH}--- a/gone.js\n+++ b/gone.js\n@@ -1 +1 @@\n-old\n+new\n");
    fs::write(a.path.join("fix.patch"), invalid).unwrap();
    let tree = build(&a, root()).unwrap();
    let (tree, _) = a
        .reify_incremental(tree, Default::default(), unpack)
        .unwrap();
    assert_eq!(
        fs::read_to_string(a.path.join("node_modules/dep/index.js")).unwrap(),
        "old\n"
    );
    assert!(metadata(&tree, "dep").is_null());
    let report = tree.patch_recovery.unwrap();
    assert!(report
        .warnings
        .join("\n")
        .contains("out of sync and `npm ci` will fail"));
    assert_eq!(report.lockfile["lockfileVersion"], 3);
    assert!(report.lockfile["packages"]["node_modules/dep"]
        .get("patched")
        .is_none());
    let hidden: Value =
        serde_json::from_slice(&fs::read(a.path.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    assert!(hidden["packages"]["node_modules/dep"]
        .get("patched")
        .is_none());
    let tree = build(&a, root()).unwrap();
    let mut count = 0;
    let e = a
        .reify_incremental(tree, Default::default(), |n, d| {
            count += 1;
            if count == 1 {
                unpack(n, d)
            } else {
                Err(Error::new("EFETCH", "restore unavailable"))
            }
        })
        .unwrap_err();
    assert_eq!(e.code, "EFETCH");
    assert_eq!(
        fs::read_to_string(a.path.join("node_modules/dep/index.js")).unwrap(),
        "old\n"
    );
    let tree = build(&a, root()).unwrap();
    let e = a
        .with_install_strategy(InstallStrategy::Linked)
        .reify_incremental(tree, Default::default(), unpack)
        .unwrap_err();
    assert_eq!(e.code, "EPATCHFAILED");
    assert!(e.message.contains("install-strategy=linked"));
}

#[test]
fn uninstall_patched_dependency() {
    let (_d, a) = fixture();
    let initial = build(&a, root()).unwrap();
    let prior = a.reify_tree(initial, Default::default(), unpack).unwrap();
    let installed = a.path.join("node_modules/dep");
    assert_eq!(
        fs::read_to_string(installed.join("index.js")).unwrap(),
        "new\n"
    );
    let a = a.with_removal("dep");
    // The CLI removes the dependency declaration before asking Arborist to
    // build the edited tree, then publishes the returned root manifest.
    let mut edited = root();
    edited.as_object_mut().unwrap().remove("dependencies");
    let ideal = a
        .build_ideal_tree_at(edited, Some(&prior), &[], source)
        .unwrap();
    let manifest = &ideal.root().unwrap().package;
    assert!(manifest["dependencies"].get("dep").is_none());
    assert!(manifest.get("patchedDependencies").is_none());
    fs::write(a.path.join("package.json"), manifest.to_string()).unwrap();
    a.reify_incremental(ideal, Default::default(), unpack)
        .unwrap();
    assert!(!installed.exists());
    assert!(a.path.join("fix.patch").is_file());
}
