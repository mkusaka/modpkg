//! npm/cli workspaces/arborist/test/arborist/load-virtual.js:118.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::Value;
use std::fs;

#[test]
fn edited_manifest() {
    let source = include_str!("fixtures/edit-package-json.json");
    let cases: Vec<Value> = serde_json::from_str(source).unwrap();
    assert_eq!(cases.len(), 5);
    for case in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let id = case["id"].as_str().unwrap();
        let arb = Arborist::new(root);
        fs::write(root.join("package.json"), case["manifest"].to_string()).unwrap();
        let file = root.join("package-lock.json");
        fs::write(&file, case["lock"].to_string()).unwrap();
        let mut tree = arb.load_virtual().unwrap();
        let changed = !matches!(id, "ok" | "wsv");
        assert_eq!(tree.flags_suspect(true).unwrap(), changed, "{id}");
        let flags = tree.virtual_flags().unwrap();
        for (loc, expected) in case["flags"].as_object().unwrap() {
            let node = tree.inventory.get(loc).unwrap();
            let f = flags[loc.as_str()];
            for (key, actual) in [
                ("dev", f.dev),
                ("optional", f.optional),
                ("peer", f.peer),
                ("extraneous", f.extraneous),
                ("isWorkspace", tree.is_workspace(node)),
            ] {
                assert_eq!(actual, expected[key] == true, "{id} {loc} {key}");
            }
        }
        if id == "changed" {
            let meta = Shrinkwrap::from_json(case["lock"].clone()).unwrap();
            fs::remove_file(file).unwrap();
            let reused = arb.load_virtual_into(&mut tree, Some(meta)).unwrap();
            assert!(!reused.flags_suspect(false).unwrap());
            let root = reused.root().unwrap();
            assert_eq!(root.edges_out["abbrev"].spec, "^1.1.0");
        }
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js "load a tree with optional
// and dev dependencies", extended to #loadLink and shared link targets.
#[test]
fn virtual_links_copy_target_flags_and_reset_the_root() {
    use modpkg_arborist::Flags;
    use serde_json::json;
    for (key, value) in [
        ("dev", json!(true)),
        ("optional", json!(true)),
        ("peer", json!("false")),
        ("extraneous", json!(1)),
        ("devOptional", json!(true)),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"root","dev":true,
                    "dependencies":{"x":"file:packages/x","y":"file:packages/x"}},
                "node_modules/x":{"link":true,"resolved":"packages/x","extraneous":true},
                "node_modules/y":{"link":true,"resolved":"packages/x"},
                "packages/x":{"name":"x","version":"1.0.0",(key):value}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        assert!(!tree.flags_suspect(true).unwrap());
        let flags = tree.virtual_flags().unwrap();
        assert_eq!(flags[""], Flags::default());
        let expected = Flags {
            dev: key == "dev",
            optional: key == "optional",
            peer: key == "peer",
            extraneous: key == "extraneous",
            dev_optional: matches!(key, "dev" | "optional" | "devOptional"),
        };
        for path in ["node_modules/x", "node_modules/y", "packages/x"] {
            assert_eq!(flags[path], expected, "{key} at {path}");
        }
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js edit-package-json and
// #checkRootEdges. Duplicate declarations survive in the lock even though
// the manifest node has just one live edge per name.
#[test]
fn overlapping_lock_declarations_recompute_stale_flags() {
    use serde_json::json;
    let prod = "dependencies";
    let dev = "devDependencies";
    let peer = "peerDependencies";
    let opt = "optionalDependencies";
    for (first, second, suspect, is_dev, optional) in [
        (dev, prod, true, true, false),
        (dev, peer, true, true, false),
        (peer, prod, true, false, false),
        (opt, prod, false, false, false),
        (dev, opt, true, true, false),
        (opt, peer, true, false, true),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"root",(first):{"x":"1"},(second):{"x":"1"}},
                "node_modules/x":{"version":"1.0.0","extraneous":true}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        assert_eq!(tree.flags_suspect(true).unwrap(), suspect);
        assert!(!tree.flags_suspect(false).unwrap());
        let flags = tree.virtual_flags().unwrap()["node_modules/x"];
        assert_eq!(flags.extraneous, !suspect);
        assert_eq!(flags.dev, is_dev);
        assert_eq!(flags.optional, optional);
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js edit-package-json:
// compare root types, specs and workspace declarations independently.
#[test]
fn borrowed_root_comparison_includes_peers_and_workspace_edges() {
    use serde_json::json;
    let original = json!({
        "name":"root","workspaces":["packages/*"],
        "dependencies":{"a":"1","b":"1"},"optionalDependencies":{"b":"2"},
        "devDependencies":{"c":"3"},"peerDependencies":{"d":"4","e":"5"},
        "peerDependenciesMeta":{"e":{"optional":true}}
    });
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":original,
            "node_modules/lib":{"link":true,"resolved":"packages/lib"},
            "packages/lib":{"name":"lib","version":"1.0.0"}
        }
    }))
    .unwrap();
    for (field, replacement, suspect) in [
        ("dependencies", json!({"a":"1","b":"9"}), false),
        ("dependencies", json!({"b":"1"}), true),
        ("optionalDependencies", json!({"b":"1"}), true),
        ("devDependencies", json!({"c":"3","x":"1"}), true),
        ("peerDependenciesMeta", json!({"e":{"optional":1}}), false),
        ("peerDependenciesMeta", json!({}), true),
        ("workspaces", json!([]), true),
    ] {
        let mut pkg = original.clone();
        pkg[field] = replacement;
        let loaded = Arborist::load_from_shrinkwrap(lock.clone(), Some(pkg));
        let tree = loaded.unwrap();
        assert_eq!(tree.flags_suspect(true).unwrap(), suspect, "{field}");
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js "do not reset flags on
// supplied root option". #loadFromShrinkwrap resets the descendants even
// when all declarations match. The lock remains available in its input form.
#[test]
fn supplied_root_recalculates_descendants_unless_metadata_was_provided() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let root = json!({"name":"root","dependencies":{"p":"1"}});
    let lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":root,
            "node_modules/p":{"version":"1.0.0","dev":true,"optional":true,"peer":true},
            "node_modules/q":{"version":"1.0.0"}
        }
    });
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    let mut tree = arb.load_actual().unwrap();
    for supplied in [false, true, false] {
        let metadata = supplied.then(|| Shrinkwrap::from_json(lock.clone()).unwrap());
        let tree = arb.load_virtual_into(&mut tree, metadata).unwrap();
        assert_eq!(tree.flags_suspect(true).unwrap(), !supplied);
        let flags = tree.virtual_flags().unwrap();
        let p = flags["node_modules/p"];
        assert_eq!((p.dev, p.optional, p.peer), (supplied, supplied, supplied));
        assert_eq!(flags["node_modules/q"].extraneous, !supplied);
        let input = tree.loaded_lock_snapshot().unwrap();
        assert_eq!(input.packages["node_modules/p"]["dev"], true);
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js "load a tree where
// package.json edited" and #checkRootEdges. The lock must cover
// the original spelling as well as agree on every normalized request.
#[test]
fn duplicated_lock_spellings_do_not_invalidate_matching_root_flags() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let live = json!({"name":"root","dependencies":{"a":"1"}});
    fs::write(tmp.path().join("package.json"), live.to_string()).unwrap();
    for (deps, suspect) in [
        (json!({"A":"1","a":"1"}), false),
        (json!({"a":"1","A":"1"}), false),
        (json!({"Ａ":"1","a":"1"}), false),
        (json!({"A":"1"}), true),
        (json!({"A":"2","a":"1"}), true),
    ] {
        let lock = json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"root","dependencies":deps},
                "node_modules/a":{"version":"1.0.0","dev":true}
            }
        });
        fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
        let tree = arb.load_virtual().unwrap();
        assert_eq!(tree.flags_suspect(true).unwrap(), suspect, "{deps}");
        assert_eq!(tree.virtual_flags().unwrap()["node_modules/a"].dev, !suspect);
    }
}

// npm/cli 7acc3775 load-virtual.js #checkRootEdges examines the original
// workspace map before the case-insensitive live edges can hide a member.
#[test]
fn case_colliding_workspace_slots_invalidate_cached_flags() {
    use serde_json::json;

    for (first, last, suspect) in [("a", "b", false), ("a", "A", true), ("foo", "ＦＯＯ", true)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = json!({"name":"root","workspaces":["packages/*"]});
        fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        let mut packages = json!({"":root});
        for (i, name) in [first, last].into_iter().enumerate() {
            let location = format!("packages/{i}");
            let path = tmp.path().join(&location);
            fs::create_dir_all(&path).unwrap();
            let pkg = json!({"name":name,"version":"1.0.0"});
            fs::write(path.join("package.json"), pkg.to_string()).unwrap();
            packages[&location] = pkg;
            packages[&location]["dev"] = json!(true);
            packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":location});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let tree = Arborist::new(tmp.path())
            .load_inspection_tree(lock.unwrap(), Some(root))
            .unwrap();
        assert_eq!(tree.flags_suspect(true).unwrap(), suspect, "{last}");
        let flags = tree.virtual_flags().unwrap();
        assert_eq!(flags["packages/0"].extraneous, suspect);
        assert_eq!(flags["packages/1"].dev, !suspect);
        assert!(!flags["packages/1"].extraneous);
    }
}
