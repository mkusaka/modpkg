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
        let mut expected = lock.clone();
        if !omit {
            expected["packages"][""]["name"] = root["name"].clone();
            expected.as_object_mut().unwrap().remove("dependencies");
        }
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
    let hidden = dir.join("node_modules/.package-lock.json");
    assert!(!hidden.exists());
    let no_save = Arborist::new(dir).with_save(false);
    no_save.prune(ReifyOptions::default(), false).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), lock.to_string());
    assert!(!hidden.exists());
    arb.prune(ReifyOptions::default(), false).unwrap();
    let actual = arb.load_actual().unwrap();
    assert!(actual.inventory.get("node_modules/dedent").is_some());
    let peer = "node_modules/babel-plugin-macros";
    assert!(actual.inventory.get(peer).is_none());
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let mut expected = lock.clone();
    expected["packages"].as_object_mut().unwrap().remove(peer);
    assert_eq!(saved, expected);
    let mut cache: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
    assert_eq!(cache["packages"].as_object().unwrap().len(), 1);
    assert_eq!(
        cache["packages"]["node_modules/dedent"],
        saved["packages"]["node_modules/dedent"]
    );
    assert!(cache["packages"]
        .as_object_mut()
        .unwrap()
        .remove(peer)
        .is_none());

    // A matching lock version alone is not enough: changed dependency
    // declarations at the physical package must not be published as trusted.
    fs::remove_file(&hidden).unwrap();
    let mut stale = pkg;
    stale["peerDependencies"]["babel-plugin-macros"] = "^2".into();
    fs::write(dep.join("package.json"), stale.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    arb.prune(ReifyOptions::default(), false).unwrap();
    assert!(!hidden.exists());
}

fn write(dir: &std::path::Path, pkg: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn omit_dev_from_actual() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    let host = json!({
        "name":"prune-actual","version":"1.0.0","devDependencies":{"once":"^1.4.0"}
    });
    write(root, host.clone());
    write(
        &modules.join("abbrev"),
        json!({"name":"abbrev","version":"1.1.1"}),
    );
    write(
        &modules.join("once"),
        json!({"name":"once","version":"1.4.0","dependencies":{"wrappy":"1"}}),
    );
    write(
        &modules.join("wrappy"),
        json!({"name":"wrappy","version":"1.0.2"}),
    );
    let mut options = ReifyOptions::default();
    options.omit.dev = true;
    let arb = Arborist::new(root);
    let removed = arb.prune(options, false).unwrap();
    assert_eq!(removed.len(), 3);
    let saved = fs::read(root.join("package-lock.json")).unwrap();
    let lock: Value = serde_json::from_slice(&saved).unwrap();
    let expected = json!({
        "lockfileVersion":3,"name":"prune-actual","version":"1.0.0","requires":true,
        "packages":{
            "":host,
            "node_modules/once":{"version":"1.4.0","dependencies":{"wrappy":"1"},"dev":true},
            "node_modules/wrappy":{"version":"1.0.2","dev":true}
        }
    });
    assert_eq!(lock, expected);
    let actual = arb.load_actual().unwrap();
    assert_eq!(actual.inventory.iter().len(), 1);
    assert!(actual.root().unwrap().edges_out["once"].missing());
}

#[test]
fn prune_omit_dev_with_bins() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let modules = root.join("node_modules");
    let yes = modules.join("yes");
    let host = json!({
        "name":"prune-dev-bins","version":"1.0.0","devDependencies":{"yes":"^1.0.0"}
    });
    write(root, host);
    let pkg = json!({"name":"yes","version":"1.1.1","bin":{"yes":"yes.js"}});
    write(&yes, pkg.clone());
    fs::write(yes.join("yes.js"), "#!/usr/bin/env node\n").unwrap();
    let links = modpkg_bin_links::BinLinks::default()
        .link(&yes, &pkg, false, false, false)
        .unwrap();
    let arb = Arborist::new(root);
    let mut opts = ReifyOptions::default();
    opts.omit.dev = true;
    arb.prune(opts, true).unwrap();
    assert!(!links.is_empty());
    #[cfg(windows)]
    assert!(modules.join(".bin/yes.cmd").is_file());
    #[cfg(unix)]
    assert!(modules.join(".bin/yes").is_symlink());
    for link in &links {
        assert!(link.symlink_metadata().is_ok());
    }
    assert_eq!(arb.prune(opts, false).unwrap(), ["node_modules/yes"]);
    let mut names: Vec<_> = fs::read_dir(&modules)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, [".bin", ".package-lock.json"]);
    let data = fs::read(modules.join(".package-lock.json")).unwrap();
    let hidden: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(hidden["packages"], json!({}));
    assert!(!yes.exists());
    let actual = arb.load_actual().unwrap();
    assert!(actual.inventory.get("node_modules/yes").is_none());
    for link in links {
        let error = link.symlink_metadata().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
}

#[test]
fn prune_workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let host = json!({
        "name":"prune-workspaces","version":"1.0.0","workspaces":["packages/a","packages/b"],
        "dependencies":{"qs":"","derp":""}
    });
    write(root, host);
    let modules = root.join("node_modules");
    for name in ["a", "b", "once", "wrappy", "qs", "derp"] {
        let mut pkg = json!({"name":name,"version":"1.2.3"});
        match name {
            "a" => pkg["dependencies"] = json!({"once":""}),
            "once" => pkg["dependencies"] = json!({"wrappy":"","derp":""}),
            "derp" => pkg["version"] = "90.2.11".into(),
            _ => {}
        }
        if matches!(name, "a" | "b") {
            write(&root.join("packages").join(name), pkg.clone());
        }
        write(&modules.join(name), pkg);
    }
    let arb = Arborist::new(root);
    let opts = ReifyOptions::default();
    let preview = arb.prune_with_workspaces(opts, true, false).unwrap();
    assert_eq!(preview.len(), 4);
    let snapshot = arb.prune_with_report_snapshot(opts, true, false).unwrap();
    assert_eq!(snapshot.removed, preview);
    assert_eq!(snapshot.filtered_removals, Some(vec![]));
    assert!(snapshot.tree.inventory.get("node_modules/a").is_some());
    assert!(modules.join("once").exists());
    let removed = arb.prune_with_workspaces(opts, false, false).unwrap();
    assert_eq!(removed, preview);
    for name in ["a", "b", "once", "wrappy"] {
        assert!(!modules.join(name).exists(), "{name}");
    }
    for name in [
        "node_modules/qs",
        "node_modules/derp",
        "packages/a",
        "packages/b",
    ] {
        assert!(root.join(name).join("package.json").is_file(), "{name}");
    }
}
