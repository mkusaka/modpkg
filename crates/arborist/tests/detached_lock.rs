//! Reduced lock from semantic-release/semantic-release at ee30deb381b48a6a0fdc98dadd6dba79bf85ed4c
//! and semantic-release/github at 00e9b6e74115cb01735b5df681394a0b86640387.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;
use std::fs;

#[test]
fn detached_extraneous_subtree_is_metadata_only() {
    let root = json!({"name":"fixture","version":"1.0.0","dependencies":{"keep":"1"}});
    let orphan = "node_modules/commitizen/node_modules/glob";
    let nested = "node_modules/commitizen/node_modules/minimatch";
    let mut lock = json!({"name":"fixture","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
        "":root,
        (orphan):{"version":"7.2.3","resolved":"https://registry.npmjs.org/glob/-/glob-7.2.3.tgz","extraneous":true,"license":"ISC","dependencies":{"minimatch":"^3.1.1"}},
        (nested):{"version":"3.1.2","extraneous":true,"license":"ISC"},
        "node_modules/keep":{"version":"1.0.0"}
    }});
    let expected = lock.clone();
    // These have a parent in the original lock, so normal pruning applies.
    for path in [
        "node_modules/remove",
        "node_modules/keep/node_modules/remove",
    ] {
        lock["packages"][path] = json!({"version":"1.0.0","extraneous":true});
    }
    let loaded =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock).unwrap(), None).unwrap();
    let ideal =
        Arborist::build_ideal_tree_with_lock(root, Some(&loaded), |_| panic!("unexpected fetch"))
            .unwrap();
    assert_eq!(ideal.inventory.iter().len(), 2);
    for path in [orphan, nested] {
        assert!(ideal.inventory.get(path).is_none());
        assert_eq!(
            ideal.hidden_lockfile().unwrap()["packages"][path],
            expected["packages"][path]
        );
    }
    assert_eq!(ideal.lockfile_for_install(None, false).unwrap(), expected);
    assert_eq!(ideal.lockfile_v3().unwrap(), expected);

    // Three hidden rows describe only one installed package. Reinstalling
    // the unchanged graph must neither drop its files nor create orphans.
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let kept = path.join("node_modules/keep");
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        path.join("package.json"),
        expected["packages"][""].to_string(),
    )
    .unwrap();
    fs::write(path.join("package-lock.json"), expected.to_string()).unwrap();
    fs::write(
        kept.join("package.json"),
        r#"{"name":"keep","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(kept.join("local"), "preserved").unwrap();
    let hidden = path.join("node_modules/.package-lock.json");
    let cache = ideal.hidden_lockfile().unwrap().to_string();
    fs::write(&hidden, &cache).unwrap();
    let (_, reused) = Arborist::new(path)
        .reify_incremental(ideal, Default::default(), |_, _| {
            panic!("unexpected extraction")
        })
        .unwrap();
    assert!(reused);
    assert_eq!(fs::read_to_string(&hidden).unwrap(), cache);
    assert_eq!(fs::read_to_string(kept.join("local")).unwrap(), "preserved");
    assert!(!path.join("node_modules/commitizen").exists());
}
