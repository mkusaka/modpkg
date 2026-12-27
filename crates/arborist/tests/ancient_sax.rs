//! npm/cli workspaces/arborist/test/arborist/{build-ideal-tree,reify}.js.
//! Original sax lock. The local registry's dependency declarations come
//! from the corresponding npm snapshots, indexed by name and version.
use modpkg_arborist::{Arborist, Flags, ReifyOptions, Tree};
use serde_json::{json, Value};
use std::{cell::RefCell, fs, path::Path};

const LOCK: &str = include_str!("fixtures/sax-lock.json");
const REGISTRY: &str = include_str!("fixtures/sax-registry.json");
const NYC: &str = "node_modules/tap/node_modules/nyc";
const NOTICE: &str = concat!(
    "\nThe package-lock.json file was created with an old version of npm,\n",
    "so supplemental metadata must be fetched from the registry.\n\n",
    "This is a one-time fix-up, please be patient...\n"
);

thread_local! {
    static WARNINGS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

fn warn(heading: &str, message: &str, code: Option<&str>) {
    WARNINGS.with_borrow_mut(|list| list.push(json!([heading, message, code])));
}

fn inflate(dir: &Path, destination: Option<u64>) -> (Arborist, Tree) {
    let arb = Arborist::new(dir).with_legacy_warnings(destination, warn);
    let root = json!({
        "name":"sax","version":"1.2.4","license":"ISC",
        "devDependencies":{"standard":"^8.6.0","tap":"^10.5.1"}
    });
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), LOCK).unwrap();
    let old = arb.load_virtual_for_install().unwrap();
    let registry: Value = serde_json::from_str(REGISTRY).unwrap();
    let mut requests = 0;
    let tree = arb
        .build_ideal_tree_at(root, Some(&old), &[], |edge| {
            requests += 1;
            let id = format!("{}@{}", edge.name, edge.spec);
            let location = edge.to.as_deref().expect("requests use existing pins");
            let pin = &old.inventory.get(location).unwrap().package;
            let mut manifest = registry[&id].clone();
            assert!(manifest.is_object(), "{id}");
            manifest["name"] = json!(edge.name);
            manifest["version"] = json!(edge.spec);
            for field in ["resolved", "integrity"] {
                if let Some(value) = pin.get(field) {
                    manifest[field] = value.clone();
                }
            }
            Ok(manifest)
        })
        .unwrap();
    assert_eq!(requests, 491);
    assert_eq!(
        WARNINGS.take(),
        vec![json!(["ancient lockfile", NOTICE, null])]
    );
    let flags = tree.calc_dep_flags(Flags::default());
    let mut edges = 0;
    let mut optional = 0;
    let mut bundled = 0;
    assert_eq!(tree.inventory.iter().len(), 492);
    for (loc, node) in tree.inventory.iter() {
        let before = old.inventory.get(loc).unwrap();
        assert_eq!(node.version, before.version, "{loc}");
        for key in ["resolved", "integrity"] {
            assert_eq!(node.package[key], before.package[key], "{loc}");
        }
        assert_eq!(flags[loc].dev, !loc.is_empty());
        assert!(!flags[loc].extraneous);
        optional += usize::from(flags[loc].optional);
        bundled += usize::from(tree.is_archive_member(node));
        for edge in node.edges_out.values() {
            assert!(edge.to.is_some(), "{loc} -> {}", edge.name);
            assert!(tree.edge_valid(edge), "{loc} -> {}", edge.name);
            edges += 1;
        }
    }
    assert_eq!((edges, optional, bundled), (709, 24, 205));
    (arb, tree)
}

#[test]
fn inflate_an_ancient_lockfile_by_hitting_the_registry() {
    let dir = tempfile::tempdir().unwrap();
    let (_, tree) = inflate(dir.path(), None);
    assert_eq!(tree.lockfile().unwrap()["lockfileVersion"], 3);
}

#[test]
fn warn_for_ancient_lockfile_even_when_writing_v1() {
    let dir = tempfile::tempdir().unwrap();
    let (_, tree) = inflate(dir.path(), Some(1));
    let lock = tree.lockfile_with_version(Some(1)).unwrap();
    assert_eq!(lock["lockfileVersion"], 1);
    assert_eq!(
        lock["dependencies"]["tap"]["requires"]["nyc"],
        "^11.0.2-candidate.0"
    );
}

#[test]
fn reify_all_ancient_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let (arb, tree) = inflate(dir.path(), None);
    let embedded: Vec<_> = tree
        .inventory
        .iter()
        .filter(|(_, node)| tree.is_archive_member(node))
        .map(|(loc, node)| {
            let (_, suffix) = loc.split_once(NYC).unwrap();
            (
                suffix.trim_start_matches('/').to_owned(),
                node.package.clone(),
            )
        })
        .collect();
    let installed = arb
        .reify_tree(tree, ReifyOptions::default(), |node, dest| {
            fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
            if node.location == NYC {
                fs::create_dir_all(dest.join("bin")).unwrap();
                fs::write(dest.join("bin/nyc.js"), "#!/usr/bin/env node\n").unwrap();
                for (suffix, pkg) in &embedded {
                    let member = dest.join(suffix);
                    fs::create_dir_all(&member).unwrap();
                    fs::write(member.join("package.json"), pkg.to_string()).unwrap();
                }
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(installed.inventory.iter().len(), 492);
    for (loc, _) in installed.inventory.iter() {
        assert!(dir.path().join(loc).join("package.json").is_file(), "{loc}");
    }
    let bin = dir.path().join("node_modules/tap/node_modules/.bin/nyc");
    #[cfg(unix)]
    assert!(bin.is_symlink());
    #[cfg(windows)]
    assert!(bin.with_extension("cmd").is_file());
}
