//! Graph projections of npm/cli's Arborist load-actual.js snapshots.
//! Keep manifest inputs separate from the expected edges and flags. Absolute
//! paths, registry metadata and pnpm's empty structural parents are omitted.
use modpkg_arborist::{Arborist, Flags, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write_package(root: &Path, location: &str, pkg: &Value) {
    let path = root.join(location);
    fs::create_dir_all(&path).unwrap();
    if !pkg.is_null() {
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
}

#[cfg(unix)]
fn link(root: &Path, location: &str, destination: &str) {
    let path = root.join(location);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(destination, path).unwrap();
}

fn check_graph(tree: &Tree, fixture: &str, expected: &Value) {
    let flags = tree.calc_dep_flags(Flags::default());
    let nodes = expected.as_object().unwrap();
    assert_eq!(tree.inventory.iter().len(), nodes.len(), "{fixture}");
    for (loc, snapshot) in nodes {
        let context = format!("{fixture}/{loc}");
        let node = tree
            .inventory
            .get(loc)
            .unwrap_or_else(|| panic!("{context}"));
        assert_eq!(
            node.target.as_deref(),
            snapshot["target"].as_str(),
            "{context}"
        );
        assert_eq!(
            node.version.as_deref(),
            snapshot["version"].as_str(),
            "{context}"
        );
        let error = node.errors.first().map(|e| e.code);
        assert_eq!(error, snapshot["error"].as_str(), "{context}");
        let f = flags[loc.as_str()];
        let set = [
            ("dev", f.dev),
            ("optional", f.optional),
            ("peer", f.peer),
            ("extraneous", f.extraneous),
            ("devOptional", f.dev_optional && !f.dev && !f.optional),
        ];
        let names: Vec<_> = set
            .into_iter()
            .filter_map(|(name, yes)| yes.then_some(name))
            .collect();
        assert_eq!(json!(names), snapshot["flags"], "{context}");
        let mut edges = json!({});
        for (name, edge) in &node.edges_out {
            let raw = edge.raw_spec.as_str();
            let spec = if raw.is_empty() { "*" } else { raw };
            edges[name] = json!([edge.kind.as_str(), spec, edge.to]);
        }
        assert_eq!(edges, snapshot["edges"], "{context}");
    }
}

#[test]
fn actual_fixture_matrix() {
    let data = include_str!("fixtures/load-actual.json");
    let fixtures: Value = serde_json::from_str(data).unwrap();
    for (name, fixture) in fixtures.as_object().unwrap() {
        let links = fixture["links"].as_object().unwrap();
        if !cfg!(unix) && !links.is_empty() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(name);
        for (location, pkg) in fixture["manifests"].as_object().unwrap() {
            write_package(&root, location, pkg);
        }
        #[cfg(unix)]
        for (location, target) in links {
            link(&root, location, target.as_str().unwrap());
        }
        if name == "external-dep/root" {
            // The parent's copy cannot satisfy a missing edge inside this project.
            let dep = json!({"name":"dep","version":"1.0.0"});
            write_package(dir.path(), "external-dep/node_modules/dep", &dep);
        }
        let tree = Arborist::new(&root).load_actual().unwrap();
        check_graph(&tree, name, &fixture["expected"]);
    }
}

// The direct and double symlinks in fixtures/index.js both resolve
// to fixtures/root. Its projected target graph must be identical.
#[test]
fn linked_project_roots() {
    let fixtures: Value = serde_json::from_str(include_str!("fixtures/load-actual.json")).unwrap();
    let fixture = &fixtures["root"];
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let root = base.join("root");
    for (loc, pkg) in fixture["manifests"].as_object().unwrap() {
        write_package(&root, loc, pkg);
    }
    fs::create_dir(base.join("deep")).unwrap();
    for (path, target) in [
        ("linkedroot", "root"),
        ("deep/root", "../root"),
        ("deeproot", "deep"),
    ] {
        #[cfg(unix)]
        link(base, path, target);
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target.replace('/', "\\"), base.join(path)).unwrap();
    }
    for path in ["linkedroot", "deeproot/root"] {
        let alias = base.join(path);
        assert!(alias.is_symlink());
        assert_eq!(alias.canonicalize().unwrap(), root.canonicalize().unwrap());
        let tree = Arborist::new(&alias).load_actual().unwrap();
        check_graph(&tree, path, &fixture["expected"]);
        assert_eq!(tree.root().unwrap().package_name(), "root");
    }
}

#[cfg(unix)]
#[test]
fn linked_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({
        "name":"root", "version":"1.0.0",
        "dependencies":{"broken":"1.0.0","safe":"1.0.0"},
        "packageExtensions":{"broken@1":{"dependencies":{"missing":"^1.0.0"}}}
    });
    write_package(root, "", &pkg);
    for name in ["broken", "safe", "missing"] {
        let target = format!(".store/{name}@1.0.0/node_modules/{name}");
        let pkg = json!({"name":name,"version":"1.0.0"});
        write_package(root, &format!("node_modules/{target}"), &pkg);
        if name != "missing" {
            link(root, &format!("node_modules/{name}"), &target);
        }
    }
    link(
        root,
        "node_modules/.store/broken@1.0.0/node_modules/missing",
        "../../missing@1.0.0/node_modules/missing",
    );
    let tree = Arborist::new(root).load_actual().unwrap();
    let broken = tree.link("node_modules/broken").unwrap();
    let edge = &broken.target().edges_out["missing"];
    assert!(tree.edge_valid(edge));
    let installed = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
    assert_eq!(installed.name, "missing");
    let applied = json!({"selector":"broken@1","dependencies":["missing"]});
    for node in [broken.node(), broken.target()] {
        assert_eq!(node.package["packageExtensionsApplied"], applied);
    }
    let safe = tree.link("node_modules/safe").unwrap();
    assert!(safe.package().get("packageExtensionsApplied").is_none());
    let path = root.join(&broken.target().location).join("package.json");
    let disk: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert!(disk.get("dependencies").is_none());
}

#[test]
fn only_installed_packages_can_receive_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({
        "name":"root", "workspaces":["member"],
        "packageExtensions":{
            "root":{"dependencies":{"unexpected":"*"}},
            "member":{"dependencies":{"unexpected":"*"}},
            "dep":{"dependencies":{"added":"1"}}
        }
    });
    write_package(dir.path(), "", &pkg);
    write_package(dir.path(), "member", &json!({"name":"member"}));
    let dep = json!({"name":"dep","version":"1.0.0"});
    write_package(dir.path(), "node_modules/dep", &dep);
    let tree = Arborist::new(dir.path()).load_actual_force().unwrap();
    for loc in ["", "member"] {
        let node = tree.inventory.get(loc).unwrap();
        assert!(!node.edges_out.contains_key("unexpected"));
    }
    let dep = tree.inventory.get("node_modules/dep").unwrap();
    assert_eq!(dep.edges_out["added"].spec, "1");
}

// npm/cli@7acc3775 lib/arborist/load-actual.js #loadFSNode and lib/node.js
// constructor. A scoped root's folder identity survives a declared name.
#[test]
fn inspection_uses_the_scoped_root_folder_as_inventory_name() {
    for (package, display, id) in [
        (
            json!({"name":"published","version":"1.2.3"}),
            "published",
            "published@1.2.3",
        ),
        (
            json!({"version":"1.2.3"}),
            "@scope/folder",
            "@scope/folder@1.2.3",
        ),
        (Value::Null, "@scope/folder", "@scope/folder@"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("@scope").join("folder");
        write_package(&dir, "", &package);
        let arb = Arborist::new(&dir);
        let (cached, _) = arb.load_actual_with_cache_status().unwrap();
        for tree in [cached, arb.load_actual_force().unwrap()] {
            let node = tree.root().unwrap();
            assert_eq!(node.name, "@scope/folder");
            assert_eq!(node.project_name(&dir), display);
            assert_eq!(node.pkgid(), id);
            let slots = tree.inventory.query("name", Some("@scope/folder"));
            assert_eq!(slots.count(), 1);
        }
    }
}
