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
        assert_eq!(
            tree.virtual_flags().unwrap()["node_modules/a"].dev,
            !suspect
        );
    }
}

// npm/cli 7acc3775 load-virtual.js #checkRootEdges examines the original
// workspace map before the case-insensitive live edges can hide a member.
#[test]
fn case_colliding_workspace_slots_invalidate_cached_flags() {
    use serde_json::json;

    for (first, last, suspect) in [("a", "b", false), ("a", "A", true), ("foo", "ＦＯＯ", true)]
    {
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

// npm/cli 7acc3775 load-virtual.js #loadNode and node.js #loadDeps.
// npm 11.21.3 retains dev edges loaded before a store parent attaches.
#[test]
fn virtual_store_dev_edges_follow_parent_construction_order() {
    use serde_json::json;

    let slot = "node_modules/.store/outer@1";
    let target = "node_modules/.store/outer@1/node_modules/outer";
    for parent in ["before", "after", "absent"] {
        let mut packages = json!({"":{"name":"root","dependencies":{"outer":"1"}}});
        if parent == "before" {
            packages[slot] = json!({});
        }
        packages[target] = json!({
            "name":"outer","version":"1.0.0","devDependencies":{"x":"1"}
        });
        if parent == "after" {
            packages[slot] = json!({});
        }
        packages["node_modules/outer"] = json!({"link":true,"resolved":target});
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let tree = Arborist::new(".")
            .load_inspection_tree(lock.unwrap(), None)
            .unwrap();
        let node = tree.inventory.get(target).unwrap();
        assert_eq!(node.edges_out.contains_key("x"), parent != "before");
    }
}

// npm/cli 7acc3775 load-virtual.js #loadNode and node.js resolveParent.
// Only loadActual's #findMissingEdges synthesizes missing store parents.
#[test]
fn virtual_store_siblings_require_a_parent_record() {
    use serde_json::json;

    for folder in [".store", ".pnpm"] {
        let slot = format!("node_modules/{folder}/outer@1");
        let outer = format!("{slot}/node_modules/outer");
        let sibling = format!("{slot}/node_modules/x");
        for (parent, hoisted) in [(true, true), (false, true), (false, false)] {
            let mut packages = json!({"":{"name":"root","dependencies":{"outer":"1"}}});
            if parent {
                packages[&slot] = json!({});
            }
            packages[&outer] = json!({"name":"outer","version":"1.0.0","dependencies":{"x":"1"}});
            packages[&sibling] = json!({"version":"1.0.0"});
            if hoisted {
                packages["node_modules/x"] = json!({"version":"1.0.0"});
            }
            packages["node_modules/outer"] = json!({"link":true,"resolved":outer});
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = Arborist::new(".")
                .load_inspection_tree(lock.unwrap(), None)
                .unwrap();
            let expected = if parent {
                Some(sibling.as_str())
            } else {
                hoisted.then_some("node_modules/x")
            };
            let node = tree.inventory.get(&outer).unwrap();
            assert_eq!(node.edges_out["x"].to.as_deref(), expected, "{folder}");
        }
    }
}

// npm/cli 7acc3775 lib/node.js PackageJson.syncNormalize. Checked with
// npm 11.21.3 loadVirtual for all, partial and no production overlap.
#[test]
fn virtual_bundle_keys_precede_optional_dependency_normalization() {
    use serde_json::json;

    for (deps, bundled, remaining) in [
        (json!({"a":"1"}), json!(["a"]), Value::Null),
        (
            json!({"a":"1","b":"2"}),
            json!(["a", "b"]),
            json!({"b":"2"}),
        ),
        (json!({}), json!([]), Value::Null),
    ] {
        let package = json!({
            "name":"foo","version":"1.0.0","dependencies":deps,
            "optionalDependencies":{"a":"3"},"bundledDependencies":true
        });
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":package,"node_modules/foo":package}
        }))
        .unwrap();
        let arb = Arborist::new(".");
        let tree = arb.load_inspection_tree(lock, None).unwrap();
        for location in ["", "node_modules/foo"] {
            let node = tree.inventory.get(location).unwrap();
            assert_eq!(node.package["bundleDependencies"], bundled);
            assert!(node.package.get("bundledDependencies").is_none());
            assert_eq!(node.package["dependencies"], remaining);
            assert_eq!(node.edges_out["a"].spec, "3");
        }
    }
}

// npm/cli 7acc3775 lib/dep-valid.js linkValid and accept fallback.
// npm 11.21.3 loadVirtual tests the alternate after a directory mismatch.
#[test]
fn inspected_directory_requests_allow_a_separate_accepted_provider() {
    use serde_json::json;

    for linked in [false, true] {
        for (spec, accept, valid) in [
            ("file:other", "1", true),
            ("file:other", "file:lib", linked),
            ("file:other", "2", false),
            ("file:other", "file:other", false),
            ("2", "file:lib", linked),
            ("file:lib", "2", linked),
        ] {
            let provider = if linked {
                json!({"link":true,"resolved":"lib"})
            } else {
                json!({"version":"1.0.0","resolved":"file:lib"})
            };
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{
                        "name":"root","dependencies":{"lib":spec},
                        "acceptDependencies":{"lib":accept}
                    },
                    "lib":{"name":"lib","version":"1.0.0"},
                    "node_modules/lib":provider
                }
            }))
            .unwrap();
            let arb = Arborist::new(".");
            assert_supplied_file_request(&lock, "", valid);
            let tree = arb.load_inspection_tree(lock, None).unwrap();
            let edge = &tree.root().unwrap().edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), valid, "{spec} {accept} {linked}");
            assert_eq!(tree.edge_error(edge), (!valid).then_some("INVALID"));
        }
    }
}

// npm/cli 7acc3775 lib/from-path.js: a local archive changes the base
// for a directory request. Registry archives use the installed path.
#[test]
fn inspected_links_use_the_requesting_archive_directory() {
    use serde_json::json;

    let arb = Arborist::new(".");
    let owner = "node_modules/owner";
    for resolved in [
        None,
        Some("file:archives/owner.tgz"),
        Some("https://registry.npmjs.org/owner/-/owner-1.0.0.tgz"),
    ] {
        let local = resolved == Some("file:archives/owner.tgz");
        for (spec, path, valid) in [
            ("file:lib", "lib", false),
            ("file:lib", "archives/lib", local),
            ("file:lib", "node_modules/owner/lib", !local),
            ("file:../lib", "lib", local),
            ("file:../../lib", "lib", !local),
        ] {
            let mut package = json!({"name":"owner","version":"1.0.0","dependencies":{"lib":spec}});
            if let Some(url) = resolved {
                package["resolved"] = json!(url);
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":{"name":"root","dependencies":{"owner":"1"}},
                    (owner):package,
                    (path):{"name":"lib","version":"1.0.0"},
                    "node_modules/lib":{"link":true,"resolved":path}
                }
            }))
            .unwrap();
            assert_supplied_file_request(&lock, owner, valid);
            let tree = arb.load_inspection_tree(lock, None).unwrap();
            let node = tree.inventory.get(owner).unwrap();
            let edge = &node.edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), valid, "{resolved:?} {spec} {path}");
        }
    }
}

// npm 11.21.3 load-virtual.js #checkRootEdges. A numeric declaration
// removed from the live manifest invalidates a cached non-extraneous node.
#[test]
fn virtual_flags_compare_array_entries_to_live_numeric_names() {
    use serde_json::json;

    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        for changed in [false, true] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{"":{(field):["1"]},"node_modules/0":{"version":"1.0.0"}}
            }))
            .unwrap();
            let live = if changed {
                json!({})
            } else {
                json!({(field):{"0":"1"}})
            };
            let tree = Arborist::load_from_shrinkwrap(lock, Some(live)).unwrap();
            assert_eq!(tree.flags_suspect(true).unwrap(), changed, "{field}");
            let flags = tree.virtual_flags().unwrap();
            assert_eq!(flags["node_modules/0"].extraneous, changed, "{field}");
        }
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js edited package.json,
// extended with stale declarations checked against npm 11.21.3.
#[test]
fn edited_manifest_does_not_validate_discarded_lock_edges() {
    use serde_json::json;

    let live = json!({"name":"root","dependencies":{"x":"1"}});
    for (field, key, stale, changed) in [
        ("dependencies", "x", json!(false), true),
        ("devDependencies", "y", json!(2), true),
        ("acceptDependencies", "x", json!(false), false),
    ] {
        let mut old = live.clone();
        old[field][key] = stale;
        let document = json!({
            "lockfileVersion":3,"requires":true,
            "packages":{"":old,"node_modules/x":{"version":"1.0.0","dev":true}}
        });
        let lock = Shrinkwrap::from_json(document.clone()).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, Some(live.clone())).unwrap();
        assert_eq!(tree.flags_suspect(true).unwrap(), changed, "{field}");
        assert_eq!(
            tree.virtual_flags().unwrap()["node_modules/x"].dev,
            !changed
        );

        // With no manifest the lock entry itself constructs the root.
        let lock = Shrinkwrap::from_json(document).unwrap();
        assert!(Arborist::load_from_shrinkwrap(lock, None).is_err());
    }
}

// npm 11.21.3 loadVirtual and PackageJson.syncNormalize optionalDedupe.
// Deleting an array index leaves a hole without renumbering later edges.
#[test]
fn inspected_optional_arrays_shadow_production_before_reading_edges() {
    use serde_json::json;

    for (production, remaining) in [
        (json!({"0":"1","1":"2"}), json!({"1":"2"})),
        (json!(["1", "2"]), json!([null, "2"])),
        (json!(["1"]), Value::Null),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"child":"1"}},
                "node_modules/child":{
                    "version":"1.0.0","dependencies":production,"optionalDependencies":["3"]
                }
            }
        }))
        .unwrap();
        let tree = Arborist::new(".").load_inspection_tree(lock, None).unwrap();
        let child = tree.inventory.get("node_modules/child").unwrap();
        assert_eq!(child.package["dependencies"], remaining);
        assert!(child.edges_out["0"].optional());
        assert_eq!(child.edges_out["0"].spec, "3");
        assert_eq!(child.edges_out.contains_key("1"), !remaining.is_null());
    }
}

// npm/cli@7acc3775 load-virtual.js #loadFromShrinkwrap. A missing
// dependency becomes reachable during hydration. Only a root supplied
// without metadata forces recalculation of its previously extra children.
#[test]
fn supplied_metadata_keeps_flags_on_existing_unreplaced_children() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":root,"node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}}
    }});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    for name in ["b", "c"] {
        let slot = dir.join("node_modules").join(name);
        fs::create_dir_all(&slot).unwrap();
        let pkg = json!({"name":name,"version":"1.0.0"});
        fs::write(slot.join("package.json"), pkg.to_string()).unwrap();
    }
    let arb = Arborist::new(dir);
    for supplied in [false, true] {
        let mut tree = arb.load_actual_force().unwrap();
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let metadata = supplied.then_some(lock);
        let tree = arb.load_virtual_into(&mut tree, metadata).unwrap();
        let flags = tree.virtual_flags().unwrap();
        assert_eq!(flags["node_modules/b"].extraneous, supplied);
        assert_eq!(flags["node_modules/b"].dev, supplied);
        assert_eq!(flags["node_modules/b"].optional, supplied);
        for selector in [".dev", ":extraneous"] {
            let hits = tree.query_selector_all(selector, "").unwrap();
            let has_b = hits.iter().any(|n| n.node.location == "node_modules/b");
            assert_eq!(has_b, supplied, "{selector}");
        }
        assert!(flags["node_modules/c"].extraneous);
        assert!(!flags["node_modules/a"].extraneous);
        let original = tree.loaded_lock_snapshot().unwrap();
        assert!(!original.packages.contains_key("node_modules/b"));
    }
}

// npm/cli@7acc3775 load-virtual.js #loadFromShrinkwrap and calc-dep-flags.js.
// Replacing a removes its only path to b. The retained b is never reset,
// even if the supplied root has no metadata and triggers a flag walk.
#[test]
fn supplied_root_resets_only_nodes_present_in_the_lock() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":root,"node_modules/a":{"version":"1.0.0"}
    }});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    for pkg in [
        json!({"name":"a","version":"1.0.0","dependencies":{"b":"1"}}),
        json!({"name":"b","version":"1.0.0"}),
    ] {
        let slot = dir.join("node_modules").join(pkg["name"].as_str().unwrap());
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("package.json"), pkg.to_string()).unwrap();
    }
    let arb = Arborist::new(dir);
    for supplied in [false, true] {
        let mut tree = arb.load_actual_force().unwrap();
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let metadata = supplied.then_some(lock);
        let tree = arb.load_virtual_into(&mut tree, metadata).unwrap();
        let flags = tree.virtual_flags().unwrap();
        assert_eq!(flags["node_modules/b"], modpkg_arborist::Flags::default());
        let fresh = tree.calc_dep_flags(modpkg_arborist::Flags::default());
        assert!(fresh["node_modules/b"].extraneous);
    }
}

// npm/cli@7acc3775 lib/arborist/index.js workspaceDependencySet reads the
// child's active extraneous flag, including after loadVirtual({ root }).
#[test]
fn supplied_root_scope_respects_virtual_extraneous_flags() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":root,"node_modules/a":{"version":"1.0.0"},
        "node_modules/a/node_modules/x":{"version":"1.0.0"},
        "node_modules/a/node_modules/y":{"version":"1.0.0","extraneous":true}
    }});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    let arb = Arborist::new(dir);
    for supplied in [false, true] {
        let mut tree = arb.load_actual_force().unwrap();
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let metadata = supplied.then_some(lock);
        let tree = arb.load_virtual_into(&mut tree, metadata).unwrap();
        let scope = tree.workspace_dependency_set(&[], true, |_, _| {});
        assert!(scope.contains("node_modules/a"));
        assert_eq!(scope.contains("node_modules/a/node_modules/x"), !supplied);
        assert!(scope.contains("node_modules/a/node_modules/y"));
    }
}

// npm/cli@7acc3775 lib/query-selector-all.js reads node[type] and
// edgeIsType. Direct queries on a disk virtual tree use recorded classes
// as well as incoming requests, without an extra dependency flag reset.
#[test]
fn direct_virtual_queries_combine_recorded_classes_and_incoming_edges() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","devDependencies":{"a":"1","b":"1"}});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":root,"node_modules/a":{"version":"1.0.0"},
        "node_modules/b":{"version":"1.0.0","optional":true},
        "node_modules/c":{"version":"1.0.0","peer":true},
        "node_modules/d":{"version":"1.0.0","dev":true}
    }});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    let tree = Arborist::new(dir).load_virtual().unwrap();
    for (selector, expected) in [
        (".prod", "abc"),
        (".dev", "abd"),
        (".optional", "b"),
        (".peer", "c"),
        (":extraneous", ""),
    ] {
        let hits = tree.query_selector_all(selector, "").unwrap();
        let names: String = hits
            .iter()
            .filter(|hit| !hit.node.location.is_empty())
            .map(|hit| hit.node.name.as_str())
            .collect();
        assert_eq!(names, expected, "{selector}");
    }
}

// npm/cli@7acc3775 node.js #loadDepType and load-virtual.js #checkRootEdges.
// Only _loadDeps checks the peer field's type. A peer string still
// invalidates stale flags when the lock declarations are compared.
#[test]
fn virtual_string_fields_use_indexed_specs_and_preserve_original_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let root = serde_json::json!({"name":"root",(field):"12"});
        let data = serde_json::json!({"lockfileVersion":3,"requires":true,"packages":{
            "":root,"node_modules/0":{"version":"1.0.0","peer":true},
            "node_modules/1":{"version":"2.0.0","optional":true}
        }});
        fs::write(dir.join("package.json"), root.to_string()).unwrap();
        fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
        let tree = Arborist::new(dir).load_virtual().unwrap();
        let node = tree.root().unwrap();
        let peer = field == "peerDependencies";
        assert_eq!(node.package[field], "12");
        assert_eq!(node.edges_out.is_empty(), peer);
        if !peer {
            assert_eq!(node.edges_out["0"].spec, "1");
            assert_eq!(node.edges_out["1"].spec, "2");
            assert!(tree.edge_valid(&node.edges_out["0"]));
        }
        assert_eq!(tree.flags_suspect(true).unwrap(), peer);
        let flags = tree.virtual_flags().unwrap();
        assert_eq!(flags["node_modules/0"].extraneous, peer);
        assert!(flags["node_modules/0"].peer);
        assert!(flags["node_modules/1"].optional);
        let original = tree.loaded_lock_snapshot().unwrap();
        assert_eq!(original.packages[""][field], "12");
    }
}

// npm/cli@7acc3775 load-virtual.js #checkRootEdges. npm 11.21.3 checks
// only the lock root here, in peer-before-production order.
#[test]
fn virtual_shadowing_diagnostics_follow_the_locked_string_indices() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let arb = Arborist::new(dir);
    fs::write(dir.join("package.json"), "{}").unwrap();
    for (root, property) in [
        (json!({"dependencies":"1","optionalDependencies":"2"}), "0"),
        (
            json!({"dependencies":"1","optionalDependencies":{"length":"*"}}),
            "length",
        ),
        (
            json!({
                "peerDependencies":"12","peerDependenciesMeta":{"1":{"optional":true}},
                "dependencies":"1","optionalDependencies":"2"
            }),
            "1",
        ),
    ] {
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{"":root}});
        fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
        let error = arb.load_virtual().unwrap_err();
        assert_eq!(error.code, "EINVALIDPACKAGEDATA");
        assert_eq!(
            error.message,
            format!("Cannot delete property '{property}' of [object String]")
        );
    }
    let bad = json!({"peerDependenciesMeta":{"peer":null}});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{"":bad}});
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    let error = arb.load_virtual().unwrap_err();
    assert_eq!(
        error.message,
        "Cannot read properties of null (reading 'optional')"
    );
    let valid = json!({"dependencies":"1","optionalDependencies":{"1":"*","01":"*"}});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{"":valid}});
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    arb.load_virtual().unwrap();
}

// npm/cli@7acc3775 load-virtual.js #loadFromShrinkwrap and dep-valid.js
// compare file requests in the same way for both supplied-root branches.
fn assert_supplied_file_request(lock: &Shrinkwrap, owner: &str, valid: bool) {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let data = json!({"lockfileVersion":3,"requires":true,"packages":lock.packages});
    fs::write(tmp.path().join("package-lock.json"), data.to_string()).unwrap();
    for supplied in [false, true] {
        let initial = json!({"lockfileVersion":3,"packages":{"":lock.packages[""]}});
        let source = Shrinkwrap::from_json(initial).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(source, None).unwrap();
        let metadata = supplied.then(|| lock.clone());
        arb.load_virtual_into(&mut tree, metadata).unwrap();
        let request = &tree.inventory.get(owner).unwrap().edges_out["lib"];
        assert_eq!(tree.edge_valid(request), valid, "{supplied}: {request:?}");
        assert_eq!(tree.edge_error(request), (!valid).then_some("INVALID"));
    }
}

// npm/cli@7acc3775 lib/dep-valid.js linkValid and tarballValid, with
// the project and requesting sibling in separate temporary directories.
// Resolving an inventory identity conveys no permission to open it.
#[test]
fn inspected_sibling_requests_compare_paths_without_reading_the_sibling() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("app");
    let sibling = tmp.path().join("sibling");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&sibling).unwrap();
    let foreign = json!({"name":"lib","version":"9.0.0"});
    fs::write(sibling.join("package.json"), foreign.to_string()).unwrap();
    let arb = Arborist::new(&dir);
    let parent = tmp.path().to_string_lossy().replace('\\', "/");
    let link = format!("file:{parent}/sibling");
    let other = format!("file:{parent}-copy/sibling");
    let archive = format!("file:{parent}/app/../archives/lib.tgz");
    let wrong = format!("file:{parent}/other/archives/lib.tgz");
    for owner in ["", "../owner"] {
        for (spec, linked, valid) in [
            (link.as_str(), true, true),
            (other.as_str(), true, false),
            (archive.as_str(), false, true),
            (wrong.as_str(), false, false),
            ("file:../sibling", true, true),
            ("file:./lib/../../sibling", true, true),
            ("file:../other", true, false),
            ("file:../../sibling", true, false),
            ("file:../archives/lib.tgz", false, true),
            ("file:../archives/other.tgz", false, false),
        ] {
            let slot = if owner.is_empty() {
                "node_modules/lib"
            } else {
                "../owner/node_modules/lib"
            };
            let mut packages = json!({
                "":{"name":"root","dependencies":{"owner":"file:../owner"}}
            });
            packages[owner] = json!({
                "name":"owner","version":"1.0.0","dependencies":{"lib":spec}
            });
            if !owner.is_empty() {
                packages["node_modules/owner"] = json!({"link":true,"resolved":owner});
            }
            if linked {
                packages["../sibling"] = json!({"name":"lib","version":"1.0.0"});
                packages[slot] = json!({"link":true,"resolved":"../sibling"});
            } else {
                packages[slot] = json!({
                    "version":"1.0.0","resolved":"file:../archives/lib.tgz"
                });
            }
            let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
            if owner.is_empty() && spec == "file:../sibling" {
                fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
                let error = arb.load_virtual_for_install().unwrap_err();
                assert_eq!(error.code, "EINVALIDLOCATION");
            }
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = arb
                .load_inspection_tree(lock, Some(packages[""].clone()))
                .unwrap();
            let node = tree.inventory.get(owner).unwrap();
            let edge = &node.edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), valid, "{owner} {spec}");
            if linked {
                assert_eq!(tree.link(slot).unwrap().version(), "1.0.0");
            }
        }
    }
}

// npm/cli@7acc3775 dep-valid.js linkValid and tarballValid compare
// absolute identities. No file or directory exists at the target here.
#[test]
fn virtual_absolute_requests_use_the_loading_project_as_origin() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("app");
    let base = project.to_string_lossy().replace('\\', "/");
    let arb = Arborist::new(&project);
    for linked in [false, true] {
        let path = if linked { "lib" } else { "files/lib.tgz" };
        let absolute = format!("file:{base}/{path}");
        let url = format!("file:///{}/{path}", base.trim_start_matches('/'));
        let relative = format!("file:{path}");
        for (spec, resolved, valid) in [
            (absolute.clone(), relative.clone(), true),
            (url, relative.clone(), true),
            (format!("file:/./{path}"), relative.clone(), true),
            (format!("file://./{path}"), relative.clone(), true),
            (format!("file:///./{path}"), relative.clone(), true),
            #[cfg(unix)]
            (format!("file:////./{path}"), relative.clone(), false),
            (format!("file:{base}/other/{path}"), relative.clone(), false),
            (format!("file:{base}-copy/{path}"), relative.clone(), false),
            (relative, absolute, true),
        ] {
            let mut packages = json!({"":{"name":"root","dependencies":{"lib":spec}}});
            if linked {
                packages[path] = json!({"name":"lib","version":"1.0.0"});
                packages["node_modules/lib"] = json!({"link":true,"resolved":path});
            } else {
                packages["node_modules/lib"] = json!({"version":"1.0.0","resolved":resolved});
            }
            let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = arb.load_inspection_tree(lock, None).unwrap();
            let edge = &tree.root().unwrap().edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), valid, "{spec} {linked}");
        }
    }
    assert!(!project.exists());
}

// npm/cli@7acc3775 lib/arborist/load-virtual.js #assignBundles. A packages
// table can appear under a header predating v2. npm 11.21.3 walks physical
// records in insertion order and appends to a pre-existing bundle list.
#[test]
fn legacy_header_on_a_packages_table_infers_only_direct_active_bundle_roots() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"root","dependencies":{"host":"1"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let file = root.join("package-lock.json");
    let slot = "node_modules/host";
    for header in [None, Some(1), Some(2), Some(3)] {
        for legacy_peers in [false, true] {
            let mut data = json!({"requires":true,"packages":{
                "":manifest,
                "node_modules/host":{
                    "version":"1.0.0",
                    "dependencies":{"Foo":"1"},
                    "optionalDependencies":{"bar":"2"},
                    "peerDependencies":{"plugin":"1"},
                    "peerDependenciesMeta":{"plugin":{"optional":true}},
                    "devDependencies":{"unused":"1"},
                    "bundleDependencies":["foo"]
                },
                "node_modules/host/node_modules/bar":{
                    "version":"2.0.0","inBundle":true,"dependencies":{"inner":"1"}
                },
                "node_modules/host/node_modules/bar/node_modules/inner":{
                    "version":"1.0.0","inBundle":true
                },
                "node_modules/host/node_modules/unused":{"version":"1.0.0","inBundle":true},
                "node_modules/host/node_modules/plugin":{"version":"1.0.0","inBundle":true},
                "node_modules/host/node_modules/extra":{"version":"1.0.0","inBundle":true},
                "node_modules/host/node_modules/foo":{"version":"1.0.0","inBundle":true}
            }});
            if let Some(version) = header {
                data["lockfileVersion"] = json!(version);
            }
            fs::write(&file, data.to_string()).unwrap();
            let arb = Arborist::new(root).with_legacy_peer_deps(legacy_peers);
            let lock = Shrinkwrap::load_for_inspection(root).unwrap();
            assert_eq!(lock.packages[slot]["bundleDependencies"], json!(["foo"]));
            let inspected = arb
                .load_inspection_tree(lock, Some(manifest.clone()))
                .unwrap();
            let expected = match (header, legacy_peers) {
                (Some(2..), _) => json!(["foo"]),
                (_, true) => json!(["foo", "bar", "foo"]),
                (_, false) => json!(["foo", "bar", "plugin", "foo"]),
            };
            for tree in [inspected, arb.load_virtual().unwrap()] {
                let host = tree.inventory.get(slot).unwrap();
                assert_eq!(host.package["bundleDependencies"], expected, "{header:?}");
                let nested = "node_modules/host/node_modules/bar";
                let bar = tree.inventory.get(nested).unwrap();
                assert!(bar.package.get("bundleDependencies").is_none());
            }
            assert_eq!(fs::read_to_string(&file).unwrap(), data.to_string());
            if header.is_none() {
                assert!(Shrinkwrap::load(root).is_err());
            }
        }
    }
}

// #resolveLinks updates the target after taking the first Link.package
// snapshot. The subsequent bundle pass must inspect the live target edges.
#[test]
fn legacy_record_bundles_follow_refreshed_edges_and_link_snapshots() {
    use serde_json::json;

    for live in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let manifest = json!({"name":"root","dependencies":{"host":"file:lib"}});
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        if live {
            fs::create_dir(root.join("lib")).unwrap();
            let current = json!({"name":"host","version":"1.0.0","dependencies":{"bar":"2"}});
            fs::write(root.join("lib/package.json"), current.to_string()).unwrap();
        }
        let data = json!({"lockfileVersion":1,"requires":true,"packages":{
            "":manifest,
            "lib":{"name":"host","version":"1.0.0","dependencies":{"foo":"1"}},
            "node_modules/host":{"link":true,"resolved":"lib"},
            "lib/node_modules/bar":{"version":"2.0.0","inBundle":true},
            "lib/node_modules/foo":{"version":"1.0.0","inBundle":true}
        }});
        fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        let tree = Arborist::new(root).load_virtual().unwrap();
        let target = &tree.inventory.get("lib").unwrap().package;
        let link = &tree.inventory.get("node_modules/host").unwrap().package;
        let expected = if live { "bar" } else { "foo" };
        assert_eq!(target["bundleDependencies"], json!([expected]));
        if live {
            assert!(link.get("bundleDependencies").is_none());
        } else {
            assert_eq!(link["bundleDependencies"], json!(["foo"]));
        }
    }
}

// npm/cli@7acc3775 lib/shrinkwrap.js #fixDependencies and load-virtual.js
// #assignBundles. The root's live dev/peer declarations are not present
// in a v1 requires table. The original header controls the bundle pass.
#[test]
fn migrated_root_bundles_follow_live_declarations_and_the_original_header() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for header in [None, Some(1), Some(2), Some(3)] {
        let mut input = json!({"requires":true,"dependencies":{
            "foo":{"version":"1.0.0","bundled":true},
            "host":{"version":"1.0.0","requires":{"child":"1"},"dependencies":{
                "child":{"version":"1.0.0","bundled":true}
            }}
        }});
        if let Some(version) = header {
            input["lockfileVersion"] = json!(version);
        }
        fs::write(root.join("package-lock.json"), input.to_string()).unwrap();
        let infer = header.is_none_or(|v| v < 2);
        for (field, name, declared) in [
            ("dependencies", "foo", true),
            ("dependencies", "Foo", false),
            ("peerDependencies", "foo", false),
            ("devDependencies", "foo", false),
            ("dependencies", "other", false),
        ] {
            let mut pkg = json!({"name":"root",(field):{(name):"1"}});
            if declared {
                pkg["bundleDependencies"] = json!(["foo"]);
            }
            fs::write(root.join("package.json"), pkg.to_string()).unwrap();
            let arb = Arborist::new(root);
            let lock = Shrinkwrap::load_for_inspection(root).unwrap();
            let tree = arb.load_inspection_tree(lock, Some(pkg)).unwrap();
            let owner = &tree.root().unwrap().package;
            let expected = match (declared, infer && name != "other") {
                (true, true) => json!(["foo", "foo"]),
                (false, false) => json!(null),
                _ => json!(["foo"]),
            };
            assert_eq!(owner["bundleDependencies"], expected, "{header:?} {field}");
            let host = tree.inventory.get("node_modules/host").unwrap();
            if infer {
                assert_eq!(host.package["bundleDependencies"], json!(["child"]));
            } else {
                assert!(host.package.get("bundleDependencies").is_none());
            }
        }
    }
}

// npm/cli 7acc3775 load-virtual.js #checkRootEdges. npm 11.21.3 can
// delete an array index but not its non-configurable length, even
// when the lock contains no requests and the live manifest is empty.
#[test]
fn virtual_array_shadowing_rejects_length_but_not_numeric_slots() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let arb = Arborist::new(dir);
    fs::write(dir.join("package.json"), "{}").unwrap();
    for list in [json!([]), json!(["1"])] {
        for name in ["0", "length"] {
            for root in [
                json!({"dependencies":list,"optionalDependencies":{(name):"1"}}),
                json!({
                    "peerDependencies":list,"peerDependenciesMeta":{(name):{"optional":true}}
                }),
            ] {
                let data = json!({"lockfileVersion":3,"requires":true,"packages":{"":root}});
                fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
                let result = arb.load_virtual();
                if name == "length" {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "EINVALIDPACKAGEDATA");
                    assert_eq!(
                        error.message,
                        "Cannot delete property 'length' of [object Array]"
                    );
                } else {
                    result.unwrap();
                }
            }
        }
    }
}
