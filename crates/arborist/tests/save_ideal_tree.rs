//! npm/cli workspaces/arborist/test/arborist/reify.js, saving the ideal tree.
//! The expected lock is the "lock after save" TAP snapshot, in npm lock
//! order and with userinfo removed from the synthetic HTTPS repository.
use modpkg_arborist::{Arborist, Node, Shrinkwrap};
use modpkg_npm_package_arg::resolve;
use serde_json::{json, Value};
use std::fs;

#[test]
fn save_false() {
    assert!(!Arborist::should_save_ideal_tree(false, false));
    // npm update can persist the lock without editing package.json.
    assert!(Arborist::should_save_ideal_tree(false, true));
}

#[test]
fn save_some_stuff() {
    const PIN: &str = "71f3ccfefba85d2048484569dba8c1829f6f41d7";
    const SNAPSHOT: &str = include_str!("fixtures/saved-ideal-lock.json");
    let tmp = tempfile::tempdir().unwrap();
    let project = "tap-testdir-reify-saving-the-ideal-tree-save-some-stuff";
    let path = tmp.path().join(project);
    fs::create_dir(&path).unwrap();
    let pkg = json!({
        "bundleDependencies":["a","b","c"],
        "dependencies":{
            "a":"git+ssh://git@github.com:foo/bar#baz",
            "b":"",
            "d":"npm:c@1.x <1.9.9",
            "e":"*",
            "f":"git+https://github.com/baz/quux#asdf",
            "g":"",
            "h":"~1.2.3"
        },
        "devDependencies":{"c":"git+ssh://git@githost.com:a/b/c.git#master"},
        "workspaces":["e"]
    });
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    let mut tree = Arborist::new(&path).load_actual().unwrap();
    let mut root = tree.root().unwrap().clone();
    root.name = project.into();
    // Node supplies a fallback name internally. Save only the actual
    // manifest fields and use the directory name for the lock header.
    root.package = pkg.clone();
    assert!(Arborist::should_save_ideal_tree(true, false));

    // As in the JS simulation, insert the children after loadActual and
    // do not connect their incoming edges. They remain extraneous.
    for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        let section = if name == "c" {
            "devDependencies"
        } else {
            "dependencies"
        };
        let raw = pkg[section][name].as_str().unwrap();
        let req = resolve(Some(name), raw, &path).unwrap();
        let real = if name == "d" { "c" } else { name };
        let mut manifest = json!({"name":real});
        if matches!(name, "b" | "d" | "f" | "h") {
            manifest["version"] = "1.2.3".into();
        }
        if root.bundles(name) {
            manifest["inBundle"] = true.into();
        }
        if matches!(name, "a" | "c" | "f") {
            let base = raw.split_once('#').unwrap().0;
            let pinned = resolve(Some(name), &format!("{base}#{PIN}"), &path).unwrap();
            manifest["resolved"] = pinned.save_spec.unwrap().into();
        } else if name != "e" {
            manifest["resolved"] =
                format!("https://registry.npmjs.org/{real}/-/{real}-1.2.3.tgz").into();
        }
        root.package[section][name] = Arborist::saved_spec(name, &req, &manifest, Some("^")).into();
        let mut node = Node::new(&format!("node_modules/{name}"), manifest).unwrap();
        if name == "e" {
            node.target = Some("e".into());
        }
        tree.inventory.add(node);
    }
    let snapshot: Value = serde_json::from_str(SNAPSHOT).unwrap();
    assert_eq!(root.package, snapshot["packages"][""]);
    tree.inventory.add(root);
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(lock, snapshot);
    let rendered = Shrinkwrap::render(&lock, b"{}").unwrap();
    assert_eq!(rendered, SNAPSHOT);
    assert_eq!(
        Shrinkwrap::render(&lock, rendered.as_bytes()).unwrap(),
        rendered
    );
}
