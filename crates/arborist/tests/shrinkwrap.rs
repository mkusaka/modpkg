use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;

#[test]
fn errors_on_a_lockfile_version_newer_than_supported() {
    // workspaces/arborist/test/shrinkwrap.js
    let err = Shrinkwrap::from_json(
        json!({"name":"x","version":"1.0.0","lockfileVersion":5,"requires":true,"packages":{}}),
    )
    .unwrap_err();
    assert_eq!(err.code, "ELOCKFILEVERSION");
}

#[test]
fn alias_and_dev_flags_preserved_in_v3() {
    let root = json!({"name":"app","version":"1.0.0","devDependencies":{"alias":"npm:real@1"}});
    let tree=Arborist::build_ideal_tree(root.clone(),|_|Ok(json!({
        "name":"real","version":"1.0.0","license":{"type":"ISC"},"resolved":"https://registry.example/real",
        "_integrity":"sha512-fixture","devDependencies":{"ignore":"*"},"scripts":{"postinstall":"true"}
    }))).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock,
        json!({"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
            "":root,"node_modules/alias":{"name":"real","version":"1.0.0","resolved":"https://registry.example/real",
            "integrity":"sha512-fixture","dev":true,"license":"ISC","hasInstallScript":true}
        }})
    );
    let reloaded =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock.clone()).unwrap(), None).unwrap();
    assert_eq!(reloaded.lockfile_v3().unwrap(), lock);
}

#[test]
fn refuses_patch_downgrade() {
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":4,"packages":{
        "":{"dependencies":{"a":"1"}},"node_modules/a":{"version":"1.0.0","patched":{"integrity":"sha512-fixture"}}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(tree.lockfile_v3().unwrap_err().code, "ELOCKFILEVERSION");
}
