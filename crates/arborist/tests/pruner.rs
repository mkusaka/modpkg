//! Translations from npm/cli workspaces/arborist/test/arborist/pruner.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

#[test]
fn prune_actual() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"prune-actual","version":"1.0.0"});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let dep = dir.join("node_modules/abbrev");
    fs::create_dir_all(&dep).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"abbrev","version":"1.1.1"}"#,
    )
    .unwrap();
    let arb = Arborist::new(dir);
    let removed = arb.prune(ReifyOptions::default(), false).unwrap();
    assert_eq!(removed, ["node_modules/abbrev"]);
    assert!(!dep.exists());
    let tree = arb.load_actual().unwrap();
    assert_eq!(tree.inventory.iter().len(), 1);
    let node = tree.root().unwrap();
    assert!(node.location.is_empty());
    assert_eq!(node.package["name"], root["name"]);
    assert_eq!(node.package["version"], root["version"]);
    assert!(node.edges_out.is_empty());
}

#[test]
fn prune_lockfile() {
    for omit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut root = json!({"name":"prune-actual","version":"1.0.0"});
        let mut lock = json!({"name":"prune-actual","version":"1.0.0","lockfileVersion":2,
            "requires":true,"packages":{"":{"version":"1.0.0"}},"dependencies":{}});
        if omit {
            root["devDependencies"] = json!({"once":"^1.4.0"});
            lock["packages"][""] = root.clone();
            let once = json!({"version":"1.4.0","dev":true});
            lock["packages"]["node_modules/once"] = once.clone();
            lock["dependencies"]["once"] = once;
        }
        let expected = lock.clone();
        for (name, version) in [("abbrev", "1.1.1"), ("wrappy", "1.0.2")] {
            if name == "wrappy" && !omit {
                continue;
            }
            let pkg = json!({"version":version,"extraneous":true});
            lock["dependencies"][name] = pkg.clone();
            lock["packages"][format!("node_modules/{name}")] = pkg;
        }
        fs::write(dir.join("package.json"), root.to_string()).unwrap();
        let file = dir.join("package-lock.json");
        fs::write(&file, lock.to_string()).unwrap();
        let arb = Arborist::new(dir);
        let mut options = ReifyOptions::default();
        options.omit.dev = omit;
        arb.prune(options, false).unwrap();
        let actual = arb.load_actual().unwrap();
        assert_eq!(actual.inventory.iter().len(), 1);
        let node = actual.root().unwrap();
        assert_eq!(node.package["name"], root["name"]);
        assert_eq!(node.package["version"], root["version"]);
        if omit {
            assert!(node.edges_out["once"].to.is_none());
        } else {
            assert!(node.edges_out.is_empty());
        }
        let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(saved, expected);
    }
}

#[test]
fn prune_optional_peer() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({
        "name":"prune-lockfile-optional-peer","version":"1.0.0","dependencies":{"dedent":"^1.6.0"}
    });
    let meta = json!({
        "version":"1.6.0","peerDependencies":{"babel-plugin-macros":"^3.1.0"},
        "peerDependenciesMeta":{"babel-plugin-macros":{"optional":true}}
    });
    let lock = json!({
        "name":root["name"],"version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
            "":root,"node_modules/dedent":meta,
            "node_modules/babel-plugin-macros":{"version":"3.1.0","optional":true,"peer":true}
        }
    });
    let file = dir.join("package-lock.json");
    fs::write(&file, lock.to_string()).unwrap();
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let dep = dir.join("node_modules/dedent");
    fs::create_dir_all(&dep).unwrap();
    let mut pkg = meta;
    pkg["name"] = "dedent".into();
    fs::write(dep.join("package.json"), pkg.to_string()).unwrap();
    let arb = Arborist::new(dir);
    arb.prune(ReifyOptions::default(), true).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), lock.to_string());
    let no_save = Arborist::new(dir).with_save(false);
    no_save.prune(ReifyOptions::default(), false).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), lock.to_string());
    arb.prune(ReifyOptions::default(), false).unwrap();
    let actual = arb.load_actual().unwrap();
    assert!(actual.inventory.get("node_modules/dedent").is_some());
    let peer = "node_modules/babel-plugin-macros";
    assert!(actual.inventory.get(peer).is_none());
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let mut expected = lock;
    expected["packages"].as_object_mut().unwrap().remove(peer);
    assert_eq!(saved, expected);
}
