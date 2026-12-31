//! Ports from npm/cli workspaces/arborist/test/arborist/load-actual.js.
use modpkg_arborist::{Arborist, EdgeType};
use serde_json::{json, Value};
use std::{fs, path::Path};
use tempfile::tempdir;

fn package(root: &Path, path: &str, data: Value) {
    let dir = root.join(path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), data.to_string()).unwrap();
}

fn hidden(root: &Path, packages: Value) {
    let path = root.join("node_modules/.package-lock.json");
    fs::write(
        &path,
        json!({"name":"root","requires":true,"lockfileVersion":3,"packages":packages}).to_string(),
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(10))
        .unwrap();
}

#[test]
fn nested_edges_resolve_without_errors() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        "",
        json!({"name":"a","version":"1.0.0","dependencies":{"b":"1.0.0"}}),
    );
    package(
        root,
        "node_modules/b",
        json!({"name":"b","version":"1.0.0","dependencies":{"c":"1.0.0"}}),
    );
    package(
        root,
        "node_modules/c",
        json!({"name":"c","version":"1.0.0"}),
    );
    let tree = Arborist::new(root).load_actual().unwrap();
    assert_eq!(tree.inventory.iter().len(), 3);
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            assert_eq!(tree.edge_error(edge), None);
        }
    }
}

#[test]
fn hidden_cache_and_force_actual() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"root","dependencies":{"a":"1"}}));
    package(
        root,
        "node_modules/a",
        json!({"name":"a","version":"1.0.0"}),
    );
    hidden(
        root,
        json!({"node_modules/a":{"version":"1.0.0","resolved":"https://registry.npmjs.org/a/-/a-1.0.0.tgz"}}),
    );
    let arb = Arborist::new(root);
    let cached = arb.load_actual().unwrap();
    let actual = arb.load_actual_force().unwrap();
    let path = "node_modules/a";
    assert_eq!(
        cached.inventory.get(path).unwrap().package["resolved"],
        "https://registry.npmjs.org/a/-/a-1.0.0.tgz"
    );
    assert!(actual
        .inventory
        .get(path)
        .unwrap()
        .package
        .get("resolved")
        .is_none());
    assert_eq!(
        cached.root().unwrap().edges_out,
        actual.root().unwrap().edges_out
    );
}

#[test]
fn root_below_store_keeps_dev_dependencies() {
    let tmp = tempdir().unwrap();
    let path = "node_modules/.store/root@1.0.0/node_modules/root";
    package(
        tmp.path(),
        path,
        json!({"name":"root","version":"1.0.0","devDependencies":{"a-dev-dep":"^1.0.0"}}),
    );
    let tree = Arborist::new(tmp.path().join(path)).load_actual().unwrap();
    let root = tree.root().unwrap();
    assert!(!root.is_in_store());
    assert_eq!(root.edges_out["a-dev-dep"].kind, EdgeType::Dev);
}

#[test]
fn workspace_keeps_root_override_context() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        "",
        json!({"name":"root","version":"1.0.0","dependencies":{"foo":"1.0.0"},"overrides":{"bar":"2.0.0"},"workspaces":["./foo"]}),
    );
    package(
        root,
        "foo",
        json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"1.0.0"}}),
    );
    let arb = Arborist::new(root);
    let tree = arb.load_actual().unwrap();
    let foo = &tree.root().unwrap().edges_out["foo"];
    assert!(foo.workspace());
    assert_eq!(foo.spec, "file:foo");
    assert_eq!(tree.root().unwrap().package["overrides"]["bar"], "2.0.0");
    // Undeclared workspaces synthesized by the linked strategy must
    // propagate root overrides just like real workspace links.
    package(
        root,
        "",
        json!({"name":"root","overrides":{"bar":"2.0.0"},"workspaces":["./foo"]}),
    );
    let mut tree = arb.load_actual().unwrap();
    tree.synthesize_workspace_links().unwrap();
    let bar = &tree.inventory.get("foo").unwrap().edges_out["bar"];
    assert_eq!(bar.spec, "2.0.0");
    assert_eq!(bar.raw_spec, "1.0.0");
}

// npm/cli 7acc3775 lib/arborist/load-actual.js #linkActualWorkspaces.
// npm 11.21.3 loadActual({ installStrategy: 'linked' }) synthesizes
// inner only when outer itself isn't a loaded physical top.
#[test]
fn linked_workspace_synthesis_only_indexes_root_fs_children() {
    for nested in [false, true] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let workspaces = if nested {
            json!(["outer", "outer/inner", "sibling"])
        } else {
            json!(["outer/inner", "sibling"])
        };
        package(root, "", json!({"name":"root","workspaces":workspaces}));
        package(root, "outer", json!({"name":"outer","version":"1.0.0"}));
        package(
            root,
            "outer/inner",
            json!({"name":"inner","version":"1.0.0"}),
        );
        package(root, "sibling", json!({"name":"sibling","version":"1.0.0"}));
        let mut tree = Arborist::new(root).load_actual().unwrap();
        tree.synthesize_workspace_links().unwrap();
        let edges = &tree.root().unwrap().edges_out;
        assert_eq!(edges["inner"].to.is_none(), nested);
        assert_eq!(edges["sibling"].to.as_deref(), Some("node_modules/sibling"));
        if nested {
            assert_eq!(edges["outer"].to.as_deref(), Some("node_modules/outer"));
        }
        assert!(tree.inventory.get("outer/inner").is_some());
    }
}

// npm/cli 7acc3775 load-actual.js #linkActualWorkspaces, confirmed
// with npm 11.21.3. Array indices are explicit dependency names. Only
// the undeclared numeric-looking workspace can receive a virtual link.
#[test]
fn declared_numeric_workspaces_still_require_installed_links() {
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(
            root,
            "",
            json!({"name":"root","workspaces":["ws/*"],(field):["1"]}),
        );
        package(root, "ws/w", json!({"name":"0","version":"1.0.0"}));
        package(root, "ws/high", json!({"name":"01","version":"1.0.0"}));
        let mut tree = Arborist::new(root).load_actual().unwrap();
        tree.synthesize_workspace_links().unwrap();
        let edges = &tree.root().unwrap().edges_out;
        assert_eq!(edges["0"].kind, EdgeType::Workspace);
        assert!(edges["0"].to.is_none(), "{field}");
        assert!(tree.inventory.get("node_modules/0").is_none());
        assert_eq!(edges["01"].to.as_deref(), Some("node_modules/01"));
    }
}

#[cfg(unix)]
mod store {
    use super::*;
    use modpkg_arborist::{Shrinkwrap, Tree};
    use std::os::unix::fs::symlink;

    fn location(name: &str) -> String {
        let version = if name == "leaf" { "2.0.0" } else { "1.0.0" };
        format!("node_modules/.store/{name}@{version}/node_modules/{name}")
    }
    fn link(root: &Path, path: &str, name: &str) {
        let dest = root.join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        symlink(root.join(location(name)), dest).unwrap();
    }
    fn store(root: &Path, name: &str, deps: Value) {
        let version = if name == "leaf" { "2.0.0" } else { "1.0.0" };
        let target = location(name);
        package(
            root,
            &target,
            json!({"name":name,"version":version,"dependencies":deps}),
        );
        let parent = target.rsplit_once('/').unwrap().0;
        for key in deps.as_object().unwrap().keys() {
            link(root, &format!("{parent}/{key}"), key);
        }
    }

    fn assert_overridden(tree: &Tree) {
        let b = tree.inventory.get(&location("b")).unwrap();
        let edge = &b.edges_out["leaf"];
        assert_eq!(tree.edge_error(edge), None);
        assert!(edge.override_key.is_some());
        assert_eq!(edge.spec, "2.0.0");
        assert_eq!(edge.raw_spec, "^1.0.0");
        let leaf = tree.inventory.get(edge.to.as_ref().unwrap()).unwrap();
        assert_eq!(leaf.target.as_ref(), Some(&location("leaf")));
        assert_eq!(
            tree.inventory
                .get(leaf.target.as_ref().unwrap())
                .unwrap()
                .version
                .as_deref(),
            Some("2.0.0")
        );
    }

    #[test]
    fn transitive_override_across_store_links() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(
            root,
            "",
            json!({"name":"root","version":"1.0.0","dependencies":{"a":"1.0.0"},"overrides":{"leaf":"2.0.0"}}),
        );
        link(root, "node_modules/a", "a");
        store(root, "a", json!({"b":"1.0.0","c":"1.0.0"}));
        store(root, "b", json!({"leaf":"^1.0.0","shared":"1.0.0"}));
        store(root, "c", json!({"d":"1.0.0","shared":"1.0.0"}));
        store(root, "d", json!({"shared":"1.0.0"}));
        store(root, "leaf", json!({}));
        store(root, "shared", json!({}));
        let tree = Arborist::new(root).load_actual().unwrap();
        assert_overridden(&tree);
        for (_, node) in tree.inventory.iter() {
            for edge in node.edges_out.values() {
                assert!(tree.edge_valid(edge), "{edge:?}");
            }
        }
    }

    #[test]
    fn transitive_override_across_file_link_and_hidden_cache() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let manifest = json!({"name":"root","version":"1.0.0","dependencies":{"a":"file:./pkgs/a"},"overrides":{"leaf":"2.0.0"}});
        package(root, "", manifest.clone());
        package(
            root,
            "pkgs/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"b":"1.0.0"}}),
        );
        store(root, "b", json!({"leaf":"^1.0.0"}));
        store(root, "leaf", json!({}));
        symlink("../pkgs/a", root.join("node_modules/a")).unwrap();
        link(root, "pkgs/a/node_modules/b", "b");
        let mut packages = json!({"":manifest,"node_modules/a":{"resolved":"pkgs/a","link":true},
 "pkgs/a":{"version":"1.0.0","dependencies":{"b":"1.0.0"}},
 "pkgs/a/node_modules/b":{"resolved":location("b"),"link":true},
 "node_modules/.store/b@1.0.0":{},
 (location("b")):{"version":"1.0.0","dependencies":{"leaf":"^1.0.0"}},
 "node_modules/.store/b@1.0.0/node_modules/leaf":{"resolved":location("leaf"),"link":true},
 "node_modules/.store/leaf@2.0.0":{},
 (location("leaf")):{"version":"2.0.0","integrity":"sha512-YWJj"}});
        hidden(root, packages.clone());
        let tree = Arborist::new(root).load_actual().unwrap();
        assert_overridden(&tree);
        assert_eq!(
            tree.inventory.get(&location("leaf")).unwrap().package["integrity"],
            "sha512-YWJj"
        );
        packages["node_modules/.store/missing@1.0.0"] = json!({});
        hidden(root, packages);
        assert_eq!(
            Shrinkwrap::load_hidden(root, &tree).unwrap_err().code,
            "ESTALE"
        );
    }

    // npm/cli 7acc3775 load-actual.js, installed transitive optional dep in a workspace store.
    #[test]
    fn workspace_store_loads_installed_optional_sibling() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(root, "", json!({"name":"root","workspaces":["packages/*"]}));
        package(
            root,
            "packages/app",
            json!({"name":"app","version":"1.0.0","dependencies":{"dep":"1"}}),
        );
        let app = root.join("packages/app");
        link(&app, "node_modules/dep", "dep");
        package(
            &app,
            &location("dep"),
            json!({"name":"dep","version":"1.0.0","optionalDependencies":{"opt":"1"}}),
        );
        let opt = "node_modules/.store/dep@1.0.0/node_modules/opt";
        package(&app, opt, json!({"name":"opt","version":"1.0.0"}));

        let tree = Arborist::new(root).load_actual_force().unwrap();
        let dep_path = format!("packages/app/{}", location("dep"));
        let dep = tree.inventory.get(&dep_path).unwrap();
        assert!(dep.is_in_store());
        let edge = &dep.edges_out["opt"];
        let expected = format!("packages/app/{opt}");
        assert_eq!(edge.to.as_deref(), Some(expected.as_str()));
        assert_eq!(tree.edge_error(edge), None);
    }

    #[test]
    fn store_ignores_dev_and_loads_optional_sibling() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(
            root,
            "",
            json!({"name":"root","version":"1.0.0","dependencies":{"dep":"1.0.0"}}),
        );
        link(root, "node_modules/dep", "dep");
        package(
            root,
            &location("dep"),
            json!({"name":"dep","version":"1.0.0","devDependencies":{"a-dev-dep":"^1.0.0"},"optionalDependencies":{"opt":"^1.0.0"}}),
        );
        package(
            root,
            "node_modules/.store/dep@1.0.0/node_modules/opt",
            json!({"name":"opt","version":"1.0.0"}),
        );
        let tree = Arborist::new(root).load_actual().unwrap();
        let dep = tree.inventory.get(&location("dep")).unwrap();
        assert!(dep.is_in_store());
        assert!(!dep.edges_out.contains_key("a-dev-dep"));
        let opt = &dep.edges_out["opt"];
        assert_eq!(tree.edge_error(opt), None);
        assert_eq!(
            tree.inventory.get(opt.to.as_ref().unwrap()).unwrap().name,
            "opt"
        );
    }

    // npm/cli 7acc3775 lib/arborist/load-actual.js #findMissingEdges.
    // A direct child shadows the store sibling even for optional edges.
    #[test]
    fn store_sibling_is_loaded_only_without_a_direct_child() {
        // #findMissingEdges checks the resolved child's parent even
        // when its spelling or version differs from the request.
        for (name, installed) in [
            ("leaf", "leaf"),
            ("@scope/leaf", "@scope/leaf"),
            ("leaf", "LEAF"),
            ("@scope/leaf", "@SCOPE/Leaf"),
        ] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            package(root, "", json!({"name":"root","dependencies":{"dep":"1"}}));
            link(root, "node_modules/dep", "dep");
            let owner = location("dep");
            package(
                root,
                &owner,
                json!({"name":"dep","version":"1.0.0","optionalDependencies":{(name):"1"}}),
            );
            let sibling = format!("{}/{name}", owner.rsplit_once('/').unwrap().0);
            package(root, &sibling, json!({"name":name,"version":"1.0.0"}));
            let arb = Arborist::new(root);
            let tree = arb.load_actual().unwrap();
            assert!(tree.inventory.get(&sibling).is_some());
            let local = format!("{owner}/node_modules/{installed}");
            package(root, &local, json!({"name":name,"version":"2.0.0"}));
            let tree = arb.load_actual().unwrap();
            let edge = &tree.inventory.get(&owner).unwrap().edges_out[name];
            assert_eq!(edge.to.as_deref(), Some(local.as_str()));
            assert!(tree.inventory.get(&sibling).is_none());
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-actual.js #findMissingEdges
    // inserts a dummy parent for the store slot before resolving edges.
    #[test]
    fn structural_store_parent_precedes_a_hoisted_provider() {
        for slot in [
            "node_modules/.store/@scope/dep@1",
            "node_modules/.pnpm/dep@1",
        ] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            let owner = format!("{slot}/node_modules/dep");
            let child = format!("{slot}/node_modules/leaf");
            package(root, "", json!({"name":"root","dependencies":{"dep":"1"}}));
            package(
                root,
                &owner,
                json!({"name":"dep","version":"1.0.0","dependencies":{"leaf":"1"}}),
            );
            package(root, &child, json!({"name":"leaf","version":"1.0.0"}));
            package(
                root,
                "node_modules/leaf",
                json!({"name":"leaf","version":"2.0.0"}),
            );
            symlink(root.join(&owner), root.join("node_modules/dep")).unwrap();
            let tree = Arborist::new(root).load_actual().unwrap();
            let edge = &tree.inventory.get(&owner).unwrap().edges_out["leaf"];
            assert_eq!(edge.to.as_deref(), Some(child.as_str()));
            assert!(tree.edge_valid(edge));
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-actual.js #findMissingEdges.
    // A workspace-local pnpm slot wins over the project's hoisted copy.
    #[test]
    fn workspace_store_optional_sibling_precedes_hoisted_copy() {
        use modpkg_arborist::shrinkwrap::LockfileEditor;

        for key in [
            ".pnpm/dep@1",
            ".pnpm/registry.npmjs.org/dep/1.0.0",
            ".store/dep@1",
        ] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            let parent = format!("packages/app/node_modules/{key}");
            let slot = format!("{parent}/node_modules");
            let owner = format!("{slot}/dep");
            let sibling = format!("{slot}/leaf");
            package(root, "", json!({"name":"root","workspaces":["packages/*"]}));
            package(
                root,
                "packages/app",
                json!({"name":"app","version":"1.0.0","dependencies":{"dep":"1"}}),
            );
            package(
                root,
                &owner,
                json!({
                    "name":"dep","version":"1.0.0",
                    "optionalDependencies":{"leaf":"1"},"devDependencies":{"tool":"1"}
                }),
            );
            package(root, &sibling, json!({"name":"leaf","version":"1.0.0"}));
            package(
                root,
                "node_modules/leaf",
                json!({"name":"leaf","version":"2.0.0"}),
            );
            let link = root.join("packages/app/node_modules/dep");
            symlink(root.join(&owner), link).unwrap();
            let mut tree = Arborist::new(root).load_actual_force().unwrap();
            tree.synthesize_workspace_links().unwrap();
            // npm 11.21.3 attaches the link target and sibling to the
            // same dummy parent, despite the target having no edgesIn.
            assert_eq!(tree.node_depth(&owner, false), Some(1));
            assert_eq!(tree.node_depth(&sibling, false), Some(1));
            // npm/cli 7acc3775 lib/node.js fsTop stops at each child.
            assert_eq!(tree.fs_top_node(&owner).unwrap().location, owner);
            assert_eq!(tree.fs_top_node(&sibling).unwrap().location, sibling);
            let dep = tree.inventory.get(&owner).unwrap();
            assert_eq!(dep.is_in_store(), key.starts_with(".store/"));
            let edge = &dep.edges_out["leaf"];
            assert_eq!(edge.to.as_deref(), Some(sibling.as_str()));
            assert!(tree.edge_valid(edge));

            // npm/cli 7acc3775 lib/shrinkwrap.js commit / #buildLegacyLockfile.
            // Lookup parents enter packages, but never the logical v2 tree.
            let mut editor = LockfileEditor::reset(root, false).unwrap();
            for version in [2, 3] {
                editor.original_version = Some(version);
                let lock = editor.commit_actual(&tree).unwrap();
                assert_eq!(lock["packages"][&parent], json!({}));
                assert!(lock["packages"][&owner].get("devDependencies").is_none());
                assert_eq!(lock["packages"][&sibling]["optional"], true);
                if version == 2 {
                    let dep = &lock["dependencies"]["app"]["dependencies"]["dep"];
                    assert_eq!(dep["requires"]["leaf"], "1");
                    assert!(dep.get("dependencies").is_none());
                }
            }
            let editor = LockfileEditor::reset(root, true).unwrap();
            let hidden = editor.commit_actual(&tree).unwrap();
            assert!(hidden["packages"].get("").is_none());
            assert_eq!(hidden["packages"][&parent], json!({}));
            assert_eq!(hidden["packages"][&sibling]["optional"], true);
        }
    }

    // npm/cli 7acc3775 #findMissingEdges does not create a dummy
    // lookup parent for a store package with only hoisted dependencies.
    #[test]
    fn hoisted_provider_does_not_publish_a_store_lookup_parent() {
        use modpkg_arborist::shrinkwrap::LockfileEditor;

        for dir in [".pnpm", ".store"] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            let parent = format!("node_modules/{dir}/dep@1");
            let owner = format!("{parent}/node_modules/dep");
            package(root, "", json!({"name":"root","dependencies":{"dep":"1"}}));
            package(
                root,
                &owner,
                json!({
                    "name":"dep","version":"1.0.0",
                    "optionalDependencies":{"leaf":"1"},"devDependencies":{"tool":"1"}
                }),
            );
            package(
                root,
                "node_modules/leaf",
                json!({"name":"leaf","version":"1.0.0"}),
            );
            symlink(root.join(&owner), root.join("node_modules/dep")).unwrap();
            let tree = Arborist::new(root).load_actual_force().unwrap();
            assert_eq!(tree.node_depth(&owner, false), Some(0));
            assert_eq!(tree.fs_top_node(&owner).unwrap().location, "");
            let mut editor = LockfileEditor::reset(root, false).unwrap();
            for version in [2, 3] {
                editor.original_version = Some(version);
                let lock = editor.commit_actual(&tree).unwrap();
                let packages = &lock["packages"];
                assert!(packages.get(&parent).is_none());
                assert_eq!(packages[&owner]["version"], "1.0.0");
                // npm/cli 7acc3775 Shrinkwrap.metaFromNode checks isTop
                // even for a .store package with no development edges.
                assert_eq!(packages[&owner]["devDependencies"]["tool"], "1");
                assert_eq!(packages["node_modules/leaf"]["optional"], true);
            }
        }
    }

    // npm/cli 7acc3775 #loadFSNode and Node.#loadDeps. npm 11.21.3
    // loads a detached target's dev tool even if no other sibling
    // causes a lookup, and ignores it inside the linked npm store.
    #[test]
    fn display_loads_dev_edges_only_for_non_npm_store_targets() {
        for (slot, expected) in [
            ("node_modules/.pnpm/dep@1", true),
            ("node_modules/.store/dep@1", false),
            ("cache", true),
            ("vendor/cache", true),
        ] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            let slot = format!("{slot}/node_modules");
            let owner = format!("{slot}/dep");
            let tool = format!("{slot}/tool");
            package(root, "", json!({"name":"root","dependencies":{"dep":"1"}}));
            package(
                root,
                &owner,
                json!({"name":"dep","version":"1.0.0","devDependencies":{"tool":"1"}}),
            );
            package(root, &tool, json!({"name":"tool","version":"1.0.0"}));
            fs::create_dir_all(root.join("node_modules")).unwrap();
            symlink(root.join(&owner), root.join("node_modules/dep")).unwrap();
            let arb = Arborist::new(root);
            let tree = arb.load_actual_for_query().unwrap();
            let node = tree.inventory.get(&owner).unwrap();
            if expected {
                let edge = &node.edges_out["tool"];
                assert!(edge.dev());
                assert_eq!(edge.to.as_deref(), Some(tool.as_str()));
                assert!(tree.calc_dep_flags(Default::default())[tool.as_str()].dev);
            } else {
                assert!(!node.edges_out.contains_key("tool"));
                assert!(tree.inventory.get(&tool).is_none());
            }
            let diff = arb.load_actual_for_diff().unwrap();
            assert!(diff.inventory.get(&tool).is_none());
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-actual.js #loadFSNode checks
    // the real path independently of whether a package parent exists.
    #[test]
    fn physical_store_directories_skip_dev_edges_even_without_a_slot() {
        for (target, store) in [
            ("node_modules/.store/provider", true),
            ("node_modules/.store/@scope/provider", true),
            ("packages/node_modules/.store/build/dist", true),
            ("packages/notnode_modules/.store/provider", false),
        ] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            package(root, "", json!({"name":"root","dependencies":{"dep":"*"}}));
            package(
                root,
                target,
                json!({
                    "name":"dep","version":"1.0.0",
                    "devDependencies":{"tool":"1"},"dependencies":{"real":"1"}
                }),
            );
            fs::create_dir_all(root.join("node_modules")).unwrap();
            symlink(root.join(target), root.join("node_modules/dep")).unwrap();
            let tree = Arborist::new(root).load_actual().unwrap();
            let node = tree.inventory.get(target).unwrap();
            assert!(node.edges_out.contains_key("real"));
            assert_eq!(node.edges_out.contains_key("tool"), !store);
            assert_eq!(node.package["devDependencies"]["tool"], "1");
        }
    }

    // npm/cli 7acc3775 query-selector-all.js hasParent and
    // load-actual.js #loadFSNode. The link remains a direct child.
    #[test]
    fn direct_queries_distinguish_members_under_a_physical_store_root() {
        for (prefix, direct) in [
            ("node_modules/.store/project@1/node_modules/project", 1),
            ("project", 2),
            (".store/project", 2),
            ("node_modules/.store-bak/project", 2),
        ] {
            let tmp = tempdir().unwrap();
            let root = tmp.path().join(prefix);
            package(&root, "", json!({"name":"root","workspaces":["lib"]}));
            package(&root, "lib", json!({"name":"lib","version":"1.0.0"}));
            fs::create_dir_all(root.join("node_modules")).unwrap();
            symlink("../lib", root.join("node_modules/lib")).unwrap();
            let tree = Arborist::new(&root).load_actual_force().unwrap();
            for (selector, count) in [(":root > *", direct), (":root *", 2), (":link", 2)] {
                let items = tree.query_selector_all(selector, "").unwrap();
                assert_eq!(items.len(), count, "{prefix} {selector}");
                assert!(items
                    .iter()
                    .any(|item| item.node.location == "node_modules/lib"));
            }
        }
    }

    // npm/cli 7acc3775 #findMissingEdges. The shared store directory
    // comes after the package slot, before a hoisted root provider.
    #[test]
    fn display_scans_consider_the_shared_store_only_after_private_copies() {
        for store in [".pnpm", ".store"] {
            for (near, direct) in [(false, false), (true, false), (false, true), (true, true)] {
                let tmp = tempdir().unwrap();
                let root = tmp.path();
                let base = format!("node_modules/{store}");
                let slot = format!("{base}/a@1/node_modules");
                let owner = format!("{slot}/a");
                let shared = format!("{base}/node_modules/x");
                let sibling = format!("{slot}/x");
                let child = format!("{owner}/node_modules/x");
                package(root, "", json!({"name":"root","dependencies":{"a":"1"}}));
                package(
                    root,
                    &owner,
                    json!({"name":"a","version":"1.0.0","optionalDependencies":{"x":"2"}}),
                );
                symlink(root.join(&owner), root.join("node_modules/a")).unwrap();
                package(root, &shared, json!({"name":"x","version":"2.0.0"}));
                package(
                    root,
                    "node_modules/x",
                    json!({"name":"x","version":"1.0.0"}),
                );
                if near {
                    package(root, &sibling, json!({"name":"x","version":"4.0.0"}));
                }
                if direct {
                    package(root, &child, json!({"name":"x","version":"3.0.0"}));
                }
                let tree = Arborist::new(root).load_actual_force().unwrap();
                let edge = &tree.inventory.get(&owner).unwrap().edges_out["x"];
                let expected = if direct {
                    &child
                } else if near {
                    &sibling
                } else {
                    &shared
                };
                assert_eq!(edge.to.as_ref(), Some(expected));
                assert_eq!(tree.inventory.get(&shared).is_none(), near || direct);
                assert_eq!(tree.inventory.get(&sibling).is_some(), near && !direct);

                // #findMissingEdges publishes only the ancestor that
                // provided the dependency, and only to the query view.
                let dummy = if near { format!("{base}/a@1") } else { base };
                let items = tree.query_selector_all("*", "").unwrap();
                let found = items.iter().find(|item| item.node.location == dummy);
                assert_eq!(found.is_some(), !direct);
                if let Some(parent) = found {
                    assert!(!parent.flags.extraneous);
                    let links = tree.query_selector_all(":link", "").unwrap();
                    assert_eq!(links.iter().any(|item| item.node.location == dummy), near);
                    let children = tree.query_selector_all(":root > *", "").unwrap();
                    assert_eq!(children.len(), 1);
                    assert_eq!(children[0].node.location, "node_modules/a");
                }
            }
        }
    }

    // A new intermediate lookup does not grant access to other trees.
    #[test]
    fn display_workspace_lookup_checks_only_the_requested_external_link() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let external = tempdir().unwrap();
        package(root, "", json!({"name":"root","workspaces":["packages/a"]}));
        package(
            root,
            "packages/a",
            json!({"name":"a","dependencies":{"ok":"1"}}),
        );
        package(root, "packages/node_modules/ok", json!({"version":"1.0.0"}));
        symlink(external.path(), root.join("packages/node_modules/out")).unwrap();
        let arb = Arborist::new(root);
        let tree = arb.load_actual_force().unwrap();
        assert!(tree.inventory.get("packages/node_modules/ok").is_some());
        assert!(tree.inventory.get("packages/node_modules/out").is_none());
        package(
            root,
            "packages/a",
            json!({"name":"a","optionalDependencies":{"out":"1"}}),
        );
        assert_eq!(
            arb.load_actual_force().unwrap_err().code,
            "EINVALIDLOCATION"
        );
    }

    // npm/cli 7acc3775 #findMissingEdges and query-selector-all.js
    // hasParent. Dummy parents are queryable but never install targets.
    #[test]
    fn display_lookup_parents_participate_in_actual_queries_only() {
        for linked in [false, true] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            package(root, "", json!({"name":"root","workspaces":["packages/a"]}));
            package(
                root,
                "packages/a",
                json!({"name":"a","optionalDependencies":{"x":"2"}}),
            );
            package(root, "packages/node_modules/x", json!({"version":"2.0.0"}));
            if linked {
                fs::create_dir(root.join("node_modules")).unwrap();
                symlink(root.join("packages/a"), root.join("node_modules/a")).unwrap();
            }
            let tree = Arborist::new(root).load_actual_force().unwrap();
            assert!(tree.inventory.get("packages").is_none());
            let items = tree.query_selector_all(":link", "").unwrap();
            let parent = items
                .iter()
                .find(|n| n.node.location == "packages")
                .unwrap();
            assert_eq!(parent.flags.extraneous, !linked);
            assert_eq!(parent.node.package, json!({}));
            assert_eq!(items.len(), if linked { 3 } else { 2 });
            let direct = tree.query_selector_all(":root > *", "").unwrap();
            assert_eq!(direct.len(), usize::from(linked));
            let all = tree.query_selector_all(":root *", "").unwrap();
            assert_eq!(all.len(), if linked { 3 } else { 0 });
        }
    }

    #[test]
    fn reject_external_sibling() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let external = tempdir().unwrap();
        package(root, "", json!({"name":"root","dependencies":{"dep":"1"}}));
        link(root, "node_modules/dep", "dep");
        package(
            root,
            &location("dep"),
            json!({"name":"dep","version":"1.0.0","dependencies":{"escape":"1"}}),
        );
        symlink(
            external.path(),
            root.join("node_modules/.store/dep@1.0.0/node_modules/escape"),
        )
        .unwrap();
        assert_eq!(
            Arborist::new(root).load_actual().unwrap_err().code,
            "EINVALIDLOCATION"
        );
    }
}

// npm/cli 7acc3775 load-actual.js #linkActualWorkspaces and node.js
// isWorkspace. The workspace map can fall back to a directory name,
// but neither an unnamed member nor its synthesized link declares it.
#[test]
fn synthesized_link_keeps_the_members_declared_name_state() {
    for name in [None, Some(Value::Null), Some(json!("")), Some(json!("lib"))] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let mut member = json!({"version":"1.0.0"});
        if let Some(value) = name {
            member["name"] = value;
        }
        package(
            root,
            "",
            json!({"name":"root","workspaces":["packages/lib"]}),
        );
        package(root, "packages/lib", member.clone());
        let mut tree = Arborist::new(root).load_actual().unwrap();
        tree.synthesize_workspace_links().unwrap();
        // npm/cli@7acc3775 #linkActualWorkspaces creates a Link from
        // the loaded target. npm 11.21.3 preserves all three falsy names.
        let link = tree.link("node_modules/lib").unwrap();
        assert_eq!(link.package().get("name"), member.get("name"));
        assert_eq!(link.node().package.get("name"), member.get("name"));
        assert!(link.node().edges_out.is_empty());
        let edge = &tree.root().unwrap().edges_out["lib"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/lib"));
        for location in ["packages/lib", "node_modules/lib"] {
            let node = tree.inventory.get(location).unwrap();
            assert_eq!(node.manifest_name_value(), member.get("name"));
            assert_eq!(node.declared_name(), member["name"].as_str());
            assert_eq!(tree.is_workspace(node), member["name"] == "lib");
        }
    }
}

// npm/cli 7acc3775 test/arborist/load-actual.js "recalc dep flags for
// virtual load actual". An empty root and an absent hidden root record
// have the same declarations, but installed orphans remain extraneous.
#[test]
fn hidden_cache_recomputes_reachability_even_for_an_empty_project() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/abbrev";
    package(root, "", json!({"name":"root"}));
    package(root, slot, json!({"name":"abbrev","version":"1.1.1"}));
    hidden(root, json!({(slot):{"version":"1.1.1"}}));
    let arb = Arborist::new(root);
    let (tree, rejection) = arb.load_actual_with_cache_status().unwrap();
    assert!(rejection.is_none());
    let snapshot = tree.loaded_lock_snapshot().unwrap();
    assert!(snapshot.packages[slot].get("extraneous").is_none());
    assert!(tree.virtual_flags().unwrap()[slot].extraneous);

    let live = json!({"name":"root","dependencies":{"abbrev":"1"}});
    package(root, "", live);
    let (tree, rejection) = arb.load_actual_with_cache_status().unwrap();
    assert!(rejection.is_none());
    assert!(!tree.virtual_flags().unwrap()[slot].extraneous);
}

// npm/cli 7acc3775 load-actual.js and dep-valid.js lockedGitCommittish.
// npm 11.21.3 reports INVALID in both a normal filesystem scan and
// forceActual when a named branch differs from the public lock.
#[test]
fn actual_git_pins_retain_the_public_locks_named_request() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let old = json!({"name":"root","dependencies":{"example":"github:owner/repo#first"}});
    let resolved = format!("git+https://github.com/owner/repo.git#{}", "a".repeat(40));
    let lock = json!({
        "lockfileVersion":3,"packages":{
            "":old,
            "node_modules/example":{"version":"1.0.0","resolved":resolved}
        }
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    package(
        root,
        "node_modules/example",
        json!({"name":"example","version":"1.0.0"}),
    );
    let arb = Arborist::new(root);
    for branch in ["first", "second"] {
        let mut live = old.clone();
        live["dependencies"]["example"] = format!("github:owner/repo#{branch}").into();
        package(root, "", live);
        for tree in [arb.load_actual().unwrap(), arb.load_actual_force().unwrap()] {
            assert!(tree.loaded_lock_snapshot().is_none());
            let edge = &tree.root().unwrap().edges_out["example"];
            assert_eq!(tree.edge_valid(edge), branch == "first");
            let provider = tree.inventory.get("node_modules/example").unwrap();
            assert_eq!(provider.package["resolved"], resolved);
        }
    }
}

// npm/cli 7acc3775 lib/dep-valid.js lockedGitCommittish selects the
// requestor's lock row. npm 11.21.3 loadActual does so even for a legacy
// URL without a resolved commit hash.
#[test]
fn shared_git_provider_keeps_per_owner_branch_requests() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let plugin = "node_modules/plugin";
    let slot = "node_modules/example";
    let mut project = json!({
        "name":"root","dependencies":{"plugin":"1","example":"github:owner/repo#first"}
    });
    let mut consumer = json!({
        "name":"plugin","version":"1.0.0","dependencies":{"example":"github:owner/repo#second"}
    });
    let lock = json!({
        "lockfileVersion":3,"packages":{
            "":project,(plugin):consumer,
            (slot):{"version":"1.0.0","resolved":"git://github.com/owner/repo.git"}
        }
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    package(root, slot, json!({"name":"example","version":"1.0.0"}));
    let arb = Arborist::new(root);
    for branch in ["first", "second"] {
        let spec = format!("github:owner/repo#{branch}");
        project["dependencies"]["example"] = json!(spec);
        consumer["dependencies"]["example"] = json!(spec);
        package(root, "", project.clone());
        package(root, plugin, consumer.clone());
        let tree = arb.load_actual().unwrap();
        for (from, prior) in [("", "first"), (plugin, "second")] {
            let owner = tree.inventory.get(from).unwrap();
            let edge = &owner.edges_out["example"];
            assert_eq!(edge.to.as_deref(), Some(slot));
            assert_eq!(tree.edge_valid(edge), branch == prior);
        }
    }
}

// npm/cli 7acc3775 test/arborist/load-actual.js root under .store,
// extended with a workspace. Only the loaded project root is exempt.
#[test]
fn workspace_under_a_store_root_skips_its_own_dev_edges() {
    for (prefix, stored) in [
        ("node_modules/.store/project@1/node_modules/project", true),
        ("project", false),
        (".store/project", false),
        ("node_modules/.store-bak/project", false),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join(prefix);
        package(
            &root,
            "",
            json!({"name":"root","workspaces":["lib"],"devDependencies":{"rootdev":"1"}}),
        );
        package(
            &root,
            "lib",
            json!({"name":"lib","version":"1.0.0","devDependencies":{"libdev":"1"}}),
        );
        let tree = Arborist::new(&root).load_actual_force().unwrap();
        assert!(tree.root().unwrap().edges_out.contains_key("rootdev"));
        let member = tree.inventory.get("lib").unwrap();
        assert_eq!(member.package["devDependencies"]["libdev"], "1");
        assert_eq!(member.edges_out.contains_key("libdev"), !stored, "{prefix}");
    }
}

// npm/cli 7acc3775 load-actual.js #findMissingEdges. npm 11.21.3
// inspects declared optional dependencies before the root fallback.
#[test]
fn display_scans_resolve_requested_workspace_ancestor_packages() {
    for member in ["packages/a", "packages/sub/a"] {
        for direct in [false, true] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            package(root, "", json!({"name":"root","workspaces":[member]}));
            package(
                root,
                member,
                json!({"name":"a","version":"1.0.0","optionalDependencies":{"x":"2"}}),
            );
            let parent = "packages/node_modules/x";
            let child = format!("{member}/node_modules/x");
            package(
                root,
                "node_modules/x",
                json!({"name":"x","version":"1.0.0"}),
            );
            package(root, parent, json!({"name":"x","version":"2.0.0"}));
            package(root, "packages/node_modules/y", json!({"name":"y"}));
            if direct {
                package(root, &child, json!({"name":"x","version":"3.0.0"}));
            }
            let arb = Arborist::new(root);
            let (cached, _) = arb.load_actual_with_cache_status().unwrap();
            for tree in [cached, arb.load_actual_force().unwrap()] {
                let node = tree.inventory.get(member).unwrap();
                let edge = &node.edges_out["x"];
                let expected = if direct { child.as_str() } else { parent };
                assert_eq!(edge.to.as_deref(), Some(expected));
                assert_eq!(tree.edge_valid(edge), !direct);
                assert_eq!(tree.inventory.get(parent).is_none(), direct);
                assert!(tree.inventory.get("packages/node_modules/y").is_none());
            }
            let diff = arb.load_actual_for_diff().unwrap();
            assert!(diff.inventory.get(parent).is_none());
        }
    }
}

// npm/cli 7acc3775 #findMissingEdges walks the growing inventory,
// including dependencies of packages found under dummy parents.
#[test]
fn display_scan_resolves_transitive_dependencies_at_their_own_parent() {
    for parent in ["packages", "packages/sub/a"] {
        for shadowed in [false, true] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            let member = "packages/sub/a";
            let child = format!("{parent}/node_modules/child");
            package(root, "", json!({"name":"root","workspaces":[member]}));
            package(
                root,
                member,
                json!({"name":"a","optionalDependencies":{"child":"1"}}),
            );
            package(
                root,
                &child,
                json!({"name":"child","version":"1.0.0","dependencies":{"x":"2"}}),
            );
            let shared = "packages/node_modules/x";
            let private = "packages/sub/a/node_modules/x";
            package(root, shared, json!({"name":"x","version":"2.0.0"}));
            if shadowed {
                package(root, private, json!({"name":"x","version":"3.0.0"}));
            }
            let tree = Arborist::new(root).load_actual_force().unwrap();
            let edge = &tree.inventory.get(&child).unwrap().edges_out["x"];
            let local = parent == member && shadowed;
            assert_eq!(
                edge.to.as_deref(),
                Some(if local { private } else { shared })
            );
            assert_eq!(tree.inventory.get(shared).is_none(), local);
        }
    }
}

// npm/cli 7acc3775 #findMissingEdges and case-insensitive-map.js.
// A private scoped child shadows both ancestors, even when invalid.
// Unrelated requests keep searching independently past that directory.
#[test]
fn display_workspace_lookup_resolves_each_name_at_its_nearest_ancestor() {
    for (mid, own) in [(false, false), (true, false), (false, true), (true, true)] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let member = "packages/sub/a";
        package(root, "", json!({"name":"root","workspaces":[member]}));
        package(
            root,
            member,
            json!({"name":"a","optionalDependencies":{"@scope/x":"2","y":"1"}}),
        );
        let far = "packages/node_modules/@scope/x";
        let near = "packages/sub/node_modules/@scope/x";
        let child = "packages/sub/a/node_modules/@SCOPE/X";
        let other = "packages/node_modules/y";
        package(root, far, json!({"name":"@scope/x","version":"2.0.0"}));
        package(root, other, json!({"name":"y","version":"1.0.0"}));
        if mid {
            package(root, near, json!({"name":"@scope/x","version":"3.0.0"}));
        }
        if own {
            package(root, child, json!({"name":"@scope/x","version":"3.0.0"}));
        }
        let tree = Arborist::new(root).load_actual_force().unwrap();
        let node = tree.inventory.get(member).unwrap();
        let expected = if own {
            child
        } else if mid {
            near
        } else {
            far
        };
        assert_eq!(node.edges_out["@scope/x"].to.as_deref(), Some(expected));
        assert_eq!(node.edges_out["y"].to.as_deref(), Some(other));
        assert_eq!(tree.inventory.get(far).is_none(), mid || own);
        assert_eq!(tree.inventory.get(near).is_some(), mid && !own);
    }
}

// npm/cli 7acc3775 load-actual.js #loadFSNode, PackageJson.normalize.
// Bundle expansion uses the original keys, including the optional copy.
#[test]
fn actual_display_normalizes_bundles_before_optional_dedupe() {
    for (declaration, expected) in [
        (json!(true), json!(["x", "y"])),
        (json!(false), json!([])),
        (json!(["x"]), json!(["x"])),
        (json!({"x":true}), json!(["x"])),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let data = json!({
            "name":"a","version":"1.0.0",
            "dependencies":{"x":"1","y":"2"},
            "optionalDependencies":{"x":"3"},
            "bundledDependencies":declaration
        });
        package(root, "", data.clone());
        package(root, "node_modules/a", data);
        let arb = Arborist::new(root);
        let (cached, _) = arb.load_actual_with_cache_status().unwrap();
        for tree in [cached, arb.load_actual_force().unwrap()] {
            for location in ["", "node_modules/a"] {
                let node = tree.inventory.get(location).unwrap();
                assert_eq!(node.package["bundleDependencies"], expected);
                assert!(node.package.get("bundledDependencies").is_none());
                assert_eq!(node.package["dependencies"], json!({"y":"2"}));
                assert_eq!(node.edges_out["x"].kind, EdgeType::Optional);
                assert_eq!(node.edges_out["x"].spec, "3");
            }
        }
    }
}

// npm/cli 7acc3775 #loadFSNode and #loadNode use different defaults.
// npm 11.21.3 normalizes live bins while preserving locked declarations.
#[test]
fn displayed_bins_distinguish_live_manifests_from_lock_records() {
    for (raw, normalized) in [
        (json!("./foo"), json!({"a":"foo"})),
        (
            json!(["bin/one", "bin/two"]),
            json!({"one":"bin/one","two":"bin/two"}),
        ),
        (json!({"@s/name":"bin/cli"}), json!({"name":"bin/cli"})),
        (json!(42), Value::Null),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let data = json!({"name":"@s/a","version":"1.0.0","bin":raw});
        let slot = "node_modules/@s/a";
        package(root, "", data.clone());
        package(root, slot, data.clone());
        let arb = Arborist::new(root);
        let actual = arb.load_actual_force().unwrap();
        for location in ["", slot] {
            let package = &actual.inventory.get(location).unwrap().package;
            assert_eq!(package["bin"], normalized);
        }
        let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":data,(slot):data}
        }))
        .unwrap();
        let tree = arb.load_inspection_tree(lock, Some(data)).unwrap();
        assert_eq!(tree.root().unwrap().package["bin"], normalized);
        assert_eq!(tree.inventory.get(slot).unwrap().package["bin"], raw);
    }
}

// npm/cli 7acc3775 #loadFSNode vs #loadNode and node.js syncNormalize.
// npm 11.21.3 query [_id] sees an unnamed package only in the lock tree.
#[test]
fn inspection_ids_distinguish_live_names_from_virtual_folder_names() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"root","version":"1.2.3","dependencies":{"a":"1","b":"2"}});
    let unnamed = json!({"version":"1.0.0","_id":"wrong"});
    let named = json!({"name":"b","version":"2.0.0","_id":"wrong"});
    let a = "node_modules/a";
    let b = "node_modules/b";
    package(root, "", project.clone());
    package(root, a, unnamed.clone());
    package(root, b, named.clone());
    let arb = Arborist::new(root);
    let actual = arb.load_actual_force().unwrap();
    let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{"":project,(a):unnamed,(b):named}
    }))
    .unwrap();
    let frozen = arb.load_inspection_tree(lock, Some(project)).unwrap();
    for (tree, count) in [(&actual, 2), (&frozen, 3)] {
        assert_eq!(tree.root().unwrap().package["_id"], "root@1.2.3");
        assert_eq!(tree.inventory.get(b).unwrap().package["_id"], "b@2.0.0");
        assert_eq!(tree.query_selector_all("[_id]", "").unwrap().len(), count);
    }
    assert!(actual
        .inventory
        .get(a)
        .unwrap()
        .package
        .get("_id")
        .is_none());
    assert_eq!(frozen.inventory.get(a).unwrap().package["_id"], "a@1.0.0");
    let lock = frozen.loaded_lock_snapshot().unwrap();
    assert_eq!(lock.packages[a]["_id"], "wrong");
}

// npm/cli 7acc3775 #loadFSNode, #loadNode and PackageJson.normalize.
// npm 11.21.3 query [_private] sees lock metadata but no live attributes.
#[test]
fn inspection_strips_private_attributes_only_from_live_manifests() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let project = json!({
        "name":"root","version":"1.0.0","_private":"local","dependencies":{"a":"1"}
    });
    let slot = "node_modules/a";
    let dep = json!({
        "name":"a","version":"1.0.0","_id":"old","_private":"metadata",
        "_resolved":"https://example.org/a.tgz","custom":{"_private":"kept"}
    });
    package(root, "", project.clone());
    package(root, slot, dep.clone());
    let arb = Arborist::new(root);
    let actual = arb.load_actual_force().unwrap();
    let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{"":project,(slot):dep}
    }))
    .unwrap();
    let frozen = arb.load_inspection_tree(lock, Some(project)).unwrap();
    for (tree, count) in [(&actual, 0), (&frozen, 1)] {
        assert!(tree.root().unwrap().package.get("_private").is_none());
        let pkg = &tree.inventory.get(slot).unwrap().package;
        assert_eq!(pkg["_id"], "a@1.0.0");
        assert_eq!(pkg["custom"]["_private"], "kept");
        for selector in ["[_private]", "[_resolved]"] {
            assert_eq!(tree.query_selector_all(selector, "").unwrap().len(), count);
        }
    }
    // The install path still checks legacy fields against lock metadata.
    let installed = arb.load_actual().unwrap();
    let pkg = &installed.inventory.get(slot).unwrap().package;
    assert_eq!(pkg["_resolved"], dep["_resolved"]);
}

// npm/cli 7acc3775 query-selector-all.js idType vs attributeType.
// In npm 11.21.3 the install name matches #a in both trees. Only
// the virtual tree exposes the inferred name and lock URL as attributes.
#[test]
fn graph_identity_is_distinct_from_actual_manifest_attributes() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"root","dependencies":{"a":"1"}});
    let slot = "node_modules/a";
    package(root, "", project.clone());
    package(root, slot, json!({"version":"1.0.0"}));
    let data = json!({
        "lockfileVersion":3,"packages":{"":project,(slot):{
            "version":"1.0.0","resolved":"https://registry.npmjs.org/a/-/a-1.0.0.tgz"
        }}
    });
    fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
    let arb = Arborist::new(root);
    let actual = arb.load_actual_force().unwrap();
    let lock = modpkg_arborist::Shrinkwrap::from_json(data).unwrap();
    let frozen = arb.load_inspection_tree(lock, Some(project)).unwrap();
    for (tree, count) in [(&actual, 0), (&frozen, 1)] {
        assert_eq!(tree.query_selector_all("#a", "").unwrap().len(), 1);
        for selector in [r#"[name="a"]"#, "[resolved]"] {
            assert_eq!(tree.query_selector_all(selector, "").unwrap().len(), count);
        }
    }
}

// npm/cli 7acc3775 load-virtual.js #loadNode. npm 11.21.3 derives
// the root's _id from the scoped folder only in the virtual tree.
#[test]
fn unnamed_inspection_roots_fall_back_to_the_scoped_folder_before_id() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("@demo").join("app");
    let pkg = json!({"version":"1.2.3"});
    package(&root, "", pkg.clone());
    let arb = Arborist::new(&root);
    let actual = arb.load_actual_force().unwrap();
    assert!(actual.query_selector_all("[_id]", "").unwrap().is_empty());
    for live in [false, true] {
        let mut pinned = pkg.clone();
        if live {
            pinned["name"] = "stale".into();
        }
        let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":pinned}
        }))
        .unwrap();
        let tree = arb
            .load_inspection_tree(lock, live.then(|| pkg.clone()))
            .unwrap();
        let project = tree.root().unwrap();
        assert_eq!(project.package["name"], "@demo/app");
        assert_eq!(project.package["_id"], "@demo/app@1.2.3");
        assert_eq!(tree.query_selector_all("[_id]", "").unwrap().len(), 1);
    }
}

// npm/cli 7acc3775 load-virtual.js #loadNode and diff.js getAction.
// A validated hidden lock supplies the installed patch identity without
// adding a patched field to the live manifest or to a forced scan.
#[test]
fn diff_compares_patch_identity_from_the_validated_hidden_lock() {
    use modpkg_arborist::{FilteredDiff, Shrinkwrap};

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/dep";
    let project = json!({"name":"root","dependencies":{"dep":"1"}});
    let dep = json!({"name":"dep","version":"1.0.0"});
    package(root, "", project.clone());
    package(root, slot, dep.clone());
    let patch = |hash: &str| json!({"integrity":hash,"path":"fix.patch"});
    let packages = json!({(slot):{"version":"1.0.0","patched":patch("sha512-a")}});
    hidden(root, packages);
    let arb = Arborist::new(root);
    let actual = arb.load_actual().unwrap();
    let forced = arb.load_actual_force().unwrap();
    assert!(actual.loaded_lock_snapshot().is_some());
    let node = actual.inventory.get(slot).unwrap();
    assert!(node.package.get("patched").is_none());
    let same = FilteredDiff::calculate(&actual, &actual, &[], root).unwrap();
    assert!(same.changed.is_empty());
    for hash in [Some("sha512-a"), Some("sha512-b"), None] {
        let mut next = dep.clone();
        if let Some(value) = hash {
            next["patched"] = patch(value);
        }
        let data = json!({"lockfileVersion":3,"packages":{"":project,(slot):next}});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let ideal = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], root).unwrap();
        assert_eq!(!diff.changed.is_empty(), hash != Some("sha512-a"));
        let diff = FilteredDiff::calculate(&forced, &ideal, &[], root).unwrap();
        assert_eq!(!diff.changed.is_empty(), hash.is_some());
    }
}

// npm/cli 7acc3775 lib/node.js initializes Node.patched from options,
// not pkg.patched. lib/diff.js compares that state even on a fresh scan.
#[test]
fn manifest_patch_fields_do_not_create_installed_patch_state() {
    use modpkg_arborist::{FilteredDiff, Shrinkwrap};

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/dep";
    let project = json!({"name":"r","dependencies":{"dep":"1"}});
    let dep = json!({"name":"dep","version":"1.0.0"});
    let mut declared = dep.clone();
    declared["patched"] = json!({"path":"fix.patch","integrity":"sha512-a"});
    package(root, "", project.clone());
    let mut manifest = declared.clone();
    manifest["patchRemoved"] = true.into();
    package(root, slot, manifest);
    let arb = Arborist::new(root);
    let actual = arb.load_actual().unwrap();
    let node = actual.inventory.get(slot).unwrap();
    assert_eq!(node.package["patched"], declared["patched"]);
    let same = FilteredDiff::calculate(&actual, &actual, &[], root).unwrap();
    assert!(same.changed.is_empty());
    for (meta, change) in [(declared, true), (dep, false)] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":project,(slot):meta}
        }))
        .unwrap();
        let ideal = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], root).unwrap();
        assert_eq!(!diff.changed.is_empty(), change);
    }
}

// npm/cli@7acc3775 lib/arborist/load-actual.js #loadFSNode with
// useRootOverrides. Workspace discovery loads even unlinked members.
#[test]
fn unlinked_workspace_inherits_root_and_member_override_rules() {
    let global = json!({"leaf":"2.0.0"});
    let nested = json!({"member":{"leaf":"2.0.0"}});
    for overrides in [global, nested] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(
            root,
            "",
            json!({"name":"root","workspaces":["packages/*"],"overrides":overrides}),
        );
        package(
            root,
            "packages/member",
            json!({"name":"member","version":"1.0.0","dependencies":{"leaf":"1"}}),
        );
        package(
            root,
            "node_modules/leaf",
            json!({"name":"leaf","version":"2.0.0"}),
        );
        let arb = Arborist::new(root);
        for tree in [arb.load_actual().unwrap(), arb.load_actual_force().unwrap()] {
            assert!(tree.inventory.get("node_modules/member").is_none());
            let member = tree.inventory.get("packages/member").unwrap();
            let edge = &member.edges_out["leaf"];
            assert_eq!(edge.raw_spec, "1");
            assert_eq!(edge.spec, "2.0.0");
            assert!(tree.edge_valid(edge));
            let leaf = tree.inventory.get("node_modules/leaf").unwrap();
            assert!(tree.overridden(leaf));
        }
    }
}

// npm/cli@7acc3775 load-actual.js #loadFSNode and #linkActualWorkspaces.
// npm 11.21.3 matches the physical member by version first, then propagates
// the workspace edge rule through a synthesized link in linked mode.
#[test]
fn qualified_workspace_overrides_check_declared_edges_before_synthesis() {
    for (key, initial) in [("member@^1", "2.0.0"), ("member@^2", "1")] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let mut project = json!({
            "name":"root","workspaces":["packages/*"],"overrides":{(key):{"leaf":"2.0.0"}}
        });
        package(root, "", project.clone());
        package(
            root,
            "packages/member",
            json!({"name":"member","version":"1.0.0","dependencies":{"leaf":"1"}}),
        );
        package(
            root,
            "node_modules/leaf",
            json!({"name":"leaf","version":"2.0.0"}),
        );
        let arb = Arborist::new(root);
        let mut tree = arb.load_actual_force().unwrap();
        let member = tree.inventory.get("packages/member").unwrap();
        assert_eq!(member.edges_out["leaf"].spec, initial);
        tree.reload_edges().unwrap();
        let member = tree.inventory.get("packages/member").unwrap();
        assert_eq!(member.edges_out["leaf"].spec, initial);
        tree.synthesize_workspace_links().unwrap();
        tree.reload_edges().unwrap();
        let link = tree.link("node_modules/member").unwrap();
        assert_eq!(link.target().edges_out["leaf"].spec, "2.0.0");
        let request = &tree.root().unwrap().edges_out["member"];
        assert_eq!(request.raw_spec, "file:packages/member");
        assert!(tree.edge_valid(request));

        project["dependencies"] = json!({"member":"1"});
        package(root, "", project);
        let result = arb.load_actual_force();
        if key == "member@^1" {
            assert_eq!(result.unwrap_err().code, "EOVERRIDE");
        } else {
            assert!(result.is_ok());
        }
    }
}

// npm 11.21.3 keeps the workspace link but reports INVALID when an
// unqualified override replaces its release with an incompatible one.
#[test]
fn actual_workspace_override_keeps_an_invalid_link_visible() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        "",
        json!({"name":"root","workspaces":["member"],"overrides":{"member":"1.2.3"}}),
    );
    let member = json!({"name":"member","version":"1.0.0"});
    package(root, "member", member);
    let mut tree = Arborist::new(root).load_actual_force().unwrap();
    tree.synthesize_workspace_links().unwrap();
    let edge = &tree.root().unwrap().edges_out["member"];
    assert_eq!(edge.to.as_deref(), Some("node_modules/member"));
    assert_eq!(edge.spec, "1.2.3");
    assert!(!tree.edge_valid(edge));
}

// npm/cli@7acc3775 load-actual.js #linkActualWorkspaces. Both entries
// survive in the workspace map. Only the winning edge and child slots
// are case-insensitive, and the child slot is filled first-to-last.
#[test]
fn linked_workspace_spellings_reserve_the_first_eligible_slot() {
    for (declared, slot, target) in [
        (None, "node_modules/Pkg", "one"),
        (Some("Pkg"), "node_modules/pkg", "two"),
        (Some("pkg"), "node_modules/Pkg", "one"),
        (Some("PKG"), "node_modules/Pkg", "one"),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let mut pkg = json!({"name":"root","workspaces":["one","two"]});
        if let Some(name) = declared {
            pkg["dependencies"] = json!({(name):"1"});
        }
        package(root, "", pkg);
        package(root, "one", json!({"name":"Pkg","version":"1.0.0"}));
        package(root, "two", json!({"name":"pkg","version":"2.0.0"}));
        let mut tree = Arborist::new(root).load_actual_force().unwrap();
        for _ in 0..2 {
            tree.synthesize_workspace_links().unwrap();
            let edge = &tree.root().unwrap().edges_out["pkg"];
            assert_eq!(edge.raw_spec, "file:two");
            assert_eq!(edge.to.as_deref(), Some(slot));
            assert_eq!(tree.link(slot).unwrap().target().location, target);
            assert_eq!(tree.edge_valid(edge), target == "two");
            assert_eq!(tree.inventory.iter().len(), 4);
        }
    }
}

// npm/cli@7acc3775 load-actual.js loadActual resets only extraneous
// after reading a valid hidden lock, then calcDepFlags unsets flags.
#[test]
fn hidden_cache_retains_non_extraneous_flags_until_unset() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let a = "node_modules/a";
    let b = "node_modules/b";
    package(root, "", json!({"name":"root"}));
    package(root, a, json!({"name":"a","version":"1.0.0"}));
    package(root, b, json!({"name":"b","version":"1.0.0"}));
    hidden(
        root,
        json!({
            (a):{"version":"1.0.0"},
            (b):{"version":"1.0.0","optional":true}
        }),
    );
    let arb = Arborist::new(root);
    for field in ["none", "devDependencies", "dependencies"] {
        let mut manifest = json!({"name":"root"});
        if field != "none" {
            manifest[field] = json!({"a":"1","b":"1"});
        }
        package(root, "", manifest);
        let (tree, rejection) = arb.load_actual_with_cache_status().unwrap();
        assert!(rejection.is_none());
        let flags = tree.virtual_flags().unwrap();
        assert_eq!(flags[a].extraneous, field == "none");
        assert_eq!(flags[b].extraneous, field == "none");
        assert!(!flags[a].dev && !flags[a].optional && !flags[a].peer);
        assert_eq!(flags[b].optional, field == "none");
        assert_eq!(flags[b].dev_optional, field != "dependencies");
        assert!(!flags[b].dev && !flags[b].peer);
        // Install planning still starts from fresh flags.
        let fresh = tree.calc_dep_flags(modpkg_arborist::Flags::default());
        assert_eq!(fresh[a].dev, field != "dependencies");
    }
}

// npm/cli@7acc3775 load-actual.js #loadFSNode and libnpmfund readTree.
// node.package.name is independent of node.name and node.packageName.
#[test]
fn actual_manifest_name_keeps_missing_null_and_non_string_values_distinct() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"root"}));
    let cases = [
        ("node_modules/a", json!({})),
        ("node_modules/b", json!({"name":null})),
        ("node_modules/c", json!({"name":"other"})),
        ("node_modules/d", json!({"name":false})),
    ];
    for (slot, data) in &cases {
        package(root, slot, data.clone());
    }
    let tree = Arborist::new(root).load_actual_force().unwrap();
    for (slot, data) in cases {
        let node = tree.inventory.get(slot).unwrap();
        assert_eq!(node.manifest_name_value(), data.get("name"), "{slot}");
        assert_eq!(node.declared_name(), data["name"].as_str(), "{slot}");
    }
}

// npm/cli@7acc3775 load-actual.js and query-selector-all.js edgeIsType.
// A hidden lock with four unattached entries exposes different class
// predicates even though all four are extraneous.
#[test]
fn hidden_actual_query_uses_recorded_classes_and_live_reachability() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"root"}));
    let mut records = json!({});
    for (name, flag) in [
        ("a", None),
        ("b", Some("optional")),
        ("c", Some("peer")),
        ("d", Some("dev")),
    ] {
        let path = format!("node_modules/{name}");
        package(root, &path, json!({"name":name,"version":"1.0.0"}));
        let mut row = json!({"version":"1.0.0"});
        if let Some(key) = flag {
            row[key] = true.into();
        }
        records[&path] = row;
    }
    hidden(root, records);
    let arb = Arborist::new(root);
    let (tree, rejection) = arb.load_actual_with_cache_status().unwrap();
    assert!(rejection.is_none());
    for (selector, expected) in [
        (".prod", "abc"),
        (".optional", "b"),
        (".peer", "c"),
        (".dev", "d"),
        (":extraneous", "abcd"),
    ] {
        let hits = tree.query_selector_all(selector, "").unwrap();
        let names: String = hits
            .iter()
            .filter(|hit| !hit.node.location.is_empty())
            .map(|hit| hit.node.name.as_str())
            .collect();
        assert_eq!(names, expected, "{selector}");
    }
    let scanned = arb.load_actual_force().unwrap();
    let hits = scanned.query_selector_all(".dev", "").unwrap();
    assert_eq!(hits.len(), 4);
}

// npm/cli@7acc3775 lib/node.js get pkgid. A root prefers its manifest
// name, while an installed alias tests strict equality before rendering.
#[test]
fn actual_pkgid_interpolates_truthy_non_string_manifest_names() {
    for (name, rendered) in [
        (json!(true), "true"),
        (json!(42), "42"),
        (json!(["dep"]), "dep"),
        (json!(["a","b"]), "a,b"),
        (json!([]), ""),
        (json!({}), "[object Object]"),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let data = json!({"name":name,"version":"1.0.0"});
        package(root, "", data.clone());
        package(root, "node_modules/dep", data);
        let tree = Arborist::new(root).load_actual_force().unwrap();
        let dep = tree.inventory.get("node_modules/dep").unwrap();
        assert_eq!(dep.pkgid(), format!("dep@npm:{rendered}@1.0.0"));
        assert_eq!(tree.root().unwrap().pkgid(), format!("{rendered}@1.0.0"));
        assert_eq!(dep.declared_name(), None);
    }
}

// npm/cli@7acc3775 lib/node.js #loadDepType reads Object.entries.
// _loadDeps separately checks that the peer declaration is an object.
#[test]
fn inspected_strings_use_numeric_requests_without_changing_install_inputs() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"root","dependencies":"123","optionalDependencies":"4",
        "devDependencies":{"1":"5"},"peerDependencies":"6789"
    });
    package(root, "", pkg);
    package(root, "node_modules/0", json!({"name":"0","version":"4.0.0"}));
    let arb = Arborist::new(root);
    let tree = arb.load_actual_force().unwrap();
    let node = tree.root().unwrap();
    assert_eq!(node.package["dependencies"], "123");
    assert_eq!(node.package["optionalDependencies"], "4");
    let edges = &node.edges_out;
    assert!(edges.keys().eq(["2", "0", "1"]));
    assert_eq!(edges["0"].kind, EdgeType::Optional);
    assert_eq!(edges["0"].spec, "4");
    assert_eq!(edges["0"].to.as_deref(), Some("node_modules/0"));
    assert_eq!(edges["1"].kind, EdgeType::Dev);
    assert_eq!(edges["2"].kind, EdgeType::Prod);
    assert_eq!(edges["2"].spec, "3");
    let strict = Arborist::new(root).load_actual().unwrap();
    assert!(strict.root().unwrap().edges_out.keys().eq(["1"]));
}

// npm/cli@7acc3775 load-actual.js resets extraneous on every node,
// including a cached link back to the loaded project (npm 11.21.3).
#[cfg(unix)]
#[test]
fn hidden_self_link_must_be_reached_independently_of_the_root() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/root";
    fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("..", root.join(slot)).unwrap();
    let arb = Arborist::new(root);
    for declared in [false, true] {
        let mut pkg = json!({"name":"root","version":"1.0.0"});
        if declared {
            pkg["dependencies"] = json!({"root":"file:."});
        }
        package(root, "", pkg);
        hidden(root, json!({(slot):{"resolved":"","link":true}}));
        let (tree, rejection) = arb.load_actual_with_cache_status().unwrap();
        assert!(rejection.is_none());
        let flags = tree.virtual_flags().unwrap();
        assert!(!flags[""].extraneous);
        assert_eq!(flags[slot].extraneous, !declared);
        assert!(!flags[slot].dev && !flags[slot].optional && !flags[slot].peer);
        let hits = tree.query_selector_all(":extraneous", "").unwrap();
        assert_eq!(hits.len(), usize::from(!declared));
    }
}

// npm/cli@7acc3775 lib/shrinkwrap.js add and lib/dep-valid.js tarballValid.
// loadActual decorates a public-lock hit with an absolute resolution. The
// requester still uses its own directory, not the process working directory.
#[test]
fn displayed_local_tarballs_use_the_project_directory() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let arb = Arborist::new(root);
    let slot = "node_modules/lib";
    package(root, slot, json!({"name":"lib","version":"1.0.0"}));
    for (spec, accept, valid) in [
        ("file:files/lib.tgz", false, true),
        ("file:./files/lib.tgz", false, true),
        ("file:other/lib.tgz", false, false),
        ("2", true, true),
    ] {
        let mut pkg = json!({"name":"root","dependencies":{"lib":spec}});
        if accept {
            pkg["acceptDependencies"] = json!({"lib":"file:files/lib.tgz"});
        }
        package(root, "", pkg.clone());
        let meta = json!({"version":"1.0.0","resolved":"file:files/lib.tgz"});
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":pkg,"node_modules/lib":meta
        }});
        fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        let (display, _) = arb.load_actual_with_cache_status().unwrap();
        for tree in [display, arb.load_actual_for_query().unwrap()] {
            let edge = &tree.root().unwrap().edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), valid, "{spec}");
        }
    }
    assert!(!root.join("files").exists());
}

// npm/cli@7acc3775 lib/dep-valid.js linkValid and the alternate accept
// request are both evaluated against the installed link's real target.
#[cfg(unix)]
#[test]
fn displayed_link_requests_accept_absolute_paths_and_alternate_ranges() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let arb = Arborist::new(&root);
    let target = root.join("files/lib");
    package(&root, "files/lib", json!({"name":"lib","version":"1.0.0"}));
    fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink(&target, root.join("node_modules/lib")).unwrap();
    let absolute = format!("file:{}", target.display());
    let url = format!("file://{}", target.display());
    for (spec, accept, valid) in [
        (absolute.as_str(), None, true),
        (url.as_str(), None, true),
        ("file:other/lib", None, false),
        ("file:other/lib", Some("1"), true),
        ("2", Some(absolute.as_str()), true),
    ] {
        let mut pkg = json!({"name":"root","dependencies":{"lib":spec}});
        if let Some(alt) = accept {
            pkg["acceptDependencies"] = json!({"lib":alt});
        }
        package(&root, "", pkg);
        let (display, _) = arb.load_actual_with_cache_status().unwrap();
        for tree in [display, arb.load_actual_for_query().unwrap()] {
            let edge = &tree.root().unwrap().edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), valid, "{spec} {accept:?}");
        }
    }
}

// npm/cli@7acc3775 lib/shrinkwrap.js add(node), public lock decoration.
// npm 11.21.3 loadActual and forceActual both accept an absent version
// or an alternate package name, and both reject two conflicting versions.
#[test]
fn public_display_pins_check_version_conflicts_without_authorizing_installs() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let arb = Arborist::new(root);
    let manifest = json!({"name":"root","dependencies":{"lib":"latest"}});
    package(root, "", manifest.clone());
    let slot = "node_modules/lib";
    let url = "https://example.org/lib.tgz";
    for (pkg, mut pin, valid) in [
        (json!({"name":"lib"}), json!({}), true),
        (json!({"name":"lib"}), json!({"version":"1.0.0"}), true),
        (json!({"name":"lib","version":"1.0.0"}), json!({}), true),
        (
            json!({"name":"other","version":"1.0.0"}),
            json!({"version":"1.0.0"}),
            true,
        ),
        (
            json!({"name":"lib","version":"1.0.0"}),
            json!({"name":"other","version":"1.0.0"}),
            true,
        ),
        (
            json!({"name":"lib","version":"1.0.0"}),
            json!({"version":"2.0.0"}),
            false,
        ),
    ] {
        package(root, slot, pkg.clone());
        pin["resolved"] = json!(url);
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":manifest,"node_modules/lib":pin
        }});
        fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        let (display, _) = arb.load_actual_with_cache_status().unwrap();
        for tree in [display, arb.load_actual_for_query().unwrap()] {
            let node = tree.inventory.get(slot).unwrap();
            assert_eq!(node.package["resolved"] == url, valid, "{pkg} {pin}");
            assert_eq!(tree.edge_valid(&tree.root().unwrap().edges_out["lib"]), valid);
        }
        for tree in [arb.load_actual().unwrap(), arb.load_actual_force().unwrap()] {
            assert!(tree.inventory.get(slot).unwrap().package["resolved"].is_null());
        }
    }
}

// npm/cli@7acc3775 lib/shrinkwrap.js add and lib/query-selector-all.js.
// The lock URL belongs to the graph; selectors see the original field.
#[test]
fn query_keeps_declared_values_separate_from_public_lock_provenance() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let arb = Arborist::new(root);
    let project = json!({"name":"root","dependencies":{"lib":"latest"}});
    let slot = "node_modules/lib";
    let url = "https://example.org/lib.tgz";
    package(root, "", project.clone());
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":project,
        "node_modules/lib":{"version":"1.0.0","resolved":url,"integrity":"sha512-YWJj"}
    }});
    fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
    for original in [
        json!("manual"),
        json!(""),
        json!(false),
        json!(null),
        json!(true),
        json!(42),
        json!(["a"]),
        json!({"live":true}),
    ] {
        let pkg = json!({
            "name":"lib","version":"1.0.0","resolved":original,"integrity":"different"
        });
        package(root, slot, pkg);
        let tree = arb.load_actual_for_query().unwrap();
        let node = tree.inventory.get(slot).unwrap();
        assert_eq!(node.package["resolved"], url);
        let manifest = node.inspection_manifest(root, false).unwrap();
        assert_eq!(manifest["resolved"], original);
        assert_eq!(manifest["integrity"], "different");
        let matches = tree.query_selector_all("[resolved=manual]", "").unwrap();
        assert_eq!(matches.len(), usize::from(original == "manual"));
        let strict = arb.load_actual_force().unwrap();
        assert_eq!(strict.inventory.get(slot).unwrap().package["resolved"], original);
    }
}

// npm/cli@7acc3775 lib/node.js constructor and lib/shrinkwrap.js addEdge.
// npm 11.21.3 ls, ls --long, query #lib and query [resolved=custom] agree
// on the difference between the displayed graph URL and package fields.
#[test]
fn authored_fields_do_not_substitute_for_installed_resolution_and_integrity() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/lib";
    let project = json!({"name":"root","dependencies":{"lib":"^1"}});
    package(root, "", project.clone());
    let pkg = json!({"name":"lib","version":"1.0.0","resolved":"custom","integrity":"wrong"});
    package(root, slot, pkg);
    let arb = Arborist::new(root);
    let yarn = "https://registry.npmjs.org/lib/-/lib-1.0.0.tgz";
    let public = "https://example.org/lib.tgz";
    for url in [None, Some(yarn), Some(public)] {
        if url == Some(yarn) {
            let entry = r#""lib@^1":
  version "1.0.0"
  resolved "https://registry.yarnpkg.com/lib/-/lib-1.0.0.tgz"
  integrity sha512-YWJj
"#;
            fs::write(root.join("yarn.lock"), entry).unwrap();
        } else if url == Some(public) {
            let data = json!({"lockfileVersion":3,"requires":true,"packages":{
                "":project,
                "node_modules/lib":{"version":"1.0.0","resolved":public,"integrity":"sha512-YWJj"}
            }});
            fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        }
        let (display, _) = arb.load_actual_with_cache_status().unwrap();
        for tree in [display, arb.load_actual_for_query().unwrap()] {
            let node = tree.inventory.get(slot).unwrap();
            assert_eq!(node.package["resolved"].as_str(), url);
            let digest = url.map(|_| "sha512-YWJj");
            assert_eq!(node.package["integrity"].as_str(), digest);
            let manifest = node.inspection_manifest(root, false).unwrap();
            assert_eq!(manifest["resolved"], "custom");
            assert_eq!(manifest["integrity"], "wrong");
            for selector in ["[resolved=custom]", "[integrity=wrong]"] {
                assert_eq!(tree.query_selector_all(selector, "").unwrap().len(), 1);
            }
        }
    }
}

// npm/cli@7acc3775 lib/shrinkwrap.js add uses path.resolve, unlike
// lib/arborist/load-virtual.js #loadNode's consistentResolve. Neither
// operation should require the package archive to be present.
#[test]
fn actual_file_pins_normalize_the_lock_path_before_edge_validation() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let root = Path::new(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let slot = "node_modules/lib";
    let project = json!({"name":"root","dependencies":{"lib":"file:art/lib.tgz"}});
    package(root, "", project.clone());
    package(root, slot, json!({"name":"lib","version":"1.0.0"}));
    let arb = Arborist::new(root);
    for (pin, target, actual_valid, virtual_valid) in [
        ("file:art/lib.tgz", "art/lib.tgz", true, true),
        ("file:art/../lib.tgz", "lib.tgz", false, false),
        ("file:./art/./lib.tgz", "art/lib.tgz", true, true),
        #[cfg(unix)]
        ("file:/./art/lib.tgz", "/art/lib.tgz", false, true),
        #[cfg(unix)]
        ("file://./art/lib.tgz", "/art/lib.tgz", false, true),
        #[cfg(unix)]
        ("file:///./art/lib.tgz", "/art/lib.tgz", false, true),
    ] {
        let data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":project,"node_modules/lib":{"version":"1.0.0","resolved":pin}
        }});
        fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
        let (display, _) = arb.load_actual_with_cache_status().unwrap();
        let path = root.join(target).components().collect::<std::path::PathBuf>();
        let expected = format!("file:{}", path.display());
        for tree in [display, arb.load_actual_for_query().unwrap()] {
            let node = tree.inventory.get(slot).unwrap();
            assert_eq!(node.package["resolved"], expected, "{pin}");
            let edge = &tree.root().unwrap().edges_out["lib"];
            assert_eq!(tree.edge_valid(edge), actual_valid, "{pin}");
        }
        let lock = modpkg_arborist::Shrinkwrap::from_json(data).unwrap();
        let tree = arb.load_inspection_tree(lock, None).unwrap();
        let edge = &tree.root().unwrap().edges_out["lib"];
        assert_eq!(tree.edge_valid(edge), virtual_valid, "{pin}");
    }
    assert!(!root.join("art").exists());
}

// npm/cli 7acc3775 load-actual.js #findMissingEdges. npm 11.21.3
// finds a physical link target's dependencies beneath another package
// through a dummy parent, even with an incompatible root provider.
#[cfg(unix)]
#[test]
fn display_resolves_link_targets_inside_an_installed_package() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let target = "node_modules/host/packages/lib";
    let x = "node_modules/host/packages/node_modules/x";
    let y = "node_modules/host/packages/node_modules/y";
    let other = "node_modules/host/packages/node_modules/junk";
    package(
        root,
        "",
        json!({"name":"root","dependencies":{"host":"1","lib":format!("file:{target}")}}),
    );
    package(
        root,
        "node_modules/host",
        json!({"name":"host","version":"1.0.0"}),
    );
    package(
        root,
        "node_modules/x",
        json!({"name":"x","version":"2.0.0"}),
    );
    package(
        root,
        target,
        json!({"name":"lib","version":"2.0.0","optionalDependencies":{"x":"1"}}),
    );
    package(
        root,
        x,
        json!({"name":"x","version":"1.0.0","dependencies":{"y":"1"}}),
    );
    package(root, y, json!({"name":"y","version":"1.0.0"}));
    package(root, other, json!({"name":"junk","version":"1.0.0"}));
    std::os::unix::fs::symlink("host/packages/lib", root.join("node_modules/lib")).unwrap();

    std::os::unix::fs::symlink("host/packages/lib", root.join("node_modules/unused")).unwrap();

    let arb = Arborist::new(root);
    let tree = arb.load_actual_for_query().unwrap();
    let owner = tree.inventory.get(target).unwrap();
    assert_eq!(owner.edges_out["x"].to.as_deref(), Some(x));
    let child = tree.inventory.get(x).unwrap();
    assert_eq!(child.edges_out["y"].to.as_deref(), Some(y));
    assert!(tree.inventory.get(other).is_none());
    let flags = tree.calc_dep_flags(Default::default());
    assert!(flags[x].optional && flags[y].optional);
    assert!(!flags[x].extraneous && !flags[y].extraneous);
    assert!(flags["node_modules/x"].extraneous);
    let diff = arb.load_actual_for_diff().unwrap();
    assert!(diff.inventory.get(x).is_none());
    assert!(diff.inventory.get(y).is_none());
    // npm 11.21.3 loadActual + Shrinkwrap.commit emits an empty
    // lookup parent even though it never loads a package from there.
    let slot = "node_modules/host/packages";
    for lock in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
        assert_eq!(lock["packages"][slot], json!({}));
        assert_eq!(lock["packages"][y]["optional"], true);
        assert!(lock["packages"].get(other).is_none());
    }
    for version in [2, 3] {
        let lock = json!({"lockfileVersion":version,"requires":true,"packages":{}});
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let editor = modpkg_arborist::shrinkwrap::LockfileEditor::load(root).unwrap();
        let actual = editor.commit_actual(&tree).unwrap();
        assert_eq!(actual["packages"][slot], json!({}));
        assert!(actual["packages"].get(other).is_none());
        if version == 2 {
            let deps = &actual["dependencies"];
            for output in [1, 2] {
                let direct = tree.lockfile_with_version(Some(output)).unwrap();
                assert_eq!(&direct["dependencies"], deps);
            }
            // npm/cli 7acc3775 #buildLegacyLockfile checks the link,
            // so two aliases of one active target can disagree.
            assert_eq!(deps["lib"]["requires"]["x"], "1");
            assert!(deps["lib"].get("extraneous").is_none());
            assert_eq!(deps["unused"]["extraneous"], true);
            assert_eq!(deps["unused"]["requires"]["x"], "1");
            assert_eq!(deps["x"]["version"], "2.0.0");
            assert!(deps["host"].get("dependencies").is_none());
        }
    }
    let editor = modpkg_arborist::shrinkwrap::LockfileEditor::reset(root, true).unwrap();
    let hidden = editor.commit_actual(&tree).unwrap();
    assert!(hidden["packages"].get("").is_none());
    assert_eq!(hidden["packages"][slot], json!({}));
    assert_eq!(hidden["packages"][y]["optional"], true);
    assert!(hidden["packages"].get(other).is_none());
    assert!(tree.inventory.get(slot).is_none());
}

// npm/cli 7acc3775 test/edge.js "peer dep below top level, nesting
// disallowed" and load-actual.js #findMissingEdges. npm 11.21.3
// reports PEER LOCAL beneath a workspace's dummy ancestor.
#[test]
fn display_peer_local_includes_consumers_with_a_dummy_parent() {
    for field in ["peerDependencies", "dependencies"] {
        for optional in [false, true] {
            let tmp = tempdir().unwrap();
            let root = tmp.path();
            package(
                root,
                "",
                json!({"name":"root","workspaces":["packages/member"]}),
            );
            package(
                root,
                "packages/member",
                json!({"name":"member","version":"1.0.0","dependencies":{"x":"1"}}),
            );
            let consumer = "packages/node_modules/x";
            let provider = "packages/node_modules/x/node_modules/y";
            package(
                root,
                consumer,
                json!({
                    "name":"x","version":"1.0.0",(field):{"y":"1"},
                    "peerDependenciesMeta":{"y":{"optional":optional}}
                }),
            );
            package(root, provider, json!({"name":"y","version":"1.0.0"}));

            let arb = Arborist::new(root);
            let tree = arb.load_actual_for_query().unwrap();
            let node = tree.inventory.get(consumer).unwrap();
            let edge = &node.edges_out["y"];
            let peer = field == "peerDependencies";
            assert_eq!(edge.to.as_deref(), Some(provider));
            assert_eq!(tree.edge_error(edge), peer.then_some("PEER LOCAL"));
            assert_eq!(tree.edge_valid(edge), !peer);
            assert!(tree.inventory.get("packages").is_none());
        }
    }
}

// npm/cli 7acc3775 load-actual.js #linkActualWorkspaces and
// isolated-reifier.js #rootDeclaredDeps. npm 11.21.3 reserves "0" and
// "1" even when the declaration is a two-unit peer string.
#[test]
fn linked_workspace_synthesis_reserves_string_indices() {
    use modpkg_arborist::Flags;

    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let text = if field == "peerDependencies" {
            "💬"
        } else {
            "23"
        };
        package(
            root,
            "",
            json!({"name":"root","workspaces":["members/*"],(field):text}),
        );
        for name in ["0", "1", "2", "01"] {
            package(
                root,
                &format!("members/{name}"),
                json!({"name":name,"version":"1.0.0"}),
            );
        }
        let mut tree = Arborist::new(root).load_actual_for_query().unwrap();
        tree.synthesize_workspace_links().unwrap();
        let project = tree.root().unwrap();
        let omit = Flags {
            optional: true,
            dev: true,
            peer: true,
            ..Default::default()
        };
        for name in ["0", "1", "2", "01"] {
            let declared = matches!(name, "0" | "1");
            let slot = format!("node_modules/{name}");
            assert_eq!(tree.inventory.get(&slot).is_none(), declared, "{field}");
            assert_eq!(
                project.declares_isolated_dependency(name, omit),
                declared && field == "dependencies"
            );
        }
    }
}

// npm/cli 7acc3775 lib/node.js depth, canDedupe and load-actual.js
// #findMissingEdges. npm 11.21.3 loadActual sees packages as x's
// parent and as the lookup location for y's replacement.
#[test]
fn display_dedupe_counts_a_dummy_parent_and_grandparent() {
    let x = "packages/node_modules/x";
    let y = "packages/node_modules/x/node_modules/y";
    for version in ["1.0.0", "2.0.0"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(
            root,
            "",
            json!({"name":"root","workspaces":["packages/member"]}),
        );
        package(
            root,
            "packages/member",
            json!({"name":"member","version":"1.0.0","dependencies":{"x":"1","y":"1"}}),
        );
        package(
            root,
            x,
            json!({"name":"x","version":"1.0.0","dependencies":{"y":"1"}}),
        );
        package(root, y, json!({"name":"y","version":"1.0.0"}));
        package(
            root,
            "packages/node_modules/y",
            json!({"name":"y","version":version}),
        );
        package(
            root,
            "node_modules/x",
            json!({"name":"x","version":version}),
        );
        let tree = Arborist::new(root).load_actual_for_query().unwrap();
        for (slot, depth) in [(x, 1), (y, 2)] {
            assert_eq!(tree.node_depth(slot, false), Some(depth));
            assert_eq!(tree.can_dedupe(slot, false, false), version == "1.0.0");
        }
        assert!(tree.inventory.get("packages").is_none());
    }
}

// npm/cli 7acc3775 Shrinkwrap.commit drops only direct extraneous
// fsChildren. A dummy parent can protect another target in that folder
// even if only its sibling declared the dependency that created it.
#[cfg(unix)]
#[test]
fn stale_lookup_parent_retains_its_nested_targets() {
    use modpkg_arborist::shrinkwrap::LockfileEditor;

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"root"}));
    package(
        root,
        "cache/lib",
        json!({"name":"lib","version":"1.0.0","optionalDependencies":{"x":"1"}}),
    );
    package(
        root,
        "cache/other",
        json!({"name":"other","version":"1.0.0"}),
    );
    package(
        root,
        "cache/node_modules/x",
        json!({"name":"x","version":"1.0.0"}),
    );
    fs::create_dir_all(root.join("node_modules")).unwrap();
    for name in ["lib", "other"] {
        let link = root.join("node_modules").join(name);
        std::os::unix::fs::symlink(root.join("cache").join(name), link).unwrap();
    }
    let tree = Arborist::new(root).load_actual_for_query().unwrap();
    let editor = LockfileEditor::reset(root, true).unwrap();
    for table in [
        editor.commit_actual(&tree).unwrap(),
        tree.lockfile_v3().unwrap(),
        tree.hidden_lockfile().unwrap(),
    ] {
        let rows = &table["packages"];
        assert!(rows.get("cache").is_none());
        for slot in ["cache/lib", "cache/other", "cache/node_modules/x"] {
            assert_eq!(rows[slot]["extraneous"], true, "{slot}");
        }
    }
}

// npm/cli 7acc3775 load-actual.js resets only extraneous when it
// accepts a hidden lock. npm 11.21.3 Shrinkwrap.commit preserves the
// flags left by that walk, unlike a fresh forceActual scan.
#[test]
fn actual_projection_uses_the_accepted_hidden_flags() {
    use modpkg_arborist::shrinkwrap::LockfileEditor;

    let a = "node_modules/a";
    let b = "node_modules/b";
    for (field, flag) in [
        ("devDependencies", "dev"),
        ("optionalDependencies", "optional"),
        ("peerDependencies", "peer"),
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        package(root, "", json!({"name":"root",(field):{"a":"1","b":"1"}}));
        package(root, a, json!({"name":"a","version":"1.0.0"}));
        package(root, b, json!({"name":"b","version":"1.0.0"}));
        hidden(
            root,
            json!({
                (a):{"version":"1.0.0"},
                (b):{"version":"1.0.0","optional":true}
            }),
        );
        let arb = Arborist::new(root);
        let (tree, rejection) = arb.load_actual_with_cache_status().unwrap();
        assert!(rejection.is_none());
        let editor = LockfileEditor::reset(root, true).unwrap();
        let legacy = tree.lockfile_with_version(Some(2)).unwrap();
        for table in [
            editor.commit_actual(&tree).unwrap(),
            tree.hidden_lockfile().unwrap(),
            tree.lockfile_v3().unwrap(),
        ] {
            let rows = &table["packages"];
            assert_eq!(rows[a], json!({"version":"1.0.0"}));
            assert_eq!(rows[b].get("devOptional").is_some(), flag == "dev");
            assert_eq!(rows[b].get("optional").is_some(), flag == "optional");
            assert_eq!(rows[a], legacy["dependencies"]["a"]);
            assert_eq!(rows[b], legacy["dependencies"]["b"]);
        }
        let fresh = arb.load_actual_force().unwrap().lockfile_v3().unwrap();
        assert_eq!(fresh["packages"][a][flag], true);
        assert_eq!(fresh["packages"][b][flag], true);
    }
}

// npm/cli 7acc3775 lib/shrinkwrap.js commit skips #buildLegacyLockfile
// on the hidden branch. A public commit still observes the live project.
#[test]
fn accepted_cache_keeps_its_header_on_hidden_only_commit() {
    use modpkg_arborist::shrinkwrap::LockfileEditor;

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"renamed","version":"2.0.0"}));
    fs::create_dir_all(root.join("node_modules")).unwrap();
    hidden(root, json!({}));
    let (tree, rejection) = Arborist::new(root).load_actual_with_cache_status().unwrap();
    assert!(rejection.is_none());
    for cache in [true, false] {
        let editor = LockfileEditor::reset(root, cache).unwrap();
        let output = editor.commit_actual(&tree).unwrap();
        if cache {
            assert_eq!(output["name"], "root");
            assert!(output.get("version").is_none());
        } else {
            assert_eq!(output["name"], "renamed");
            assert_eq!(output["version"], "2.0.0");
        }
    }
}
