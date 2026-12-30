//! Node.canDedupe fixtures from npm/cli workspaces/arborist/test/node.js.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

// npm/cli 7acc3775 test/node.js: canDedupe also handles fsChildren properly.
#[test]
fn nested_workspace_dedupes_against_its_nearest_filesystem_parent() {
    let mut tree = graph(json!({
        "":{"workspaces":["packages/outer","packages/outer/inner"]},
        "node_modules/outer":{"link":true,"resolved":"packages/outer"},
        "node_modules/inner":{"link":true,"resolved":"packages/outer/inner"},
        "packages/outer":{"name":"outer","version":"1.0.0","dependencies":{"a":"1"}},
        "packages/outer/node_modules/a":{"version":"1.2.3"},
        "packages/outer/inner":{"name":"inner","version":"1.0.0","dependencies":{"a":"1"}},
        "packages/outer/inner/node_modules/a":{"version":"1.0.0"}
    }));
    let nested = "packages/outer/inner/node_modules/a";
    // test/node.js "canDedupe()": fsTop stops at a package boundary.
    let member = "packages/outer/inner";
    assert!(tree.is_descendant_of(member, tree.root().unwrap()));
    assert!(tree.fs_parent_of(member).is_some());
    assert_eq!(tree.fs_top_node(member).unwrap().location, "");
    assert!(tree.fs_parent_of(nested).is_none());
    assert_eq!(tree.fs_top_node(nested).unwrap().location, nested);
    assert_eq!(tree.top_node(nested, false).unwrap().location, member);
    assert!(tree.can_dedupe(nested, false, false));
    assert_eq!(tree.dedupe().unwrap(), 1);
    assert!(tree.inventory.get(nested).is_none());
    let inner = tree.inventory.get("packages/outer/inner").unwrap();
    assert_eq!(
        inner.edges_out["a"].to.as_deref(),
        Some("packages/outer/node_modules/a")
    );
    assert_eq!(tree.dedupe().unwrap(), 0);
}

// npm/cli 7acc3775 workspaces/arborist/test/node.js:2463-2481.
#[test]
fn dedupe_preserves_declared_bundle_without_an_in_bundle_flag() {
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1","bundler":"1","wrapper":"1"}},
        "node_modules/a":{"version":"1.2.3","integrity":"a123"},
        "node_modules/bundler":{
            "version":"1.0.0","bundleDependencies":["a"],"dependencies":{"a":"1"}
        },
        "node_modules/bundler/node_modules/a":{"version":"1.2.3","integrity":"a123"},
        "node_modules/wrapper":{"version":"1.0.0","dependencies":{"a":"1"}},
        "node_modules/wrapper/node_modules/a":{"version":"1.2.3","integrity":"a123"}
    }));
    let bundled = "node_modules/bundler/node_modules/a";
    let ordinary = "node_modules/wrapper/node_modules/a";
    for prefer in [false, true] {
        assert!(!tree.can_dedupe(bundled, prefer, false));
        assert!(tree.can_dedupe(ordinary, prefer, false));
    }
    assert_eq!(tree.dedupe().unwrap(), 1);
    assert!(tree.inventory.get(bundled).is_some());
    assert!(tree.inventory.get(ordinary).is_none());
}

#[test]
fn can_dedupe() {
    let tree = graph(json!({
    "":{"name":"root","version":"1.2.3","dependencies":{"bundler":"","wrapper":"","a":"1","b":"2","c":"3"}},
    "node_modules/bundler":{"version":"1.2.3","bundleDependencies":["a"],"dependencies":{"a":"1"}},
    "node_modules/bundler/node_modules/a":{"version":"1.2.3","inBundle":true,"integrity":"a123"},
    "node_modules/wrapper":{"version":"1.2.3","dependencies":{"a":"1"}},
    "node_modules/wrapper/node_modules/a":{"version":"1.2.3","integrity":"a123"},
    "node_modules/a":{"version":"1.2.3","integrity":"a123"},
    "node_modules/c":{"version":"3.4.5","dependencies":{"a":"1"}},
    "node_modules/c/node_modules/a":{"version":"1.2.3","integrity":"a123"},
    "node_modules/b":{"version":"2.3.4","dependencies":{"a":"1","c":"2","d":"3"}},
    "node_modules/b/node_modules/a":{"version":"1.9.99"},
    "node_modules/b/node_modules/e":{"version":"2.3.4","integrity":"y"},
    "node_modules/b/node_modules/c":{"version":"2.3.4","dependencies":{"a":"2"}},
    "node_modules/b/node_modules/c/node_modules/a":{"version":"2.3.99","dependencies":{"e":"2"},"integrity":"a2399"},
    "node_modules/b/node_modules/c/node_modules/a/node_modules/e":{"version":"2.0.1","integrity":"x"},
    "node_modules/b/node_modules/d":{"version":"3.4.5","dependencies":{"a":"3"}},
    "node_modules/b/node_modules/d/node_modules/a":{"version":"3.4.5"},
    "node_modules/extraneous":{"version":"1.2.3"},
    "packages/top":{"name":"top","version":"1.2.3","dependencies":{"a":"1"}},
    "packages/top/node_modules/a":{"version":"1.0.0"}
    }));
    let mut expected = vec![
        "node_modules/wrapper/node_modules/a",
        "node_modules/c/node_modules/a",
        "node_modules/b/node_modules/e",
        "node_modules/b/node_modules/c/node_modules/a/node_modules/e",
        "packages/top/node_modules/a",
    ];
    for prefer in [false, true] {
        if prefer {
            expected.push("node_modules/b/node_modules/a");
        }
        expected.sort_unstable();
        let mut actual = tree
            .inventory
            .iter()
            .filter(|(loc, _)| tree.can_dedupe(loc, prefer, false))
            .map(|(loc, _)| loc)
            .collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }
}

#[test]
fn explicit_request_accepts_compatible_older_provider() {
    let tree = graph(json!({
    "":{"name":"root","version":"1.0.0"},
    "node_modules/dup":{"version":"1.0.0","dependencies":{"dup":"*"}},
    "node_modules/dup/node_modules/dup":{"version":"2.0.0"}
    }));
    let loc = "node_modules/dup/node_modules/dup";
    assert!(!tree.can_dedupe(loc, false, false));
    assert!(tree.can_dedupe(loc, false, true));
}

#[test]
fn dedupe_workspace_copies_preserves_links_and_incompatible_versions() {
    let mut tree = graph(json!({
    "":{"workspaces":["packages/*"],"dependencies":{"a":"1"}},
    "node_modules/a":{"version":"1.1.2"},
    "node_modules/x":{"link":true,"resolved":"packages/x"},
    "node_modules/z":{"link":true,"resolved":"packages/z"},
    "packages/x":{"name":"x","version":"1.0.0","dependencies":{"a":"1.1"}},
    "packages/x/node_modules/a":{"version":"1.1.0"},
    "packages/z":{"name":"z","version":"1.2.3","dependencies":{"a":"2"}},
    "packages/z/node_modules/a":{"version":"2.0.0"}
    }));
    assert_eq!(tree.dedupe().unwrap(), 1);
    assert_eq!(
        tree.inventory.get("packages/x").unwrap().edges_out["a"]
            .to
            .as_deref(),
        Some("node_modules/a")
    );
    assert_eq!(
        tree.inventory.get("packages/z").unwrap().edges_out["a"]
            .to
            .as_deref(),
        Some("packages/z/node_modules/a")
    );
    for name in ["x", "z"] {
        let link = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
        assert_eq!(link.target.as_ref(), Some(&format!("packages/{name}")));
    }
    assert_eq!(tree.dedupe().unwrap(), 0);
}

// npm/cli 7acc3775 test/node.js: canDedupe() and node.overridden.
// A range rewrites the request without pinning the nested version.
#[test]
fn range_override_allows_a_newer_compatible_ancestor() {
    let tree = graph(json!({
        "":{
            "name":"root",
            "dependencies":{"bar":"1","baz":"^1.0.0"},
            "overrides":{"baz":"^1.0.0"}
        },
        "node_modules/bar":{"version":"1.0.0","dependencies":{"baz":"2.0.0"}},
        "node_modules/baz":{"version":"1.2.3"},
        "node_modules/bar/node_modules/baz":{"version":"1.0.0"}
    }));
    let nested = "node_modules/bar/node_modules/baz";
    let edge = &tree.inventory.get("node_modules/bar").unwrap().edges_out["baz"];
    assert_eq!(edge.raw_spec, "2.0.0");
    assert_eq!(edge.spec, "^1.0.0");
    assert!(tree.edge_valid(edge));
    assert!(!tree.overridden(tree.inventory.get(nested).unwrap()));
    assert!(tree.can_dedupe(nested, false, false));
}

// npm/cli 7acc3775 test/node.js "canDedupe()", "detect that two nodes
// are the same thing", and the explicitRequest case. Use the older ancestor
// from canDedupe and vary only the metadata used by Node.matches.
#[test]
fn dedupe_checks_package_identity_before_version_preference() {
    let url = "https://mirror.example/x.tgz";
    let same = "sha512-YQ==";
    let other = "sha512-Yg==";
    for (ancestor, nested, matches) in [
        (json!({"integrity":same}), json!({"integrity":same}), true),
        (json!({"resolved":url}), json!({"resolved":url}), true),
        (
            json!({"integrity":same,"resolved":url}),
            json!({"integrity":other,"resolved":url}),
            false,
        ),
        (
            json!({"resolved":url}),
            json!({"resolved":"https://mirror.example/y.tgz"}),
            false,
        ),
        (json!({}), json!({}), false),
    ] {
        let path = "node_modules/b/node_modules/a";
        let mut packages = json!({
            "":{"name":"project","dependencies":{"a":"1","b":"1"}},
            "node_modules/a":ancestor,
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}},
            (path):nested
        });
        packages["node_modules/a"]["version"] = json!("1.2.3");
        packages[path]["version"] = json!("1.9.9");
        let tree = graph(packages);
        assert_eq!(tree.can_dedupe(path, false, false), matches);
        assert!(tree.can_dedupe(path, true, false));
        assert!(tree.can_dedupe(path, false, true));
    }
}

// npm/cli 7acc3775 test/node.js "canDedupe()" extends the fsChildren
// case to an unreferenced child with no second resolveParent.
#[test]
fn dedupe_checks_ancestry_before_unused_children() {
    for (owner, removable) in [
        ("../sibling", false),
        ("packages/sibling", true),
        ("node_modules/sibling", true),
    ] {
        let child = format!("{owner}/node_modules/a");
        let tree = graph(json!({
            "":{"name":"root"},
            (owner):{"name":"sibling","version":"1.0.0"},
            (child.clone()):{"version":"1.0.0"}
        }));
        assert!(tree.inventory.get(&child).unwrap().edges_in.is_empty());
        assert_eq!(tree.can_dedupe(&child, false, false), removable, "{owner}");
    }
}

// npm/cli 7acc3775 lib/node.js canDedupe and test/node.js "canDedupe()".
// Keep the read-only identity shortcut separate from mutating dedupe.
#[test]
fn matching_archives_precede_range_checks_only_for_the_query() {
    let path = "node_modules/b/node_modules/a";
    let url = "https://mirror.example/x.tgz";
    for (ancestor, nested, same) in [
        (json!({"resolved":url}), json!({"resolved":url}), true),
        (
            json!({"integrity":"sha512-YQ=="}),
            json!({"integrity":"sha512-YQ=="}),
            true,
        ),
        (
            json!({"integrity":"sha512-YQ==","resolved":url}),
            json!({"integrity":"sha512-Yg==","resolved":url}),
            false,
        ),
        (json!({}), json!({}), false),
    ] {
        let mut packages = json!({
            "":{"name":"project","dependencies":{"a":"1","b":"1"}},
            "node_modules/a":ancestor,
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":"2"}},
            (path):nested
        });
        packages["node_modules/a"]["version"] = json!("1.2.3");
        packages[path]["version"] = json!("2.0.0");
        let mut tree = graph(packages);
        for (prefer, explicit) in [(false, false), (true, false), (false, true)] {
            assert_eq!(tree.can_dedupe(path, prefer, explicit), same);
        }
        assert_eq!(tree.dedupe().unwrap(), 0);
        assert!(tree.inventory.get(path).is_some());
    }
}

// npm/cli 7acc3775 test/node.js "canDedupe()" with matching links,
// distinct physical targets, and an explicit request for an older copy.
#[test]
fn dedupe_query_checks_link_identity_before_provider_compatibility() {
    let path = "node_modules/b/node_modules/a";
    for (target, spec, version, ordinary, preferred) in [
        ("local", Some("*"), "1.0.0", true, true),
        ("vendor/local", Some("*"), "1.0.0", true, true),
        ("other", Some("*"), "1.0.0", true, true),
        ("other", Some("2"), "2.0.0", false, false),
        ("other", Some("*"), "2.0.0", false, true),
        ("other", None, "2.0.0", true, true),
    ] {
        let mut packages = json!({
            "":{"name":"project","dependencies":{"a":"file:local","b":"1"}},
            "local":{"name":"a","version":"1.0.0"},
            "node_modules/a":{"link":true,"resolved":"local"},
            "node_modules/b":{"version":"1.0.0"},
            (path):{"link":true,"resolved":target}
        });
        packages[target] = json!({"name":"a","version":version});
        if let Some(request) = spec {
            packages["node_modules/b"]["dependencies"] = json!({"a":request});
        }
        let tree = graph(packages);
        assert_eq!(tree.can_dedupe(path, false, false), ordinary);
        assert_eq!(tree.can_dedupe(path, true, false), preferred);
        assert_eq!(tree.can_dedupe(path, false, true), preferred);
        assert_eq!(tree.link(path).unwrap().target().location, target);
    }
}

// npm/cli 7acc3775 lib/node.js canReplaceWith ignores consumers private
// to a replaced branch. A second owner makes the same cycle binding.
#[test]
fn dedupe_query_distinguishes_private_and_shared_cycle_constraints() {
    let path = "node_modules/b/node_modules/a";
    for shared in [false, true] {
        let mut packages = json!({
            "":{"name":"project","dependencies":{"a":"1","b":"1"}},
            "node_modules/a":{"version":"1.0.0"},
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":"*"}},
            (path):{"version":"2.0.0","dependencies":{"x":"1"}},
            "node_modules/b/node_modules/x":{"version":"1.0.0","dependencies":{"a":"2"}}
        });
        if shared {
            packages["node_modules/b"]["dependencies"]["x"] = json!("1");
        }
        let tree = graph(packages);
        assert!(!tree.can_dedupe(path, false, false));
        assert_eq!(tree.can_dedupe(path, true, false), !shared);
        assert_eq!(tree.can_dedupe(path, false, true), !shared);
    }
}

// npm/cli 7acc3775 test/node.js "canDedupe()" and lib/node.js:
// linksIn is not edgesIn, and both resolveParent hops may be fsParents.
#[test]
fn dedupe_query_walks_both_filesystem_parents_without_removing_a_workspace() {
    let inner = "packages/outer/inner";
    let outer = "packages/outer";
    for linked in [false, true] {
        let mut packages = json!({
            "":{"name":"project"},
            (outer):{"name":"outer","version":"1.0.0"},
            (inner):{"name":"inner","version":"1.0.0"}
        });
        if linked {
            packages[""]["workspaces"] = json!([outer, inner]);
            packages["node_modules/outer"] = json!({"link":true,"resolved":outer});
            packages["node_modules/inner"] = json!({"link":true,"resolved":inner});
        }
        let mut tree = graph(packages);
        assert!(!tree.can_dedupe(outer, false, false));
        assert!(tree.can_dedupe(inner, false, false));
        assert_eq!(tree.dedupe().unwrap(), 0);
        assert!(tree.inventory.get(inner).is_some());
        assert_eq!(tree.inventory.get("node_modules/inner").is_some(), linked);
    }
}

// npm/cli 7acc3775 test/node.js "canDedupe()" and Node.matches:
// the ancestor is the receiver, and link resolution belongs to the slot.
#[test]
fn dedupe_mixed_link_identity_is_directional() {
    let top = "node_modules/a";
    let nested = "node_modules/b/node_modules/a";
    for reversed in [false, true] {
        for (source, matches) in [
            (None, true),
            (Some("https://example.test/a.tgz"), false),
            (Some("file:../../../local"), true),
        ] {
            let mut packages = json!({
                "":{"name":"project","dependencies":{"a":"1","b":"1"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"a":"2"}},
                "local":{"name":"a","version":"1.0.0","integrity":"sha512-YQ=="}
            });
            let (ordinary, link) = if reversed {
                (nested, top)
            } else {
                (top, nested)
            };
            packages[ordinary] = json!({"version":"1.0.0","integrity":"sha512-YQ=="});
            if let Some(url) = source {
                packages[ordinary]["resolved"] = json!(url);
            }
            packages[link] = json!({"link":true,"resolved":"local"});
            let mut tree = graph(packages);
            assert_eq!(tree.can_dedupe(nested, false, false), !reversed && matches);
            assert_eq!(tree.dedupe().unwrap(), 0);
            assert!(tree.inventory.get(nested).is_some());
        }
    }
}

// npm/cli 7acc3775 lib/node.js: a filesystem child is not a package slot.
#[test]
fn dedupe_prunes_unused_installs_but_keeps_detached_sources() {
    let mut tree = graph(json!({
        "":{"name":"project"},
        "packages/lib":{"name":"lib","version":"1.0.0"},
        "node_modules/unused":{"version":"1.0.0"}
    }));
    assert_eq!(tree.dedupe().unwrap(), 1);
    assert!(tree.inventory.get("packages/lib").is_some());
    assert!(tree.inventory.get("node_modules/unused").is_none());
    assert_eq!(tree.dedupe().unwrap(), 0);
}

// npm/cli 7acc3775 test/node.js "canDedupe()" and lib/node.js
// getBundler. Only an active non-root bundle blocks the query.
#[test]
fn dedupe_query_rechecks_the_owner_of_marked_payloads() {
    let slot = "node_modules/b/node_modules/a";
    for declared in [true, false] {
        for root_bundle in [true, false] {
            let mut packages = json!({
                "":{"name":"project","dependencies":{"a":"1","b":"1"}},
                "node_modules/a":{"version":"1.0.0"},
                "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}},
                (slot):{"version":"1.0.0","inBundle":true}
            });
            if declared {
                packages["node_modules/b"]["bundleDependencies"] = json!(["a"]);
            }
            if root_bundle {
                packages[""]["bundleDependencies"] = json!(["b"]);
            }
            let mut tree = graph(packages);
            for prefer in [true, false] {
                assert_eq!(
                    tree.can_dedupe(slot, prefer, false),
                    root_bundle || !declared
                );
            }
            assert_eq!(tree.dedupe().unwrap(), 0);
            assert!(tree.inventory.get(slot).is_some());
        }
    }
}

// Two workspace copies of plugin, optionally requesting the same host.
// A missing host request models a plugin with no outgoing edges.
fn workspace_plugins(field: &str, optional: bool, host: Option<bool>) -> Value {
    let mut packages = json!({"":{"name":"root","workspaces":["packages/*"]}});
    let mut plugin = json!({"version":"1.0.0"});
    if let Some(advisory) = host {
        plugin["peerDependencies"] = json!({"host":"1"});
        plugin["peerDependenciesMeta"] = json!({"host":{"optional":advisory}});
        packages["node_modules/host"] = json!({"version":"1.0.0"});
    }
    for name in ["a", "b"] {
        let path = format!("packages/{name}");
        let mut member = json!({"name":name,"version":"1.0.0",(field):{"plugin":"1"}});
        if optional {
            member["peerDependenciesMeta"] = json!({"plugin":{"optional":true}});
        }
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":path});
        packages[path.as_str()] = member;
        packages[format!("{path}/node_modules/plugin")] = plugin.clone();
    }
    packages
}

// npm 11.21.3 Arborist.dedupe({dryRun:true, packageLockOnly:true}).
// With no direct project request for host, its only incoming edges
// are the required peer requests of the two workspace-local plugins.
#[test]
fn workspace_plugins_keep_a_shared_peer_when_promoted() {
    use modpkg_arborist::Flags;

    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let mut tree = graph(workspace_plugins(field, false, Some(false)));
        assert_eq!(tree.hoist_with_changes().unwrap(), (1, 2, 0), "{field}");
        let flags = tree.calc_dep_flags(Flags::default());
        let provider = flags["node_modules/host"];
        assert!(provider.peer);
        assert!(!provider.extraneous);
        assert_eq!(provider.dev, field == "devDependencies");
        assert_eq!(provider.optional, field == "optionalDependencies");
        for member in ["packages/a", "packages/b"] {
            let node = tree.inventory.get(member).unwrap();
            assert!(tree.is_workspace(node));
            let edge = &node.edges_out["plugin"];
            assert_eq!(edge.to.as_deref(), Some("node_modules/plugin"));
            assert!(tree.edge_valid(edge));
        }
    }
}

// npm 11.21.3 dedupe, workspaces and root peerDependenciesMeta.
// A required request on either side keeps one promoted provider.
#[test]
fn workspace_only_optional_peers_do_not_create_a_root_install() {
    for required_root in [None, Some(false), Some(true)] {
        for optional in [true, false] {
            let mut packages = workspace_plugins("peerDependencies", optional, None);
            if let Some(required) = required_root {
                packages[""]["peerDependencies"] = json!({"plugin":"1"});
                packages[""]["peerDependenciesMeta"] = json!({"plugin":{"optional":!required}});
            }
            let mut tree = graph(packages);
            let promote = !optional || required_root == Some(true);
            assert_eq!(
                tree.hoist_with_changes().unwrap(),
                (usize::from(promote), 2, 0)
            );
            assert_eq!(tree.inventory.get("node_modules/plugin").is_some(), promote);
            for member in ["packages/a", "packages/b"] {
                let node = tree.inventory.get(member).unwrap();
                let edge = &node.edges_out["plugin"];
                assert_eq!(edge.to.as_deref(), promote.then_some("node_modules/plugin"));
                assert!(tree.edge_valid(edge));
            }
        }
    }
}

// npm 11.21.3 dedupe: both workspaces treat the plugin as advisory.
// Its own peer cannot cause installation of the plugin. A production
// request for host at root or in one workspace keeps host in place.
#[test]
fn dropping_workspace_advisories_keeps_independently_pinned_peers() {
    for owner in [Some(""), Some("packages/a"), None] {
        for optional in [false, true] {
            let mut packages = workspace_plugins("peerDependencies", true, Some(optional));
            if let Some(name) = owner {
                packages[name]["dependencies"] = json!({"host":"1"});
            }
            let mut tree = graph(packages);
            let removed = if owner.is_some() { 2 } else { 3 };
            assert_eq!(tree.hoist_with_changes().unwrap(), (0, removed, 0));
            assert!(tree.inventory.get("node_modules/plugin").is_none());
            let provider = tree.inventory.get("node_modules/host");
            if let Some(name) = owner {
                let provider = provider.unwrap();
                assert_eq!(provider.edges_in.len(), 1);
                assert_eq!(provider.edges_in[0].0, name);
            } else {
                assert!(provider.is_none());
            }
        }
    }
}

// npm 11.21.3 dedupe: two advisory workspace copies, with independent
// optionality on both project peers and on the plugin's provider edge.
#[test]
fn project_peer_requests_retain_their_own_required_providers() {
    for mask in 0..8 {
        let plugin_optional = mask & 1 != 0;
        let host_optional = mask & 2 != 0;
        let nested_optional = mask & 4 != 0;
        let mut packages = workspace_plugins("peerDependencies", true, Some(nested_optional));
        packages[""]["peerDependencies"] = json!({"plugin":"1","host":"1"});
        packages[""]["peerDependenciesMeta"] = json!({
            "plugin":{"optional":plugin_optional},"host":{"optional":host_optional}
        });
        let mut tree = graph(packages);
        let drop_host = host_optional && (plugin_optional || nested_optional);
        let changes = (usize::from(!plugin_optional), 2 + usize::from(drop_host), 0);
        assert_eq!(tree.hoist_with_changes().unwrap(), changes, "{mask}");
        let flags = tree.calc_dep_flags(Default::default());
        for (name, removed) in [("plugin", plugin_optional), ("host", drop_host)] {
            let key = format!("node_modules/{name}");
            assert_eq!(flags.contains_key(key.as_str()), !removed, "{mask} {name}");
            if !removed {
                let actual = flags[key.as_str()];
                assert!(actual.peer && !actual.extraneous, "{mask} {name}");
            }
        }
    }
}

// npm 11.21.3 dedupe, missing ordinary plugin declaration at root.
// The provider is only advisory at root and follows the plugin's peer.
#[test]
fn project_install_requests_recover_required_workspace_peers() {
    for field in ["dependencies", "optionalDependencies", "devDependencies"] {
        for advisory in [false, true] {
            let mut packages = workspace_plugins("peerDependencies", true, Some(advisory));
            packages[""][field] = json!({"plugin":"1"});
            packages[""]["peerDependencies"] = json!({"host":"1"});
            packages[""]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
            let mut tree = graph(packages);
            let changes = (1, 2 + usize::from(advisory), 0);
            assert_eq!(tree.hoist_with_changes().unwrap(), changes, "{field}");
            let flags = tree.calc_dep_flags(Default::default());
            assert!(flags.contains_key("node_modules/plugin"));
            let host = flags.get("node_modules/host");
            assert_eq!(host.is_none(), advisory);
            if let Some(host) = host {
                assert!(host.peer && !host.extraneous);
                assert_eq!(host.optional, field == "optionalDependencies");
                assert_eq!(host.dev_optional, field == "devDependencies");
            }
        }
    }
}

// npm/cli 7acc3775 test/node.js "detect that two nodes are the same
// thing", after loadVirtual on npm 11.21.3. Matching resolved sources
// take priority over conflicting versions, but never conflicting hashes.
#[test]
fn dedupe_compares_normalized_virtual_resolutions() {
    let nested = "node_modules/host/node_modules/x";
    let git = "git+ssh://git@github.com/owner/project.git#main";
    let file = "file:vendor/foo.tgz";
    for (a, b, same) in [
        (file, "file:./vendor/foo.tgz", true),
        ("./vendor/foo.tgz", file, true),
        (file, "file:vendor/bar.tgz", false),
        ("github:owner/project#main", git, true),
        ("github:owner/project#next", git, false),
    ] {
        let mut packages = json!({
            "":{"name":"r","dependencies":{"x":"1","host":"1"}},
            "node_modules/x":{"version":"1.0.0","resolved":a},
            "node_modules/host":{"version":"1.0.0","dependencies":{"x":"2"}},
            (nested):{"version":"2.0.0","resolved":b}
        });
        let mut tree = graph(packages.clone());
        assert_eq!(tree.can_dedupe(nested, false, false), same, "{a} / {b}");
        assert_eq!(tree.dedupe().unwrap(), 0);
        assert!(tree.inventory.get(nested).is_some());

        packages["node_modules/x"]["integrity"] = json!("sha512-YQ==");
        packages[nested]["integrity"] = json!("sha512-Yg==");
        assert!(!graph(packages).can_dedupe(nested, false, false));
    }
}
