//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Registry fixtures contain declarations only, projected from the pinned
//! yargs, webpack 4 and webpack 5 snapshots. No target paths, selected edges
//! or dependency flags are supplied to the resolver.
use modpkg_arborist::{Arborist, Flags, Tree};
use modpkg_node_semver::satisfies;
use serde_json::{json, Value};
use std::fs;

fn resolve(root: Value, fixture: &str, on_fetch: impl Fn(&str, &str)) -> Tree {
    let dir = tempfile::tempdir().unwrap();
    let registry: Value = serde_json::from_str(fixture).unwrap();
    Arborist::new(dir.path())
        .build_ideal_tree_at(root, None, &[], |edge| {
            let versions = registry[&edge.name].as_array().unwrap();
            let manifest = versions
                .iter()
                .rev()
                .find(|p| satisfies(p["version"].as_str().unwrap(), &edge.spec))
                .unwrap_or_else(|| panic!("no candidate for {edge:?}"));
            on_fetch(&edge.name, manifest["version"].as_str().unwrap());
            Ok(manifest.clone())
        })
        .unwrap()
}

fn inspect(tree: &Tree, pins: &[(&str, &str)]) {
    for (location, version) in pins {
        let key = format!("node_modules/{location}");
        let node = tree.inventory.get(&key).unwrap();
        assert_eq!(node.version(), *version, "{location}");
    }
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            if edge.optional() && edge.to.is_none() {
                continue;
            }
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
}

#[test]
fn peer_dep_that_needs_to_be_replaced() {
    let root = json!({"dependencies":{
        "@pmmmwh/react-refresh-webpack-plugin":"^0.4.3",
        "webpack-dev-server":"^3.11.0"
    }});
    let registry = include_str!("fixtures/webpack-peer-registry.json");
    let seen = std::cell::RefCell::new(Vec::new());
    let tree = resolve(root, registry, |name, version| {
        if name == "webpack" || name == "terser-webpack-plugin" {
            seen.borrow_mut().push(format!("{name}@{version}"));
        }
    });
    let requests = seen.into_inner();
    for expected in ["webpack@5.3.2", "terser-webpack-plugin@5.0.3"] {
        assert!(requests.iter().any(|request| request == expected));
    }
    inspect(
        &tree,
        &[
            ("@pmmmwh/react-refresh-webpack-plugin", "0.4.3"),
            ("webpack-dev-server", "3.11.0"),
            ("webpack-dev-middleware", "3.7.2"),
            ("react-refresh", "0.9.0"),
            ("webpack", "4.44.2"),
            ("terser-webpack-plugin", "1.4.5"),
        ],
    );
    let flags = tree.calc_dep_flags(Flags::default());
    assert!(flags["node_modules/webpack"].peer);
    assert!(!flags["node_modules/webpack-dev-server"].peer);
    for (_, node) in tree.inventory.iter() {
        if node.name == "webpack" || node.name == "terser-webpack-plugin" {
            assert!(!node.version().starts_with("5."));
        }
    }
}

#[test]
fn make_sure_yargs_works() {
    let manifest = include_str!("fixtures/yargs-root.json");
    let root: Value = serde_json::from_str(manifest).unwrap();
    let registry = include_str!("fixtures/yargs-peer-registry.json");
    let tree = resolve(root, registry, |_, _| {});
    inspect(
        &tree,
        &[
            ("standardx", "5.0.0"),
            ("standard", "14.3.4"),
            ("gts", "3.0.1"),
            ("eslint", "7.11.0"),
            ("@typescript-eslint/parser", "4.4.1"),
            ("standard/node_modules/eslint", "6.8.0"),
            ("standard/node_modules/eslint-plugin-import", "2.18.2"),
            ("standard/node_modules/eslint-plugin-react", "7.14.3"),
        ],
    );
    for (consumer, provider) in [
        ("@typescript-eslint/parser", "eslint"),
        (
            "standard/node_modules/eslint-plugin-import",
            "standard/node_modules/eslint",
        ),
        (
            "standard/node_modules/eslint-plugin-react",
            "standard/node_modules/eslint",
        ),
    ] {
        let loc = format!("node_modules/{consumer}");
        let request = &tree.inventory.get(&loc).unwrap().edges_out["eslint"];
        assert!(request.peer());
        assert_eq!(request.to, Some(format!("node_modules/{provider}")));
    }
    let flags = tree.calc_dep_flags(Flags::default());
    assert!(flags["node_modules/eslint"].dev);
    assert!(!flags["node_modules/cliui"].dev);
}

#[test]
fn allow_a_link_dep_to_satisfy_a_peer_dep() {
    // Put the common parent under Arborist's project boundary, with
    // main as a member. The relative dependency remains file:../v2.
    const PREFIX: &str = "@isaacs/testing-peer-dep-conflict-chain-";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("v2");
    fs::create_dir(&target).unwrap();
    fs::create_dir(root.join("main")).unwrap();
    let name = format!("{PREFIX}v");
    let link = root.join("node_modules").join(&name);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let local = json!({"name":name,"version":"2.0.0"});
    fs::write(target.join("package.json"), local.to_string()).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","workspaces":["main"]}"#,
    )
    .unwrap();
    let mut main = json!({
        "name":"main","version":"1.0.0",
        "dependencies":{(name.clone()):"file:../v2",(format!("{PREFIX}a")):"1"}
    });
    let manifest = root.join("main/package.json");
    fs::write(&manifest, main.to_string()).unwrap();
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-link-peer.json")).unwrap();
    main["dependencies"][format!("{PREFIX}vv")] = "2".into();
    for installed in [false, true] {
        if installed {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &link).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&target, &link).unwrap();
        }
        let arb = Arborist::new(root)
            .with_workspace_manifest("main", main.clone())
            .unwrap();
        let tree = arb
            .build_ideal_tree_from_disk(&[], |edge| {
                assert_ne!(edge.name, name, "must use the linked peer");
                Ok(registry[&edge.name].clone())
            })
            .unwrap();
        let member = tree.inventory.get("main").unwrap();
        assert_eq!(member.edges_out.len(), 3);
        assert_eq!(member.edges_out[&name].raw_spec, "file:../v2");
        let v = format!("node_modules/{name}");
        let provider = tree.inventory.get(&v).unwrap();
        assert_eq!(provider.target.as_deref(), Some("v2"));
        assert_eq!(provider.edges_in.len(), 2);
        let vv = tree.inventory.get(&format!("{v}v")).unwrap();
        assert_eq!(vv.version(), "2.0.0");
        assert!(vv.edges_out[&name].peer());
        assert_eq!(vv.edges_out[&name].to.as_deref(), Some(v.as_str()));
        let cycle = ["a", "b", "c", "d", "e"];
        for (a, b) in cycle.into_iter().zip(["b", "c", "d", "e", "a"]) {
            let loc = format!("node_modules/{PREFIX}{a}");
            let node = tree.inventory.get(&loc).unwrap();
            assert_eq!(node.version(), "1.0.0");
            let key = format!("{PREFIX}{b}");
            let peer = &node.edges_out[&key];
            assert!(peer.peer() && tree.edge_valid(peer));
            assert_eq!(peer.to, Some(format!("node_modules/{key}")));
        }
        assert_eq!(link.is_symlink(), installed);
    }
}
