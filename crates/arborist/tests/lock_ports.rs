//! npm/cli workspaces/arborist/test/shrinkwrap.js, including the
//! dependency-free snapshots in tap-snapshots/test/shrinkwrap.js.test.cjs.
use modpkg_arborist::{shrinkwrap::LockfileEditor, Flags, Node, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, path::Path};
use tempfile::tempdir;

fn empty() -> Value {
    json!({"lockfileVersion":3,"requires":true,"dependencies":{},"packages":{}})
}
fn fixture(path: &Path) -> Value {
    let data = json!({"name":"a","version":"1.2.3","lockfileVersion":1,"requires":true,
 "dependencies":{"abbrev":{"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
 "dependencies":{"@scope/name":{"requires":{"@otherscope/othername":"1.2.3","a-thing-which-is-not-here":"2.4.5"},"dependencies":{"@otherscope/othername":{"resolved":"fake resolved value","integrity":"the integrity is not valid, clearly"}}}}}}});
    fs::write(path.join("package-lock.json"), data.to_string()).unwrap();
    data
}

#[test]
fn default_path() {
    assert_eq!(
        LockfileEditor::reset(Path::new("."), false)
            .unwrap()
            .filename,
        std::env::current_dir().unwrap().join("package-lock.json")
    );
}

#[test]
fn load_and_change_version() {
    let dir = tempdir().unwrap();
    let source = fixture(dir.path());
    let editor = LockfileEditor::load(dir.path()).unwrap();
    let v1 = editor.commit(Some(1)).unwrap();
    let v2 = editor.commit(Some(2)).unwrap();
    let v3 = editor.commit(Some(3)).unwrap();
    assert_eq!(v1, source);
    assert!(!editor.ancient_lockfile);
    assert_eq!(editor.original_version, Some(1));
    assert!(v1.get("packages").is_none());
    assert!(v3.get("dependencies").is_none());
    assert_eq!(editor.commit(None).unwrap(), v3);
    assert_eq!(v2["packages"], v3["packages"]);
    assert_eq!(v2["dependencies"], v1["dependencies"]);
    assert_eq!(
        v2["packages"]
            ["node_modules/abbrev/node_modules/@scope/name/node_modules/@otherscope/othername"]
            ["resolved"],
        "fake resolved value"
    );
    editor.save(Some(1), None).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&editor.filename).unwrap()).unwrap();
    assert_eq!(saved, source);
}

#[test]
fn reset_preserves_disk_state() {
    let dir = tempdir().unwrap();
    fixture(dir.path());
    let mut editor = LockfileEditor::load(dir.path()).unwrap();
    editor.clear();
    for sw in [editor, LockfileEditor::reset(dir.path(), false).unwrap()] {
        assert_eq!(sw.data(), &empty());
        assert_eq!(sw.original_version, Some(3));
        assert!(sw.loaded_from_disk);
        assert_eq!(sw.filename, dir.path().join("package-lock.json"));
    }
}

#[test]
fn missing_and_null_files() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("does/not/exist");
    for editor in [
        LockfileEditor::reset(&missing, false).unwrap(),
        LockfileEditor::load(&missing).unwrap(),
    ] {
        assert_eq!(editor.data(), &empty());
        assert!(!editor.loaded_from_disk);
        assert_eq!(editor.save(None, None).unwrap_err().code, "ENOENT");
        assert!(!editor.filename.exists());
    }
    fs::write(dir.path().join("package-lock.json"), "null").unwrap();
    let reset = LockfileEditor::reset(dir.path(), false).unwrap();
    assert_eq!(reset.data(), &empty());
    assert!(reset.loaded_from_disk);
}

#[test]
fn invalid_json_only_resets_editor() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("package-lock.json");
    fs::write(&file, "this is not valid json {").unwrap();
    let editor = LockfileEditor::load(dir.path()).unwrap();
    assert_eq!(editor.data(), &empty());
    assert!(!editor.loaded_from_disk);
    assert_eq!(Shrinkwrap::load(dir.path()).unwrap_err().code, "EJSONPARSE");
    fs::write(file, r#"{"lockfileVersion":5}"#).unwrap();
    assert!(matches!(LockfileEditor::load(dir.path()),Err(e) if e.code=="ELOCKFILEVERSION"));
}

#[test]
fn empty_root_uses_directory_name() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("empty");
    fs::create_dir(&root).unwrap();
    let mut editor = LockfileEditor::load(&root).unwrap();
    assert_eq!(editor.data(), &empty());
    assert!(!editor.loaded_from_disk);
    editor
        .add(&Node::new("", json!({})).unwrap(), Flags::default())
        .unwrap();
    assert_eq!(
        editor.commit(None).unwrap(),
        json!({"name":"empty","lockfileVersion":3,"requires":true,"packages":{}})
    );
}

#[test]
fn ancient_lockfile() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("package-lock.json"),
        r#"{"name":"sax","dependencies":{"foo":{"version":"1.0.0"}}}"#,
    )
    .unwrap();
    let editor = LockfileEditor::load(dir.path()).unwrap();
    assert!(editor.ancient_lockfile);
    assert_eq!(editor.original_version, None);
    assert_eq!(
        editor.data()["packages"]["node_modules/foo"]["version"],
        "1.0.0"
    );
}

#[test]
fn ignore_npm_shrinkwrap() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("npm-shrinkwrap.json"),
        r#"{"lockfileVersion":1,"name":"foo","version":"1.2.3"}"#,
    )
    .unwrap();
    for editor in [
        LockfileEditor::load(dir.path()).unwrap(),
        LockfileEditor::reset(dir.path(), false).unwrap(),
    ] {
        assert!(!editor.loaded_from_disk);
        assert_eq!(editor.filename, dir.path().join("package-lock.json"));
    }
}

#[test]
fn reset_fresh_hidden_lock() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("node_modules/.package-lock.json");
    fs::create_dir(target.parent().unwrap()).unwrap();
    fs::write(&target, empty().to_string()).unwrap();
    let sw = LockfileEditor::reset(dir.path(), true).unwrap();
    assert_eq!(sw.data(), &empty());
    assert!(sw.loaded_from_disk);
    assert_eq!(sw.filename, target);
}

#[test]
fn dependency_free_save_formats() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"badsave","version":"1.0.0","description":"no node_modules/ will fail"}"#,
    )
    .unwrap();
    let path = dir.path().join("package-lock.json");
    let sw = LockfileEditor::load(dir.path()).unwrap();
    assert_eq!(sw.filename, path);
    sw.save(None, Some("")).unwrap();
    let compact = r#"{"lockfileVersion":3,"requires":true,"packages":{}}"#;
    assert_eq!(fs::read_to_string(&path).unwrap(), compact);
    let sw = LockfileEditor::load(dir.path()).unwrap();
    assert_eq!(sw.indent, "");
    assert_eq!(
        sw.commit(None).unwrap(),
        serde_json::from_str::<Value>(compact).unwrap()
    );
    let pretty = "{\n  \"lockfileVersion\": 3,\n  \"requires\": true,\n  \"packages\": {}\n}\n";
    assert_eq!(sw.render(None, None).unwrap(), pretty);
    sw.save(None, None).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), pretty);
    let sw = LockfileEditor::load(dir.path()).unwrap();
    sw.save(None, Some("\t")).unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        pretty.replace("  ", "\t")
    );
}

#[test]
fn pending_changes() {
    let dir = tempdir().unwrap();
    fixture(dir.path());
    let mut sw = LockfileEditor::load(dir.path()).unwrap();
    let before = sw.commit(Some(2)).unwrap();
    let node = Node::new(
        "node_modules/newthing",
        json!({"name":"newthing","version":"1.2.3"}),
    )
    .unwrap();
    sw.add(&node, Flags::default()).unwrap();
    let after = sw.commit(Some(2)).unwrap();
    assert_ne!(after, before);
    sw.delete(&node.location);
    assert_eq!(sw.commit(Some(2)).unwrap(), before);
    sw.add(&node, Flags::default()).unwrap();
    sw.save(Some(2), None).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&sw.filename).unwrap()).unwrap();
    assert_eq!(saved, after);
}

#[test]
fn delete_without_legacy_dependencies() {
    let dir = tempdir().unwrap();
    let lock = json!({"lockfileVersion":2,"packages":{"node_modules/foo":{},"node_modules/foo/node_modules/bar":{}},
 "dependencies":{"foo":{"resolved":"http://foo.com","integrity":"foo integrity"}}});
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    let mut sw = LockfileEditor::load(dir.path()).unwrap();
    sw.delete("node_modules/foo/node_modules/bar");
    let data = sw.commit(None).unwrap();
    assert_eq!(data["dependencies"], lock["dependencies"]);
    assert_eq!(data["packages"], json!({"node_modules/foo":{}}));
}

#[test]
fn protected_state_prevents_downgrade() {
    let dir = tempdir().unwrap();
    for key in ["patched", "packageExtensionsApplied", "npmExtensionApplied"] {
        let data = json!({"lockfileVersion":3,"packages":{"node_modules/x":{"version":"1.0.0",(key):{"value":"keep"}}}});
        fs::write(dir.path().join("package-lock.json"), data.to_string()).unwrap();
        let editor = LockfileEditor::load(dir.path()).unwrap();
        let saved = editor.commit(Some(1)).unwrap();
        assert_eq!(saved["lockfileVersion"], 4);
        assert_eq!(saved["packages"], data["packages"]);
    }
}

#[test]
fn delete_nested_scoped_package_keeps_tables_aligned() {
    let dir = tempdir().unwrap();
    fixture(dir.path());
    let mut editor = LockfileEditor::load(dir.path()).unwrap();
    let path = "node_modules/abbrev/node_modules/@scope/name/node_modules/@otherscope/othername";
    editor.delete(path);
    let data = editor.commit(Some(2)).unwrap();
    assert!(data["packages"].get(path).is_none());
    assert_eq!(
        data["dependencies"]["abbrev"]["dependencies"]["@scope/name"]["dependencies"],
        json!({})
    );
}

#[cfg(unix)]
#[test]
fn symlinks_do_not_redirect_saves() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let target = dir.path().join("other");
    fs::write(&target, "keep").unwrap();
    let sw = LockfileEditor::load(dir.path()).unwrap();
    symlink(&target, &sw.filename).unwrap();
    assert_eq!(sw.save(None, None).unwrap_err().code, "EINVALIDLOCK");
    assert!(LockfileEditor::load(dir.path()).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
}

// npm/cli 7acc3775 test/shrinkwrap.js "loading in empty dir gets empty
// lockfile", extended to a previous manifest. npm 11.21.3 keeps the
// header version but drops the old root row even with a stale inBundle.
#[test]
fn empty_root_replaces_the_previous_manifest_row() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("empty");
    fs::create_dir(&root).unwrap();
    let data = json!({
        "name":"old","version":"1.2.3","lockfileVersion":3,"requires":true,
        "packages":{"":{"name":"old","version":"1.2.3"}}
    });
    fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
    for pkg in [json!({}), json!({"inBundle":true})] {
        let mut editor = LockfileEditor::load(&root).unwrap();
        let owner = Node::new("", pkg).unwrap();
        editor.add(&owner, Flags::default()).unwrap();
        let lock = editor.commit(None).unwrap();
        assert_eq!(lock["name"], "empty");
        assert_eq!(lock["version"], "1.2.3");
        assert_eq!(lock["packages"], json!({}));
    }
}
