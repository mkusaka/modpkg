//! Remaining LockfileEditor cases from npm/cli workspaces/arborist/test/shrinkwrap.js.
//! The install-types-sw-only package-lock.json is identical to install-types.
//! Expected package metadata comes from tap-snapshots/test/shrinkwrap.js.test.cjs.
use modpkg_arborist::{shrinkwrap::LockfileEditor, Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::fs;

const LOCK: &str = include_str!("fixtures/install-types/lock.json");
const SNAPSHOT: &str = include_str!("fixtures/install-types/sw-only.json");

#[test]
fn lookup_without_cached_packages() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut lock: Value = serde_json::from_str(LOCK).unwrap();
    lock["packages"] = json!({});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let mut editor = LockfileEditor::load(root).unwrap();
    let expected: Value = serde_json::from_str(SNAPSHOT).unwrap();
    let packages = &expected["packages"];
    let entry = editor.get("node_modules/abbrev").unwrap();
    assert_eq!(entry, packages["node_modules/abbrev"]);
    assert_eq!(
        editor.data()["packages"],
        json!({"node_modules/abbrev":entry})
    );
    for path in [
        "node_modules/abbrev/node_modules/@scope/name/node_modules/@otherscope/othername",
        "node_modules/full-git-url",
        "node_modules/symlink",
        "node_modules/unhosted-git",
    ] {
        assert_eq!(editor.get(path).unwrap(), packages[path]);
        assert_eq!(editor.data()["packages"][path], packages[path]);
    }
    assert_eq!(editor.data()["packages"]["abbrev-link-target"], json!({}));
    assert_eq!(editor.get("package/not/found").unwrap(), json!({}));
    assert_eq!(
        editor
            .get("node_modules/old/node_modules/notfound")
            .unwrap(),
        json!({})
    );
    assert!(editor.data()["packages"].get("package/not/found").is_none());
}

#[test]
fn legacy_without_manifest() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("package-lock.json"), LOCK).unwrap();
    let editor = LockfileEditor::load(temp.path()).unwrap();
    let source: Value = serde_json::from_str(LOCK).unwrap();
    let mut snapshot: Value = serde_json::from_str(SNAPSHOT).unwrap();
    snapshot["dependencies"] = source["dependencies"].clone();
    assert_eq!(editor.data(), &snapshot);
    assert!(!temp.path().join("package.json").exists());
}

#[test]
fn linked_root() {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{},
            "some/link/path":{"link":true,"resolved":"actual/project/path"},
            "actual/project/path":{"name":"path","version":"1.2.3","dependencies":{"kid":""}},
            "actual/project/path/node_modules/kid":{"version":"1.2.3"},
            "actual/project/path-other":{"version":"2.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("actual/project/path");
    let mut editor = LockfileEditor::reset(&path, false).unwrap();
    editor.add_link_root(&tree, "some/link/path").unwrap();
    assert_eq!(
        editor.commit(None).unwrap(),
        json!({
            "lockfileVersion":3,
            "requires":true,
            "name":"path",
            "version":"1.2.3",
            "extraneous":true,
            "packages":{
                "":{"version":"1.2.3","dependencies":{"kid":""},"extraneous":true},
                "node_modules/kid":{"version":"1.2.3","extraneous":true}
            }
        })
    );
}

#[cfg(unix)]
#[test]
fn inaccessible_directory() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let permissions = dir.metadata().unwrap().permissions();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = dir.join("package-lock.json").symlink_metadata();
    let loaded = LockfileEditor::load(dir);
    fs::set_permissions(dir, permissions).unwrap();
    let error = denied.unwrap_err();
    if error.kind() == std::io::ErrorKind::NotFound {
        // A privileged runner can traverse mode 000. The OS reports ENOENT.
        assert!(!loaded.unwrap().loaded_from_disk);
        return;
    }
    assert_eq!(error.raw_os_error(), Some(13));
    let error = loaded.err().expect("permission failure should surface");
    assert_eq!(error.code, "EACCES");
    assert_eq!(
        error.message,
        std::io::Error::from_raw_os_error(13).to_string()
    );
}

// test/shrinkwrap.js:175-200. The v3 editor retains the original v1
// dependency tree for lookups, but the public v3 document omits that table.
#[test]
fn legacy_lookup_keeps_both_tables_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = include_str!("fixtures/install-types/manifest.json");
    let path = dir.path().join("package-lock.json");
    fs::write(dir.path().join("package.json"), manifest).unwrap();
    fs::write(&path, LOCK).unwrap();

    let mut editor = LockfileEditor::load(dir.path()).unwrap();
    let root: Value = serde_json::from_str(manifest).unwrap();
    let legacy: Value = serde_json::from_str(LOCK).unwrap();
    assert!(editor.loaded_from_disk);
    assert_eq!(editor.original_version, Some(1));
    assert_eq!(editor.get("").unwrap(), root);
    let data = editor.data();
    assert_eq!(data["lockfileVersion"], 3);
    assert_eq!(data["requires"], true);
    assert_eq!(data["dependencies"], legacy["dependencies"]);
    assert_eq!(data["packages"][""], root);
    assert_eq!(data["packages"]["node_modules/abbrev"]["version"], "1.1.1");
    assert_eq!(fs::read_to_string(&path).unwrap(), LOCK);

    editor.save(None, None).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["lockfileVersion"], 3);
    assert_eq!(saved["requires"], true);
    assert_eq!(saved["packages"], data["packages"]);
    assert!(saved.get("dependencies").is_none());
    assert_eq!(editor.data()["dependencies"], legacy["dependencies"]);
}

// npm/cli 7acc3775 test/shrinkwrap.js "shrinkwrap where root is a
// link node". Changing the target after attaching the link affects
// the header even when its originally indexed version has not changed.
#[test]
fn linked_root_versions_follow_the_current_target_and_folder() {
    let link = "some/link/path";
    let target = "actual/project/path";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},
        (link):{"link":true,"resolved":target},
        (target):{"name":"path","version":"1.0.0"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = LockfileEditor::reset(&tmp.path().join(target), false).unwrap();
    for (name, value, expected) in [
        ("path", json!("2.0.0"), json!("2.0.0")),
        ("path", json!(true), json!(true)),
        ("path", json!(false), json!(null)),
        ("real", json!(1), json!("npm:real@1")),
        ("real", json!("1.0.0"), json!("npm:real@1.0.0")),
    ] {
        let mut node = tree.inventory.delete(target).unwrap();
        node.package["name"] = name.into();
        node.package["version"] = value;
        tree.inventory.add(node);
        editor.add_link_root(&tree, link).unwrap();
        let output = editor.commit(None).unwrap();
        assert_eq!(output["name"], name);
        assert_eq!(output["version"], expected);
        assert_eq!(output["packages"][""].get("name").is_some(), name != "path");
    }
}

// npm/cli 7acc3775 test/shrinkwrap.js "shrinkwrap where root is a
// link node" with Node.inBundle computed before rebasing package paths.
// npm 11.21.3 marks both the direct member and its hoisted dependency.
#[test]
fn linked_root_recomputes_bundle_members_before_rebasing() {
    let link = "some/link/path";
    let target = "actual/project/path";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},
        (link):{"link":true,"resolved":target},
        (target):{"version":"1.0.0","bundleDependencies":["kid"],"dependencies":{"kid":"1"}},
        "actual/project/path/node_modules/kid":{"version":"1.0.0","dependencies":{"leaf":"1"}},
        "actual/project/path/node_modules/leaf":{"version":"1.0.0"},
        "actual/project/path/node_modules/other":{"version":"1.0.0","inBundle":true}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = LockfileEditor::reset(&tmp.path().join(target), false).unwrap();
    editor.add_link_root(&tree, link).unwrap();
    let packages = &editor.commit(None).unwrap()["packages"];
    assert_eq!(packages["node_modules/kid"]["inBundle"], true);
    assert_eq!(packages["node_modules/leaf"]["inBundle"], true);
    assert_eq!(packages["node_modules/other"]["version"], "1.0.0");
    assert!(packages["node_modules/other"].get("inBundle").is_none());
}

// npm/cli 7acc3775 Shrinkwrap.commit, hiddenLockfile branch with the
// link-root fixture from test/shrinkwrap.js. Checked on npm 11.21.3.
#[test]
fn hidden_link_root_skips_legacy_header() {
    let link = "some/link/path";
    let target = "actual/project/path";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},
        (link):{"link":true,"resolved":target},
        (target):{"name":"path","version":"1.0.0","dependencies":{"kid":"1"}},
        "actual/project/path/node_modules/kid":{"version":"1.0.0"}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = LockfileEditor::reset(&tmp.path().join(target), true).unwrap();
    editor.add_link_root(&tree, link).unwrap();
    assert_eq!(
        editor.commit(None).unwrap(),
        json!({
            "lockfileVersion":3,
            "requires":true,
            "packages":{"node_modules/kid":{"version":"1.0.0","extraneous":true}}
        })
    );
}

// npm/cli 7acc3775 Shrinkwrap.metaFromNode calls consistentResolve
// relative to the lock path, including test/shrinkwrap.js's linked root.
// npm 11.21.3 rebases both archives inside the target and shared files.
#[test]
fn linked_root_rebases_file_resolutions_for_public_and_hidden_locks() {
    let link = "some/link/path";
    let target = "actual/project/path";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join(target);
    let absolute = format!("file:{}", root.join("local.tgz").display());
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},
        (link):{"link":true,"resolved":target},
        (target):{"version":"1.0.0"},
        "actual/project/path/node_modules/kid":{"resolved":"file:actual/project/path/foo.tgz"},
        "actual/project/path/node_modules/shared":{"resolved":"file:shared/foo.tgz"},
        "actual/project/path/node_modules/local":{"resolved":absolute}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for hidden in [true, false] {
        let mut editor = LockfileEditor::reset(&root, hidden).unwrap();
        editor.add_link_root(&tree, link).unwrap();
        let packages = &editor.commit(None).unwrap()["packages"];
        assert_eq!(packages["node_modules/kid"]["resolved"], "file:foo.tgz");
        assert_eq!(
            packages["node_modules/shared"]["resolved"],
            "file:../../../shared/foo.tgz"
        );
        assert_eq!(packages["node_modules/local"]["resolved"], "file:local.tgz");
    }
}

// npm/cli 7acc3775 Shrinkwrap.#buildLegacyLockfile with the linked root
// from test/shrinkwrap.js. npm 11.21.3 walks the target's children in
// both v1 and v2, including hoisted bundle members and their requests.
#[test]
fn linked_legacy_locks_walk_only_the_target_children() {
    let link = "some/link/path";
    let target = "actual/project/path";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},
        (link):{"link":true,"resolved":target},
        (target):{"version":"1.0.0","bundleDependencies":["kid"],"dependencies":{"kid":"1"}},
        "actual/project/path/node_modules/kid":{"version":"1.0.0","dependencies":{"leaf":"1"}},
        "actual/project/path/node_modules/leaf":{"version":"1.0.0"},
        "actual/project/path/node_modules/other":{"version":"1.0.0"},
        "actual/project/path-other":{"version":"2.0.0"},
        "actual/project/path-other/node_modules/unrelated":{"version":"2.0.0"},
        "node_modules/unrelated":{"version":"3.0.0"}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = LockfileEditor::reset(&tmp.path().join(target), false).unwrap();
    editor.add_link_root(&tree, link).unwrap();
    for version in [1, 2] {
        let output = editor.commit(Some(version)).unwrap();
        assert_eq!(
            output["dependencies"],
            json!({
                "kid":{"version":"1.0.0","bundled":true,"extraneous":true,"requires":{"leaf":"1"}},
                "leaf":{"version":"1.0.0","bundled":true,"extraneous":true},
                "other":{"version":"1.0.0","extraneous":true}
            })
        );
        assert_eq!(output.get("packages").is_some(), version == 2);
    }
    assert!(editor.commit(None).unwrap().get("dependencies").is_none());
}

// npm/cli 7acc3775 #buildLegacyLockfile checks only the current path.
// npm 11.21.3 serializes each alias and stops before following its
// back-edge to the linked project. The modern table still has that link.
#[test]
fn linked_root_preserves_aliases_and_limits_legacy_cycles_to_the_descent_path() {
    let link = "some/link/path";
    let target = "actual/project/path";
    let lib = "actual/project/path/lib";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},
        (link):{"link":true,"resolved":target},
        (target):{"name":"path","version":"1.0.0"},
        (lib):{"name":"lib","version":"1.0.0","dependencies":{"kid":"1"}},
        "actual/project/path/node_modules/lib":{"link":true,"resolved":lib},
        "actual/project/path/node_modules/other":{"link":true,"resolved":lib},
        "actual/project/path/lib/node_modules/top":{"link":true,"resolved":target},
        "actual/project/path/lib/node_modules/kid":{"version":"1.0.0"}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = LockfileEditor::reset(&tmp.path().join(target), false).unwrap();
    editor.add_link_root(&tree, link).unwrap();
    let output = editor.commit(Some(2)).unwrap();
    let entry = json!({
        "version":"file:lib","extraneous":true,"requires":{"kid":"1"},
        "dependencies":{"kid":{"version":"1.0.0","extraneous":true}}
    });
    assert_eq!(output["dependencies"], json!({"lib":entry,"other":entry}));
    assert_eq!(
        output["packages"]["lib/node_modules/top"],
        json!({"resolved":"","link":true})
    );
}
