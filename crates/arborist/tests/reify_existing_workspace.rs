//! Port of npm/cli workspaces/arborist/test/arborist/reify.js (ISC).
//! The JSON fixture retains both npm v2 locks and the installed package
//! manifests from reify-cases/workspaces-non-simplistic.js. Omit upstream
//! test and publishing commands. Use a marker to detect unnecessary removal.
use modpkg_arborist::{Arborist, EdgeType, Tree};
use serde_json::Value;
use std::{fs, path::Path};

fn setup() -> (tempfile::TempDir, Arborist, Tree) {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/workspaces-non-simplistic.json")).unwrap();
    for (key, pkg) in fixture.as_object().unwrap() {
        let file = if key.ends_with(".json") {
            path.join(key)
        } else {
            path.join(key).join("package.json")
        };
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, pkg.to_string()).unwrap();
    }
    let link = path.join("node_modules/pkg-a");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../a", link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(path.join("a"), link).unwrap();
    fs::write(path.join("node_modules/abbrev/marker"), "keep").unwrap();
    let arb = Arborist::new(path);
    let previous = arb.load_virtual().unwrap();
    let ideal = arb
        .build_ideal_tree_at(fixture[""].clone(), Some(&previous), &[], |_| {
            panic!("unexpected registry request")
        })
        .unwrap();
    (tmp, arb, ideal)
}

fn cache(root: &Path) -> Value {
    let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn reify_from_an_actual_loaded_workspace_env() {
    let (tmp, arb, mut ideal) = setup();
    let root = tmp.path();
    for version in [2, 3] {
        assert_eq!(cache(root)["lockfileVersion"], version);
        let (tree, reused) = arb
            .reify_incremental(ideal, Default::default(), |_, _| {
                panic!("unexpected re-extraction from v{version}")
            })
            .unwrap();
        assert!(reused);
        assert_eq!(cache(root), tree.hidden_lockfile().unwrap());
        assert_eq!(tree.inventory.iter().len(), 6);
        let link = tree.inventory.get("node_modules/pkg-a").unwrap();
        assert_eq!(link.target.as_deref(), Some("a"));
        let member = tree.inventory.get("a").unwrap();
        assert!(tree.is_workspace(member));
        assert_eq!(member.package_name(), "pkg-a");
        let flags = tree.calc_dep_flags(Default::default());
        for (from, name, kind) in [
            ("", "pkg-a", EdgeType::Workspace),
            ("", "abbrev", EdgeType::Dev),
            ("a", "@ruyadorno/dep-bar", EdgeType::Prod),
            (
                "node_modules/@ruyadorno/dep-bar",
                "@ruyadorno/dep-foo",
                EdgeType::Prod,
            ),
        ] {
            let edge = &tree.inventory.get(from).unwrap().edges_out[name];
            let location = format!("node_modules/{name}");
            assert_eq!(edge.kind, kind);
            assert_eq!(edge.to.as_deref(), Some(location.as_str()));
            assert!(tree.edge_valid(edge));
            assert_eq!(flags[location.as_str()].dev, name == "abbrev");
            let dep = tree.inventory.get(&location).unwrap();
            assert_eq!(dep.edges_in, [(from.to_string(), name.to_string())]);
        }
        assert!(root.join("node_modules/abbrev/marker").is_file());
        assert_eq!(
            root.join("node_modules/pkg-a").canonicalize().unwrap(),
            root.join("a").canonicalize().unwrap()
        );
        ideal = tree;
    }
}

#[test]
fn invalid_workspace_cache_cannot_skip_repair() {
    for stale in ["manifest", "target", "integrity"] {
        let (tmp, arb, ideal) = setup();
        let root = tmp.path();
        match stale {
            "manifest" => fs::write(
                root.join("node_modules/abbrev/package.json"),
                r#"{"name":"abbrev","version":"0.0.1"}"#,
            )
            .unwrap(),
            "target" => {
                let path = root.join("node_modules/pkg-a");
                #[cfg(unix)]
                fs::remove_file(path).unwrap();
                #[cfg(windows)]
                fs::remove_dir(path).unwrap();
            }
            _ => {
                let mut lock = cache(root);
                lock["packages"]["node_modules/abbrev"]["integrity"] = "sha512-other".into();
                let hidden = root.join("node_modules/.package-lock.json");
                fs::write(hidden, lock.to_string()).unwrap();
            }
        }
        let (_, reused) = arb
            .reify_incremental(ideal, Default::default(), |node, dest| {
                fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
        assert!(!reused, "{stale}");
        assert!(root.join("node_modules/pkg-a").is_symlink());
        assert_eq!(cache(root)["lockfileVersion"], 3);
    }
}
