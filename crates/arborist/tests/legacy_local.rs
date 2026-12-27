//! Local file cases checked against npm 12.2.3 install --package-lock-only
//! --offline --ignore-scripts --lockfile-version={1,2}. Digest values are
//! placeholders. Frozen tree checks do not extract files.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;
use std::fs;

#[test]
fn file_version_and_registry_resolution_are_distinct() {
    for raw in [
        "file:./vendor/demo-1.2.3.tgz",
        "file:vendor/demo-1.2.3.tgz",
        "./vendor/demo-1.2.3.tgz",
    ] {
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"app","version":"2.0.0","dependencies":{"demo":raw}},
            "node_modules/demo":{"version":"1.2.3","resolved":"file:vendor/demo-1.2.3.tgz","integrity":"sha512-demo"}
        }})).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in [1, 2] {
            let data = tree.lockfile_with_version(Some(version)).unwrap();
            assert_eq!(
                data["dependencies"]["demo"],
                json!({"version":"file:vendor/demo-1.2.3.tgz","integrity":"sha512-demo"})
            );
            let restored = Shrinkwrap::from_json(data).unwrap();
            let node = &restored.packages["node_modules/demo"];
            assert_eq!(node["version"], "1.2.3");
            assert_eq!(node["resolved"], "file:vendor/demo-1.2.3.tgz");
            assert_eq!(node["integrity"], "sha512-demo");
        }
    }
}

#[test]
fn v1_filename_inference_requires_matching_slot() {
    for (name, filename, expected) in [
        ("demo", "demo-1.2.3.tgz", Some("1.2.3")),
        ("@scope/demo", "demo-1.2.3.tgz", Some("1.2.3")),
        ("other", "demo-1.2.3.tgz", None),
        ("demo", "archive.tgz", None),
        ("demo", "demo-invalid.tgz", None),
    ] {
        let source = format!("file:vendor/{filename}");
        let lock = Shrinkwrap::from_json(
            json!({"lockfileVersion":1,"dependencies":{(name):{"version":source}}}),
        )
        .unwrap();
        let meta = &lock.packages[&format!("node_modules/{name}")];
        assert_eq!(meta["version"].as_str(), expected);
        assert_eq!(meta["resolved"], source);
    }
}

#[test]
fn nested_archive_versions_remain_relative_in_legacy_table() {
    let root = json!({"name":"app","version":"2.0.0","dependencies":{"demo":"file:vendor/demo-1.2.3.tgz"}});
    // Put the hoisted dependency first to exercise order-independent resolution.
    let deps = json!({
     "sub":{"version":"file:sub-2.3.4.tgz","integrity":"sha512-sub"},
     "demo":{"version":"file:vendor/demo-1.2.3.tgz","integrity":"sha512-demo","requires":{"sub":"file:sub-2.3.4.tgz"}}
    });
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("vendor")).unwrap();
    for file in ["demo-1.2.3.tgz", "sub-2.3.4.tgz"] {
        fs::write(dir.join("vendor").join(file), "fixture").unwrap();
    }
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let lock = dir.join("package-lock.json");
    fs::write(
        &lock,
        json!({"lockfileVersion":1,"requires":true,"dependencies":deps}).to_string(),
    )
    .unwrap();
    let arb = Arborist::new(dir);
    let frozen = arb.frozen_tree().unwrap();
    for version in [1, 2] {
        let data = frozen.lockfile_with_version(Some(version)).unwrap();
        assert_eq!(data["dependencies"], deps);
        if version == 2 {
            assert_eq!(
                data["packages"]["node_modules/sub"]["resolved"],
                "file:vendor/sub-2.3.4.tgz"
            );
            assert_eq!(
                data["packages"]["node_modules/demo"]["dependencies"]["sub"],
                "file:sub-2.3.4.tgz"
            );
        }
        fs::write(&lock, data.to_string()).unwrap();
        arb.frozen_tree().unwrap();
    }
}

#[test]
fn v1_local_tarball_conversion_rejects_escape_and_directory() {
    for source in [
        "file:../x.tgz",
        "file:/absolute.tgz",
        "file:C:/demo.tgz",
        r"file:..\other.tgz",
        "file:~/project.tgz",
        "file:directory",
    ] {
        assert!(
            Shrinkwrap::from_json(
                json!({"lockfileVersion":1,"dependencies":{"x":{"version":source}}})
            )
            .is_err(),
            "{source}"
        );
    }
}

// Port of npm/cli workspaces/arborist/test/fixtures/tarball-dependencies.
// Substitute manifest fixtures for the archives at the pacote boundary.
fn transitive_tree(arb: &Arborist) -> modpkg_arborist::Tree {
    let root = json!({"dependencies":{
        "@isaacs/testing-file-transitive-a":"file:testing-file-transitive-a/isaacs-testing-file-transitive-a-1.0.0.tgz"
    }});
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    for (id, dir) in [
        ("a", "testing-file-transitive-a"),
        ("b", "testing-file-transitive-b"),
        ("c", "testing-file-transitive-a/c"),
    ] {
        fs::create_dir_all(arb.path.join(dir)).unwrap();
        fs::write(
            arb.path
                .join(dir)
                .join(format!("isaacs-testing-file-transitive-{id}-1.0.0.tgz")),
            "fixture",
        )
        .unwrap();
    }
    arb.build_ideal_tree_at(root, None, &[], |edge| {
        let mut pkg = json!({"name":edge.name,"version":"1.0.0","resolved":edge.spec,"integrity":"sha512-fixture"});
        if edge.name.ends_with("-a") {
            pkg["dependencies"] = json!({
                "@isaacs/testing-file-transitive-b":"file:../testing-file-transitive-b/isaacs-testing-file-transitive-b-1.0.0.tgz",
                "@isaacs/testing-file-transitive-c":"file:./c/isaacs-testing-file-transitive-c-1.0.0.tgz"
            });
        }
        Ok(pkg)
    }).unwrap()
}

#[test]
fn transitive_tarball_ideal_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = transitive_tree(&arb);
    let packages = tree.lockfile_v3().unwrap()["packages"].clone();
    assert_eq!(packages.as_object().unwrap().len(), 4);
    assert_eq!(
        packages["node_modules/@isaacs/testing-file-transitive-b"]["resolved"],
        "file:testing-file-transitive-b/isaacs-testing-file-transitive-b-1.0.0.tgz"
    );
    assert_eq!(
        packages["node_modules/@isaacs/testing-file-transitive-c"]["resolved"],
        "file:testing-file-transitive-a/c/isaacs-testing-file-transitive-c-1.0.0.tgz"
    );
    for version in [1, 2] {
        let lock = tree.lockfile_with_version(Some(version)).unwrap();
        let migrated = Shrinkwrap::from_json(lock).unwrap();
        for id in ["a", "b", "c"] {
            let key = format!("node_modules/@isaacs/testing-file-transitive-{id}");
            assert_eq!(
                migrated.packages[&key]["resolved"],
                packages[&key]["resolved"]
            );
        }
    }
}

#[test]
fn transitive_tarball_reify() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = transitive_tree(&arb);
    fs::write(
        arb.path.join("package-lock.json"),
        tree.lockfile_v3().unwrap().to_string(),
    )
    .unwrap();
    arb.reify(|node, dest| {
        fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    })
    .unwrap();
    for id in ["a", "b", "c"] {
        let name = format!("@isaacs/testing-file-transitive-{id}");
        let manifest = arb
            .path
            .join("node_modules")
            .join(&name)
            .join("package.json");
        let data: serde_json::Value = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
        assert_eq!(data["name"], name);
        assert_eq!(data["version"], "1.0.0");
    }
}

#[cfg(unix)]
#[test]
fn transitive_sibling_rejects_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let tree = transitive_tree(&arb);
    fs::write(
        arb.path.join("package-lock.json"),
        tree.lockfile_v3().unwrap().to_string(),
    )
    .unwrap();
    let sibling = arb.path.join("testing-file-transitive-b");
    let other = arb.path.join("elsewhere");
    fs::rename(&sibling, &other).unwrap();
    std::os::unix::fs::symlink(other, sibling).unwrap();
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EINVALIDLOCATION");
}

#[test]
fn transitive_sibling_cannot_escape_or_hide_a_directory() {
    for raw in ["file:../../outside.tgz", "file:link/../untrusted.tgz"] {
        let data = json!({"lockfileVersion":1, "dependencies":{
            "a":{"version":"file:vendor/a-1.0.0.tgz","requires":{"b":raw}},
            "b":{"version":raw}
        }});
        assert_eq!(
            Shrinkwrap::from_json(data).unwrap_err().code,
            "EINVALIDLOCATION"
        );
    }
}
