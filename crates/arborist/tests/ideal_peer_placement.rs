//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Registry fixtures retain the dependency edges involved in each conflict.
use modpkg_arborist::{Arborist, Edge, Error};
use serde_json::{json, Value};
use std::fs;

fn react_registry(edge: &Edge) -> Result<Value, Error> {
    let (version, peer) = match (edge.name.as_str(), edge.spec.as_str()) {
        ("treport", "1.0.2") => {
            return Ok(json!({
                "name":"treport", "version":"1.0.2", "dependencies":{"ink":"^2.6.0"},
                "peerDependencies":{"react":"^16.8.6"}
            }))
        }
        ("ink", "^2.6.0") => {
            return Ok(json!({
                "name":"ink", "version":"2.6.0","dependencies":{"react-reconciler":"^0.24.0"},
                "peerDependencies":{"react":">=16.8.0"}
            }))
        }
        ("react-reconciler", "0.26.0") => ("0.26.0", "^17.0.0"),
        ("react-reconciler", "^0.24.0") => ("0.24.0", "^16.0.0"),
        ("react", range) => {
            let version = ["17.0.1", "16.14.0"]
                .into_iter()
                .find(|v| modpkg_node_semver::satisfies(v, range))
                .unwrap();
            return Ok(json!({"name":"react","version":version}));
        }
        _ => panic!("{edge:?}"),
    };
    Ok(json!({"name":edge.name,"version":version,"peerDependencies":{"react":peer}}))
}

#[test]
fn peer_cannot_be_nested_under_its_consumer() {
    let root = json!({"dependencies":{"treport":"1.0.2","react-reconciler":"0.26.0"}});
    let error = Arborist::build_ideal_tree(root, react_registry).unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
}

fn name(key: &str) -> String {
    format!("@isaacs/testing-peer-dep-conflict-chain-{key}")
}

fn chain(edge: &Edge) -> Result<Value, Error> {
    let key = edge.name.rsplit('-').next().unwrap();
    let major = &edge.spec;
    assert!(matches!(major.as_str(), "1" | "2"));
    let next = match key {
        "override" => {
            return Ok(
                json!({"name":edge.name,"version":"1.0.0","dependencies":{(name("a")):"2",(name("v")):"1"}}),
            )
        }
        "v" | "e" => "a",
        "a" => "b",
        "b" => "c",
        "c" => "d",
        "d" => "e",
        _ => panic!("{edge:?}"),
    };
    Ok(
        json!({"name":edge.name,"version":format!("{major}.0.0"),"peerDependencies":{(name(next)):major}}),
    )
}

#[test]
fn nest_conflicted_peer_set() {
    let root = json!({"dependencies":{(name("override")):"1"}});
    let tree = Arborist::build_ideal_tree(root, chain).unwrap();
    assert_eq!(tree.inventory.iter().len(), 13);
    let prefix = format!("node_modules/{}/", name("override"));
    for (parent, major) in [("", "1.0.0"), (prefix.as_str(), "2.0.0")] {
        for suffix in ["a", "b", "c", "d", "e"] {
            let location = format!("{parent}node_modules/{}", name(suffix));
            assert_eq!(
                tree.inventory.get(&location).unwrap().version.as_deref(),
                Some(major)
            );
        }
    }
    for key in ["override", "v"] {
        assert_eq!(
            tree.inventory
                .get(&format!("node_modules/{}", name(key)))
                .unwrap()
                .version
                .as_deref(),
            Some("1.0.0")
        );
    }
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
}

#[test]
fn failed_update_does_not_keep_resolving() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let missing = "@isaacs/this-does-not-exist-actually";
    let parent = "@isaacs/depends-on-load-failer";
    let mut root = json!({"name":"my-project","version":"1.2.3","dependencies":{(missing):"1.x",(parent):"1.x"}});
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    for pkg in [
        json!({"name":missing,"version":"1.0.0"}),
        json!({"name":parent,"version":"1.0.0","dependencies":{(missing):"1.x"}}),
    ] {
        let path = dir
            .path()
            .join("node_modules")
            .join(pkg["name"].as_str().unwrap());
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    let actual = arb.load_actual().unwrap();
    root["dependencies"][missing] = json!("2.x");
    let mut calls = 0;
    let result = arb.build_ideal_tree_at(root, Some(&actual), &[missing.into()], |edge| {
        calls += 1;
        assert_eq!(calls, 1);
        assert_eq!(edge.name, missing);
        assert_eq!(edge.spec, "2.x");
        Err(Error::new("E404", "not found"))
    });
    assert_eq!(result.unwrap_err().code, "E404");
    assert_eq!(calls, 1);
}

fn force_override(group: &str, suffix: &str) {
    let dir = tempfile::tempdir().unwrap();
    let mut root = json!({"name":name(suffix),"version":"1.0.0","dependencies":{(name("v")):"1"}});
    root[group][name("a")] = json!("2");
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    let fetch = |edge: &Edge| {
        let mut pkg = chain(edge)?;
        let url = format!(
            "https://registry.npmjs.org/{}/-/fixture-{}.tgz",
            edge.name, edge.spec
        );
        pkg["integrity"] = json!(modpkg_ssri::from_data(url.as_bytes(), "sha512")
            .unwrap()
            .to_string());
        pkg["resolved"] = json!(url);
        Ok(pkg)
    };
    for strict in [true, false] {
        let arb = Arborist::new(dir.path()).with_strict_peer_deps(strict);
        let error = arb
            .build_ideal_tree_at(root.clone(), None, &[], fetch)
            .unwrap_err();
        assert_eq!(error.code, "ERESOLVE");
        let arb = arb.with_force_peer_deps(true);
        let tree = arb
            .build_ideal_tree_at(root.clone(), None, &[], fetch)
            .unwrap();
        assert_eq!(tree.inventory.iter().len(), 7);
        for key in ["a", "b", "c", "d", "e", "v"] {
            let node = tree
                .inventory
                .get(&format!("node_modules/{}", name(key)))
                .unwrap();
            assert_eq!(
                node.version.as_deref(),
                Some(if key == "v" { "1.0.0" } else { "2.0.0" })
            );
            for edge in node.edges_out.values() {
                assert_eq!(tree.edge_valid(edge), key != "v");
            }
        }
        let warnings = tree.peer_overrides().collect::<Vec<_>>();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].from, format!("node_modules/{}", name("v")));
        assert_eq!(warnings[0].name, name("a"));
        assert_eq!(warnings[0].spec, "1");
        assert_eq!(
            warnings[0].to.as_deref(),
            Some(format!("node_modules/{}", name("a")).as_str())
        );
        let lock = tree.lockfile_v3().unwrap().to_string();
        fs::write(dir.path().join("package-lock.json"), &lock).unwrap();
        let plain = Arborist::new(dir.path());
        plain
            .reify(|_, _| panic!("an invalid peer reached extraction without force"))
            .unwrap_err();
        arb.reify(|node, path| {
            fs::write(path.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("package-lock.json")).unwrap(),
            lock
        );
    }
}

#[test]
fn force_root_dependency() {
    force_override("dependencies", "override");
}

#[test]
fn force_root_peer_dependency() {
    force_override("peerDependencies", "override-peer");
}

#[test]
fn force_does_not_allow_a_conflicting_source() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path()).with_force_peer_deps(true);
    let root = json!({"dependencies":{(name("v")):"1",(name("a")):"2"}});
    let error = arb
        .build_ideal_tree_at(root, None, &[], |edge| {
            let mut pkg = chain(edge)?;
            if edge.name == name("a") {
                pkg["resolved"] = json!("file:package.tgz");
            }
            Ok(pkg)
        })
        .unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
}

// npm/cli #2000, "allow updating when peer outside of explicit update set".
// Only single-a and single-b are requested. Their provider a and its four
// peers must stay at the versions that were already pinned in the v2 lock.
fn update_two_consumers(major: &str, force: bool) -> Result<modpkg_arborist::Tree, Error> {
    let dir = tempfile::tempdir().unwrap();
    let a = name("a");
    let first = name("single-a");
    let second = name("single-b");
    let mut root = json!({"name":"x","version":"1.0.0","dependencies":{
        (&a):major,(&first):"^1.0.1",(&second):"^1.0.1"
    }});
    let mut lock = json!({"name":"x","lockfileVersion":2,"requires":true,"packages":{"":{"dependencies":root["dependencies"]}}});
    for (key, peer) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "a")] {
        let location = format!("node_modules/{}", name(key));
        let mut pkg =
            json!({"version":format!("{major}.0.0"),"peerDependencies":{(name(peer)):major}});
        if key != "a" {
            pkg["peer"] = json!(true);
        }
        lock["packages"][location] = pkg;
    }
    for dep in [&first, &second] {
        let mut pkg = json!({"version":"1.0.1","peerDependencies":{(&a):"1"}});
        if dep == &second {
            pkg["peerDependencies"][&first] = json!("1");
        }
        lock["packages"][format!("node_modules/{dep}")] = pkg;
    }
    let prior = Arborist::load_from_shrinkwrap(
        modpkg_arborist::Shrinkwrap::from_json(lock)?,
        Some(root.clone()),
    )?;
    root["dependencies"][&first] = json!("2");
    root["dependencies"][&second] = json!("2");
    let updates = [first.clone(), second.clone()];
    Arborist::new(dir.path())
        .with_force_peer_deps(force)
        .build_ideal_tree_at(root, Some(&prior), &updates, |edge| {
            assert!(updates.contains(&edge.name), "unexpected request {edge:?}");
            assert_eq!(edge.spec, "2");
            let mut doc = json!({"name":edge.name,"version":"2.0.1","peerDependencies":{(&a):"1"}});
            if edge.name == second {
                doc["peerDependencies"][&first] = json!("2");
            }
            Ok(doc)
        })
}

fn assert_two_upgrades(tree: &modpkg_arborist::Tree, major: &str) {
    assert_eq!(tree.inventory.iter().len(), 8);
    for key in ["a", "b", "c", "d", "e", "single-a", "single-b"] {
        let dep = name(key);
        let loc = format!("node_modules/{dep}");
        let node = tree.inventory.get(&loc).unwrap();
        if key.starts_with("single-") {
            assert_eq!(node.version.as_deref(), Some("2.0.1"));
            assert_eq!(tree.root().unwrap().edges_out[&dep].spec, "2");
        } else {
            assert_eq!(node.package["version"], format!("{major}.0.0"));
        }
        for edge in node.edges_out.values() {
            let conflict = major == "2" && key.starts_with("single-") && edge.name == name("a");
            assert_eq!(tree.edge_valid(edge), !conflict, "{edge:?}");
            assert_eq!(
                edge.to.as_ref().unwrap(),
                &format!("node_modules/{}", edge.name)
            );
        }
    }
}

#[test]
fn update_with_compatible_provider_outside_the_request() {
    let tree = update_two_consumers("1", false).unwrap();
    assert_two_upgrades(&tree, "1");
    assert_eq!(tree.peer_overrides().count(), 0);
}

#[test]
fn update_with_incompatible_provider_outside_the_request() {
    let tree = update_two_consumers("2", true).unwrap();
    assert_two_upgrades(&tree, "2");
    assert_eq!(tree.peer_overrides().count(), 2);
    assert_eq!(
        update_two_consumers("2", false).unwrap_err().code,
        "ERESOLVE"
    );
}
