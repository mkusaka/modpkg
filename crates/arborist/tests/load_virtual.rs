// Tests from workspaces/arborist/test/arborist/load-virtual.js followed by graph regressions.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;
use std::fs;

#[test]
fn loading_without_a_package_lock_fails() {
    let err = Arborist::new("tests/does-not-exist")
        .load_virtual()
        .unwrap_err();
    assert_eq!(err.code, "ENOLOCK");
    assert_eq!(
        err.message,
        "loadVirtual requires existing package-lock.json file"
    );
}

#[test]
fn ignore_npm_shrinkwrap_json_when_loading_virtual_tree() {
    let dir = std::env::temp_dir().join(format!("modpkg-ignore-sw-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("package.json"), "{}").unwrap();
    fs::write(
        dir.join("npm-shrinkwrap.json"),
        r#"{"lockfileVersion":3,"packages":{"":{}}}"#,
    )
    .unwrap();
    let err = Arborist::new(&dir).load_virtual().unwrap_err();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(err.code, "ENOLOCK");
    assert_eq!(
        err.message,
        "loadVirtual requires existing package-lock.json file"
    );
}

#[test]
fn missing_target_in_lock_file() {
    let lock = Shrinkwrap::from_json(json!({"name":"root","lockfileVersion":3,"packages":{
        "":{"workspaces":["packages/*"]},
        "node_modules/@my-scope/my-package":{"resolved":"packages/some-folder/my-package","link":true}
    }})).unwrap();
    let err = Arborist::load_from_shrinkwrap(lock, None).unwrap_err();
    assert_eq!(err.code, "EMISSINGTARGET");
    assert!(err.message.starts_with("Missing target in lock file:"));
    assert!(err.message.contains("but does not exist"));
}

#[test]
fn virtual_tree_with_hoisting_links_and_cycles() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":{
        "":{"name":"app","dependencies":{"a":"*"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1","@s/c":"*"},"devDependencies":{"test":"*"}},
        "node_modules/a/node_modules/b":{"version":"1.0.0","dependencies":{"a":"*"}},
        "node_modules/b":{"version":"2.0.0"},
        "node_modules/@s/c":{"link":true,"resolved":"packages/c"},
        "packages/c":{"name":"@s/c","version":"3.0.0","peerDependencies":{"peer":"*"},"peerDependenciesMeta":{"peer":{"optional":true}}}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let a = tree.inventory.get("node_modules/a").unwrap();
    assert_eq!(a.edges_out.len(), 2);
    assert_eq!(a.edges_in.len(), 2);
    assert_eq!(
        a.edges_out["b"].to.as_deref(),
        Some("node_modules/a/node_modules/b")
    );
    let link = tree
        .inventory
        .get(a.edges_out["@s/c"].to.as_ref().unwrap())
        .unwrap();
    assert_eq!(link.name, "@s/c");
    assert_eq!(link.version.as_deref(), Some("3.0.0"));
    let c = tree.inventory.get(link.target.as_ref().unwrap()).unwrap();
    assert!(c.edges_out["peer"].peer());
    assert!(!c.edges_out["peer"].missing());
}

#[test]
fn prefer_workspace_version() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"workspaces_root","workspaces":["packages/*"],"dependencies":{"foo":"2.3.4"}},
        "packages/foo":{"name":"foo","version":"1.0.0"},
        "node_modules/foo":{"link":true,"resolved":"packages/foo"}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let edge = &tree.root().unwrap().edges_out["foo"];
    assert_eq!(edge.kind, modpkg_arborist::EdgeType::Workspace);
    assert!(tree.edge_valid(edge));
}
