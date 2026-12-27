//! Port of npm/cli workspaces/arborist/test/arborist/reify.js (ISC).
use modpkg_arborist::Arborist;
use serde_json::json;
use std::fs;

#[test]
fn root_file_overrides_are_visible_to_workspaces() {
    let project = tempfile::tempdir().unwrap();
    let path = project.path();
    let root = json!({
        "name": "root",
        "workspaces": ["hello", "nested/goodbye"],
        "dependencies": {},
        "overrides": {"print": "file:./print"}
    });
    fs::write(path.join("package.json"), root.to_string()).unwrap();
    for (location, name) in [("hello", "hello"), ("nested/goodbye", "second")] {
        let pkg = json!({
            "name": name,
            "version": "1.0.0",
            "dependencies": {"print": "../print"}
        });
        let dir = path.join(location);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    fs::create_dir(path.join("print")).unwrap();
    fs::write(
        path.join("print/package.json"),
        json!({"name":"print","version":"1.0.0","main":"index.js"}).to_string(),
    )
    .unwrap();

    let arb = Arborist::new(path);
    let tree = arb
        .build_ideal_tree_at(root, None, &[], |_| panic!("unexpected fetch"))
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"]["nested/goodbye"]["dependencies"]["print"],
        "../print"
    );
    fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
    arb.reify_tree(tree, Default::default(), |_, _| {
        panic!("unexpected extract")
    })
    .unwrap();
    let check = || {
        for (name, location) in [("print", "print"), ("second", "nested/goodbye")] {
            let link = path.join("node_modules").join(name);
            assert!(link.is_symlink());
            assert_eq!(
                link.canonicalize().unwrap(),
                path.join(location).canonicalize().unwrap()
            );
            #[cfg(unix)]
            assert_eq!(
                link.read_link().unwrap(),
                std::path::Path::new("..").join(location)
            );
        }
    };
    check();
    arb.reify(|_, _| panic!("unexpected extract")).unwrap();
    check();
    assert!(!path.join("nested/print").exists());

    // A genuine registry removal validates the prior graph first. Its
    // lock metadata also lacks the root's workspace override rules.
    let mut old = lock;
    old["packages"][""]["dependencies"] = json!({"unused":"^1.0.0"});
    old["packages"]["node_modules/unused"] = json!({
        "version":"1.0.0",
        "resolved":"https://registry.example/unused/-/unused-1.0.0.tgz",
        "integrity":"sha512-fixture"
    });
    fs::write(path.join("package-lock.json"), old.to_string()).unwrap();
    let replay = arb.reify(|_, _| panic!("removed package")).unwrap();
    assert!(replay.inventory.get("node_modules/unused").is_none());
    check();
}
