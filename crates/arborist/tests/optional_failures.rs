//! npm/cli build-ideal-tree.js #9342 and failed optional peer providers.
use modpkg_arborist::{Arborist, Error, ReifyOptions};
use serde_json::json;

#[test]
fn incomplete_optional_manifest_is_inert_and_unsaved() {
    for via_pacote in [false, true] {
        let root = json!({"name":"test-incomplete-manifest","version":"1.0.0","devDependencies":{"esbuild":"^0.27.0"}});
        let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
            "esbuild" => Ok(json!({
                "name":"esbuild","version":"0.27.7",
                "optionalDependencies":{"@esbuild/aix-ppc64":"0.27.7"}
            })),
            "@esbuild/aix-ppc64" if via_pacote => {
                Err(Error::new("EFETCH", "EMANIFESTMISMATCH: missing version"))
            }
            "@esbuild/aix-ppc64" => Ok(json!({
                "name":edge.name,"_id":"@esbuild/aix-ppc64@0.27.7","dependencies":{}
            })),
            _ => panic!("unexpected request"),
        })
        .unwrap();
        let consumer = tree.inventory.get("node_modules/esbuild").unwrap();
        assert_eq!(consumer.version.as_deref(), Some("0.27.7"));
        assert!(!consumer.inert());
        let mut nodes = tree
            .inventory
            .iter()
            .filter(|(_, node)| node.name == "@esbuild/aix-ppc64");
        let (location, failed) = nodes.next().unwrap();
        assert!(nodes.next().is_none());
        assert!(failed.inert());
        assert_eq!(failed.errors[0].code, "EINCOMPLETEMANIFEST");
        let inert = tree.inert(ReifyOptions::default()).unwrap();
        assert_eq!(inert.len(), 1);
        assert!(inert.contains(location));
        let lock = tree.lockfile_v3().unwrap();
        assert!(lock["packages"].get(location).is_none());
        assert_eq!(
            lock["packages"]["node_modules/esbuild"]["optionalDependencies"]["@esbuild/aix-ppc64"],
            "0.27.7"
        );
    }
}

#[test]
fn failed_optional_peer_disables_its_optional_consumer() {
    for reverse in [false, true] {
        let consumer = if reverse { "dom" } else { "react-dom" };
        let root = json!({"optionalDependencies":{"react":"^99.0.0",(consumer):"18.2.0"}});
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        let arb = Arborist::new(tmp.path());
        let tree = arb
            .build_ideal_tree_at(root, None, &[], |edge| {
                if edge.name == "react" {
                    assert_eq!(edge.spec, "^99.0.0");
                    return Err(Error::new("ETARGET", "no matching version"));
                }
                Ok(json!({
                    "name":consumer,"version":"18.2.0","peerDependencies":{"react":"^18.2.0"}
                }))
            })
            .unwrap();
        assert_eq!(tree.inert(Default::default()).unwrap().len(), 2);
        for name in ["react", consumer] {
            assert!(tree
                .inventory
                .get(&format!("node_modules/{name}"))
                .unwrap()
                .inert());
        }
        // npm/cli 7acc3775 lib/shrinkwrap.js commit checks the version
        // before discarding an inert entry, including for peer failures.
        let lock = tree.lockfile_v3().unwrap();
        let packages = &lock["packages"];
        assert!(packages.get("node_modules/react").is_none());
        let owner = &packages[format!("node_modules/{consumer}")];
        assert_eq!(owner["version"], "18.2.0");
        assert_eq!(owner["optional"], true);
        assert_eq!(owner["peerDependencies"]["react"], "^18.2.0");
        let actual = arb
            .reify_tree(tree, Default::default(), |_, _| {
                panic!("unexpected extraction")
            })
            .unwrap();
        assert_eq!(actual.inventory.iter().count(), 1);
    }
}

#[test]
fn required_failures_and_mismatched_identities_are_not_optional() {
    let bad = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1"}}), |_| {
        Ok(json!({"name":"a"}))
    })
    .unwrap_err();
    assert_eq!(bad.code, "EINCOMPLETEMANIFEST");
    let bad = Arborist::build_ideal_tree(json!({"optionalDependencies":{"a":"1"}}), |_| {
        Err(Error::new("EFETCH", "EMANIFESTMISMATCH: b@1.0.0"))
    })
    .unwrap_err();
    assert_eq!(bad.code, "EFETCH");
    let bad = Arborist::build_ideal_tree(
        json!({"dependencies":{"app":"1"},"optionalDependencies":{"react":"99"}}),
        |edge| {
            if edge.name == "app" {
                Ok(json!({"name":"app","version":"1.0.0","peerDependencies":{"react":"18"}}))
            } else {
                Err(Error::new("ETARGET", "react missing"))
            }
        },
    )
    .unwrap_err();
    assert_eq!(bad.code, "ETARGET");
}

// npm/cli 7acc3775 build-ideal-tree.js #pruneFailedOptional and
// shrinkwrap.js commit. npm 11.21.3 reify retains successful resolutions
// even when a required child fails and disables the optional branch.
#[test]
fn failed_optional_branch_preserves_versioned_owner_and_sibling_pins() {
    for shared in [false, true] {
        let mut root = json!({"name":"root","optionalDependencies":{"owner":"1"}});
        if shared {
            root["dependencies"] = json!({"sibling":"1"});
        }
        let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
            "owner" => Ok(json!({
                "name":"owner","version":"1.0.0",
                "resolved":"https://registry.npmjs.org/owner/-/owner-1.0.0.tgz",
                "dependencies":{"missing":"1","sibling":"1"}
            })),
            "sibling" => Ok(json!({
                "name":"sibling","version":"1.0.0",
                "resolved":"https://registry.npmjs.org/sibling/-/sibling-1.0.0.tgz"
            })),
            "missing" => Err(Error::new("ETARGET", "not found")),
            _ => panic!("unexpected request"),
        })
        .unwrap();
        let owner = tree.inventory.get("node_modules/owner").unwrap();
        let sibling = tree.inventory.get("node_modules/sibling").unwrap();
        assert!(owner.inert());
        assert_eq!(sibling.inert(), !shared);
        let lock = tree.lockfile_v3().unwrap();
        let packages = &lock["packages"];
        assert_eq!(packages.as_object().unwrap().len(), 3);
        let owner = &packages["node_modules/owner"];
        let sibling = &packages["node_modules/sibling"];
        assert_eq!(owner["optional"], true);
        assert_eq!(owner["dependencies"]["missing"], "1");
        assert_eq!(sibling["version"], "1.0.0");
        assert_eq!(sibling.get("optional").is_some(), !shared);
    }
}

// Extends npm/cli 7acc3775 build-ideal-tree.js "unresolvable optional
// dep drops its optional peer dependent". npm 11.21.3 keeps a hoisted
// peer's own version when its sibling's private request failed.
#[test]
fn later_hoist_preserves_an_independent_private_optional_failure() {
    for field in ["dependencies", "optionalDependencies", "peerDependencies"] {
        let root = json!({"name":"root","dependencies":{"group":"1"}});
        let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
            "group" => Ok(json!({
                "name":"group","version":"1.0.0","dependencies":{"plugin":"1"},
                "optionalDependencies":{"x":"99"}
            })),
            "plugin" => Ok(json!({"name":"plugin","version":"1.0.0",(field):{"x":"1"}})),
            "x" if edge.spec == "99" => Err(Error::new("ETARGET", "missing x")),
            "x" => Ok(json!({"name":"x","version":"1.0.0"})),
            _ => panic!("unexpected request for {}", edge.name),
        })
        .unwrap();
        let private = "node_modules/group/node_modules/x";
        let failed = tree.inventory.get(private).unwrap();
        assert!(failed.inert());
        assert_eq!(failed.errors[0].code, "ETARGET");
        let shared = tree.inventory.get("node_modules/x").unwrap();
        assert!(!shared.inert());
        assert_eq!(shared.version(), "1.0.0");
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        assert!(tree.edge_valid(&plugin.edges_out["x"]));
        let flags = tree.calc_dep_flags(Default::default());
        assert_eq!(flags["node_modules/x"].peer, field == "peerDependencies");
        assert_eq!(
            flags["node_modules/x"].optional,
            field == "optionalDependencies"
        );
        assert!(tree.lockfile_v3().unwrap()["packages"]
            .get(private)
            .is_none());
    }
}

// npm/cli 7acc3775 #pruneFailedOptional. A required failed child
// makes its optional parent inert. An independent root request keeps
// the plugin and its own copy of x alive, even if x was hoisted first.
#[test]
fn failed_private_request_keeps_only_independently_reachable_owners() {
    for shared in [false, true] {
        for field in ["dependencies", "optionalDependencies"] {
            let mut root = json!({"name":"root","optionalDependencies":{"group":"1"}});
            if shared {
                root["dependencies"] = json!({"plugin":"1"});
            }
            let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
                "group" => Ok(json!({
                    "name":"group","version":"1.0.0","dependencies":{"plugin":"1","x":"99"}
                })),
                "plugin" => Ok(json!({"name":"plugin","version":"1.0.0",(field):{"x":"1"}})),
                "x" if edge.spec == "99" => Err(Error::new("ETARGET", "missing x")),
                "x" => Ok(json!({"name":"x","version":"1.0.0"})),
                _ => panic!("unexpected request for {}", edge.name),
            })
            .unwrap();
            let private = "node_modules/group/node_modules/x";
            let failed = tree.inventory.get(private).unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, "ETARGET");
            assert!(tree.inventory.get("node_modules/group").unwrap().inert());
            for loc in ["node_modules/plugin", "node_modules/x"] {
                assert_eq!(tree.inventory.get(loc).unwrap().inert(), !shared);
            }
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #9342, extended to registry
// tags and aliases. npm 11.21.3 also rejects an empty version string.
#[test]
fn incomplete_registry_tags_and_aliases_use_the_optional_boundary() {
    for (spec, name) in [("latest", "x"), ("npm:actual@1", "actual"), ("1", "x")] {
        for version in [json!(null), json!("")] {
            let root = json!({"optionalDependencies":{"x":spec}});
            let tree =
                Arborist::build_ideal_tree(root, |_| Ok(json!({"name":name,"version":version})))
                    .unwrap();
            let failed = tree.inventory.get("node_modules/x").unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, "EINCOMPLETEMANIFEST");
            let lock = tree.lockfile_v3().unwrap();
            assert!(lock["packages"].get("node_modules/x").is_none());
        }
    }
}

// npm/cli 7acc3775 #pruneFailedOptional and #9342. npm 11.21.3
// places a missing required peer beside the optional direct consumer
// even when the project has no separate request for the provider.
#[test]
fn missing_required_peer_of_an_optional_consumer_is_an_inert_sibling() {
    for code in ["ETARGET", "EINCOMPLETEMANIFEST", "EFETCH"] {
        for field in ["optionalDependencies", "dependencies"] {
            let root = json!({"name":"root",(field):{"plugin":"1"}});
            let result = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
                "plugin" => Ok(json!({
                    "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                })),
                "x" if code == "ETARGET" => Err(Error::new("ETARGET", "missing x")),
                "x" if code == "EFETCH" => {
                    Err(Error::new("EFETCH", "E503: registry request failed"))
                }
                "x" => Ok(json!({"name":"x"})),
                _ => panic!("unexpected request for {}", edge.name),
            });
            if field == "dependencies" {
                assert_eq!(result.unwrap_err().code, code);
                continue;
            }
            let tree = result.unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            assert!(plugin.inert());
            let loc = "node_modules/x";
            assert_eq!(plugin.edges_out["x"].to.as_deref(), Some(loc));
            let failed = tree.inventory.get(loc).unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, code);
            let flags = tree.calc_dep_flags(Default::default());
            assert!(flags[loc].optional && flags[loc].peer);
            let lock = tree.lockfile_v3().unwrap();
            assert!(lock["packages"].get(loc).is_none());
            assert_eq!(lock["packages"]["node_modules/plugin"]["optional"], true);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet followed by #pruneFailedOptional.
// npm 11.21.3 stops at the nearest optional boundary, even when the
// missing peer was first requested during placement lookahead.
#[test]
fn peer_lookahead_preserves_the_transitive_optional_boundary() {
    for outer in ["dependencies", "optionalDependencies"] {
        for inner in ["dependencies", "optionalDependencies"] {
            let root = json!({"name":"root",(outer):{"group":"1"}});
            let result = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
                "group" => Ok(json!({"name":"group","version":"1.0.0",(inner):{"plugin":"1"}})),
                "plugin" => Ok(json!({
                    "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                })),
                "x" => Err(Error::new("ETARGET", "missing x")),
                _ => panic!("unexpected request for {}", edge.name),
            });
            if outer == "dependencies" && inner == "dependencies" {
                assert_eq!(result.unwrap_err().code, "ETARGET");
                continue;
            }
            let tree = result.unwrap();
            let group = tree.inventory.get("node_modules/group").unwrap();
            assert_eq!(group.inert(), inner == "dependencies");
            assert!(tree.inventory.get("node_modules/plugin").unwrap().inert());
            let peer = tree.inventory.get("node_modules/x").unwrap();
            assert!(peer.inert());
            assert_eq!(peer.errors[0].code, "ETARGET");
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet, transitive variant of "unresolvable
// dep already placed in a peer set". A failed leaf peer disables the
// whole required chain, retaining only resolved packages in the lock.
#[test]
fn optional_plugins_can_fail_at_the_second_peer() {
    let root = json!({"name":"root","dependencies":{"group":"1"}});
    let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
        "group" => Ok(json!({
            "name":"group","version":"1.0.0","optionalDependencies":{"plugin":"1"}
        })),
        "plugin" => Ok(json!({"name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}})),
        "x" => Ok(json!({"name":"x","version":"1.0.0","peerDependencies":{"y":"1"}})),
        "y" => Err(Error::new("ETARGET", "missing y")),
        _ => panic!("unexpected request for {}", edge.name),
    })
    .unwrap();
    assert!(!tree.inventory.get("node_modules/group").unwrap().inert());
    for loc in ["node_modules/plugin", "node_modules/x", "node_modules/y"] {
        assert!(tree.inventory.get(loc).unwrap().inert());
    }
    let lock = tree.lockfile_v3().unwrap();
    let packages = &lock["packages"];
    assert_eq!(packages["node_modules/x"]["peer"], true);
    assert_eq!(packages["node_modules/x"]["optional"], true);
    assert!(packages.get("node_modules/y").is_none());
}

// npm/cli 7acc3775 #nodeFromSpec and #pruneFailedOptional. npm 11.21.3
// with --offline and an empty cache preserves the optional declaration
// but writes no package entry for a registry metadata miss.
#[test]
fn offline_registry_misses_obey_the_optional_boundary() {
    for err in [
        Error::new("ENOTCACHED", "empty cache"),
        Error::new("EFETCH", "ENOTCACHED: no cached response"),
    ] {
        let root = json!({"name":"root","optionalDependencies":{"missing":"1"}});
        let tree = Arborist::build_ideal_tree(root, |_| Err(err.clone())).unwrap();
        let failed = tree.inventory.get("node_modules/missing").unwrap();
        assert!(failed.inert());
        assert_eq!(failed.errors[0], err);
        let lock = tree.lockfile_v3().unwrap();
        let packages = &lock["packages"];
        assert_eq!(packages[""]["optionalDependencies"]["missing"], "1");
        assert!(packages.get("node_modules/missing").is_none());

        let root = json!({"name":"root","dependencies":{"missing":"1"}});
        let failure = Arborist::build_ideal_tree(root, |_| Err(err.clone())).unwrap_err();
        assert_eq!(failure, err);
    }
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/utils/validate-lockfile.js.
// npm 11.21.3 install --offline succeeds with an empty cache, but ci
// reports the absent ideal node even with --omit=optional.
#[test]
fn frozen_install_requires_the_missing_optional_registry_slot() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","optionalDependencies":{"missing":"1"}});
    let lock = json!({"lockfileVersion":3,"requires":true,"packages":{"":root}});
    std::fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    std::fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(dir.path());
    for optional in [false, true] {
        let options = ReifyOptions {
            omit: modpkg_arborist::Flags {
                optional,
                ..Default::default()
            },
            ..Default::default()
        };
        let error = arb.frozen_tree_with_options(options).unwrap_err();
        assert_eq!(error.code, "EUSAGE");
        assert_eq!(error.message, "Missing: missing@ from lock file");
    }
}

// npm/cli 7acc3775 #nodeFromSpec (#9342) + #loadPeerSet. A manifest
// missing its version becomes a failure node before any of its peers
// can be followed. The optional boundary belongs to the plugin.
#[test]
fn incomplete_peer_manifest_stops_lookahead_at_the_failed_provider() {
    for via_pacote in [false, true] {
        for field in ["dependencies", "optionalDependencies"] {
            let root = json!({"name":"root","dependencies":{"group":"1"}});
            let result = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
                "group" => Ok(json!({"name":"group","version":"1.0.0",(field):{"plugin":"1"}})),
                "plugin" => Ok(json!({
                    "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                })),
                "x" if via_pacote => {
                    Err(Error::new("EFETCH", "EMANIFESTMISMATCH: missing version"))
                }
                "x" => Ok(json!({"name":"x","peerDependencies":{"unreachable":"1"}})),
                _ => panic!("unexpected request for {}", edge.name),
            });
            if field == "dependencies" {
                assert_eq!(result.unwrap_err().code, "EINCOMPLETEMANIFEST");
                continue;
            }
            let tree = result.unwrap();
            assert!(!tree.inventory.get("node_modules/group").unwrap().inert());
            assert!(tree.inventory.get("node_modules/plugin").unwrap().inert());
            let provider = tree.inventory.get("node_modules/x").unwrap();
            assert!(provider.inert());
            assert_eq!(provider.errors[0].code, "EINCOMPLETEMANIFEST");
            let lock = tree.lockfile_v3().unwrap();
            assert!(lock["packages"].get("node_modules/x").is_none());
        }
    }
}

// npm/cli 7acc3775 test/arborist/build-ideal-tree.js
// 'optional dependency failures' and 'prod dependency failures'. An empty
// registry versions map makes npm-pick-manifest raise ENOVERSIONS.
// The required branch still propagates the exact fetch error.
#[test]
fn empty_registry_versions_follow_the_optional_failure_boundary() {
    for (code, message) in [
        ("ENOVERSIONS", "No versions available for x"),
        ("EFETCH", "ENOVERSIONS: No versions available for x"),
    ] {
        for field in ["dependencies", "optionalDependencies"] {
            let root = json!({(field):{"x":"^1"}});
            let result = Arborist::build_ideal_tree(root, |_| Err(Error::new(code, message)));
            if field == "dependencies" {
                let err = result.unwrap_err();
                assert_eq!(err.code, code);
                assert_eq!(err.message, message);
                continue;
            }
            let tree = result.unwrap();
            let failed = tree.inventory.get("node_modules/x").unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, code);
            let lock = tree.lockfile_v3().unwrap();
            assert!(lock["packages"].get("node_modules/x").is_none());
        }
    }
}

// npm/cli 7acc3775 lib/place-dep.js stops at the first attempted
// target on load failure. #pruneFailedOptional marks that sibling
// and its optional consumer inert, leaving the outer package active.
#[test]
fn failed_nested_peer_is_not_exposed_at_the_project_root() {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    for strategy in [Nested, Shallow] {
        let root = json!({"dependencies":{"group":"1"}});
        let tree = Arborist::new(".")
            .with_install_strategy(strategy)
            .build_ideal_tree_at(root, None, &[], |edge| match edge.name.as_str() {
                "group" => Ok(json!({
                    "name":"group","version":"1.0.0","optionalDependencies":{"plugin":"1"}
                })),
                "plugin" => Ok(json!({
                    "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                })),
                "x" => Err(Error::new("ETARGET", "missing x")),
                _ => panic!("unexpected request for {}", edge.name),
            })
            .unwrap();
        let slot = "node_modules/group/node_modules/x";
        assert!(tree.inventory.get("node_modules/x").is_none());
        assert!(!tree.inventory.get("node_modules/group").unwrap().inert());
        let plugin = tree
            .inventory
            .get("node_modules/group/node_modules/plugin")
            .unwrap();
        assert!(plugin.inert());
        assert_eq!(plugin.edges_out["x"].to.as_deref(), Some(slot));
        let peer = tree.inventory.get(slot).unwrap();
        assert!(peer.inert());
        assert_eq!(peer.errors[0].code, "ETARGET");
        assert!(tree.lockfile_v3().unwrap()["packages"].get(slot).is_none());
    }
}

// npm/cli 7acc3775 PlaceDep.getStartNode and #pruneFailedOptional.
// Verified with npm 11.21.3 buildIdealTree and a stubbed ETARGET for x.
// Shallow hoists the plugin beside its host. Nested keeps the plugin
// below it. In both layouts the failed peer stays beside the plugin.
#[test]
fn deeply_nested_peer_failures_stop_at_the_optional_boundary() {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    for strategy in [Nested, Shallow] {
        for (outer, inner, inert_host) in [
            ("dependencies", "optionalDependencies", Some(false)),
            ("optionalDependencies", "dependencies", Some(true)),
            ("dependencies", "dependencies", None),
        ] {
            let root = json!({"dependencies":{"group":"1"}});
            let result = Arborist::new(".")
                .with_install_strategy(strategy)
                .build_ideal_tree_at(root, None, &[], |edge| match edge.name.as_str() {
                    "group" => Ok(json!({"name":"group","version":"1.0.0",(outer):{"host":"1"}})),
                    "host" => Ok(json!({"name":"host","version":"1.0.0",(inner):{"plugin":"1"}})),
                    "plugin" => Ok(json!({
                        "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                    })),
                    "x" => Err(Error::new("ETARGET", "missing x")),
                    _ => panic!("unexpected request for {}", edge.name),
                });
            let Some(inert) = inert_host else {
                assert_eq!(result.unwrap_err().code, "ETARGET");
                continue;
            };
            let tree = result.unwrap();
            let inventory = &tree.inventory;
            let host = inventory
                .get("node_modules/group/node_modules/host")
                .unwrap();
            assert_eq!(host.inert(), inert);
            let base = if strategy == Nested {
                "node_modules/group/node_modules/host/node_modules"
            } else {
                "node_modules/group/node_modules"
            };
            let slot = format!("{base}/x");
            let consumer = format!("{base}/plugin");
            let plugin = inventory.get(&consumer).unwrap();
            assert!(!inventory.get("node_modules/group").unwrap().inert());
            assert!(inventory.get("node_modules/x").is_none());
            assert_eq!(plugin.edges_out["x"].to.as_deref(), Some(slot.as_str()));
            assert!(plugin.inert());
            let peer = inventory.get(&slot).unwrap();
            assert!(peer.inert());
            assert_eq!(peer.errors[0].code, "ETARGET");
            let lock = tree.lockfile_v3().unwrap();
            assert!(lock["packages"].get(&slot).is_none());
            assert_eq!(lock["packages"][&consumer]["version"], "1.0.0");
        }
    }
}

// npm 11.21.3 buildIdealTree with shallow placement and a stubbed
// ETARGET for x. The optional boundary includes both sibling requesters
// whether they share the failed plugin directly or through a cycle.
#[test]
fn shallow_shared_and_cyclic_requesters_keep_the_failure_private() {
    use modpkg_arborist::InstallStrategy::Shallow;

    for cycle in [false, true] {
        let group = if cycle {
            json!({"host":"1"})
        } else {
            json!({"host":"1","friend":"1"})
        };
        let host = if cycle { "friend" } else { "plugin" };
        let mut friend = json!({"plugin":"1"});
        if cycle {
            friend["host"] = json!("1");
        }
        let root = json!({"dependencies":{"group":"1"}});
        let tree = Arborist::new(".")
            .with_install_strategy(Shallow)
            .build_ideal_tree_at(root, None, &[], |edge| match edge.name.as_str() {
                "group" => Ok(json!({
                    "name":"group","version":"1.0.0","optionalDependencies":group
                })),
                "host" => Ok(json!({
                    "name":"host","version":"1.0.0","dependencies":{(host):"1"}
                })),
                "friend" => Ok(json!({
                    "name":"friend","version":"1.0.0","dependencies":friend
                })),
                "plugin" => Ok(json!({
                    "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                })),
                "x" => Err(Error::new("ETARGET", "missing x")),
                _ => panic!("unexpected request for {}", edge.name),
            })
            .unwrap();
        let lock = tree.lockfile_v3().unwrap();
        assert!(!tree.inventory.get("node_modules/group").unwrap().inert());
        assert!(tree.inventory.get("node_modules/x").is_none());
        for name in ["host", "friend", "plugin", "x"] {
            let loc = format!("node_modules/group/node_modules/{name}");
            assert!(tree.inventory.get(&loc).unwrap().inert(), "{loc}");
            assert_eq!(lock["packages"].get(&loc).is_some(), name != "x");
        }
    }
}

// npm 11.21.3 buildIdealTree with x@2 pinned at the project root and
// an ETARGET for x@1. Only the private branch can be made inert.
#[test]
fn an_independent_project_pin_survives_a_failed_private_request() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for (outer, inner, inert_host) in [
            ("dependencies", "optionalDependencies", Some(false)),
            ("optionalDependencies", "dependencies", Some(true)),
            ("dependencies", "dependencies", None),
        ] {
            let root = json!({"dependencies":{"group":"1","x":"2"}});
            let result = Arborist::new(".")
                .with_install_strategy(strategy)
                .build_ideal_tree_at(root, None, &[], |edge| match edge.name.as_str() {
                    "group" => Ok(json!({"name":"group","version":"1.0.0",(outer):{"host":"1"}})),
                    "host" => Ok(json!({"name":"host","version":"1.0.0",(inner):{"x":"1"}})),
                    "x" if edge.spec == "2" => Ok(json!({"name":"x","version":"2.0.0"})),
                    "x" => Err(Error::new("ETARGET", "missing x")),
                    _ => panic!("unexpected request for {}", edge.name),
                });
            let Some(inert) = inert_host else {
                assert_eq!(result.unwrap_err().code, "ETARGET");
                continue;
            };
            let tree = result.unwrap();
            let host = if strategy == Hoisted {
                "node_modules/host"
            } else {
                "node_modules/group/node_modules/host"
            };
            let slot = format!("{host}/node_modules/x");
            let failed = tree.inventory.get(&slot).unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, "ETARGET");
            assert_eq!(tree.inventory.get(host).unwrap().inert(), inert);
            assert!(!tree.inventory.get("node_modules/x").unwrap().inert());
            let lock = tree.lockfile_v3().unwrap();
            assert_eq!(lock["packages"]["node_modules/x"]["version"], "2.0.0");
            assert!(lock["packages"].get(&slot).is_none());
        }
    }
}

// npm 11.21.3 buildIdealTree with a stubbed ETARGET for x@1. The
// shallow and nested layouts keep that failure beside the optional
// plugin. The default hoisted lookahead still propagates the error.
#[test]
fn a_failed_private_peer_does_not_replace_the_root_pin() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for (field, pin, flag) in [
            ("dependencies", "dependencies", None),
            ("optionalDependencies", "dependencies", None),
            ("optionalDependencies", "devDependencies", Some("dev")),
            (
                "optionalDependencies",
                "optionalDependencies",
                Some("optional"),
            ),
            ("optionalDependencies", "peerDependencies", Some("peer")),
        ] {
            if strategy == Hoisted && flag.is_some() {
                continue;
            }
            let mut root = json!({"dependencies":{"group":"1"}});
            root[pin]["x"] = json!("2");
            let result = Arborist::new(".")
                .with_install_strategy(strategy)
                .build_ideal_tree_at(root, None, &[], |edge| match edge.name.as_str() {
                    "group" => Ok(json!({
                        "name":"group","version":"1.0.0",(field):{"plugin":"1"}
                    })),
                    "plugin" => Ok(json!({
                        "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"}
                    })),
                    "x" if edge.spec == "2" => Ok(json!({"name":"x","version":"2.0.0"})),
                    "x" => Err(Error::new("ETARGET", "missing x")),
                    _ => panic!("unexpected request for {}", edge.name),
                });
            if strategy == Hoisted || field == "dependencies" {
                assert_eq!(result.unwrap_err().code, "ETARGET");
                continue;
            }
            let tree = result.unwrap();
            let slot = "node_modules/group/node_modules/x";
            let failed = tree.inventory.get(slot).unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, "ETARGET");
            let plugin = tree
                .inventory
                .get("node_modules/group/node_modules/plugin")
                .unwrap();
            assert!(plugin.inert());
            assert_eq!(plugin.edges_out["x"].to.as_deref(), Some(slot));
            let lock = tree.lockfile_v3().unwrap();
            assert_eq!(lock["packages"]["node_modules/x"]["version"], "2.0.0");
            assert!(lock["packages"].get(slot).is_none());
            for key in ["dev", "optional", "peer"] {
                let entry = &lock["packages"]["node_modules/x"];
                assert_eq!(entry[key] == true, flag == Some(key), "{pin}: {key}");
            }
        }
    }
}

// npm 11.21.3 buildIdealTree on an empty directory. Depth-limited
// placement keeps a failed optional peer inert, marks the conflict
// and leaves the required plugin active even under strictPeerDeps.
#[test]
fn failed_private_advisory_keeps_its_required_consumer() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for strict in [false, true] {
            let root = json!({"dependencies":{"group":"1","x":"2"}});
            let result = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root, None, &[], |edge| match edge.name.as_str() {
                    "group" => Ok(json!({
                        "name":"group","version":"1.0.0","dependencies":{"plugin":"1"}
                    })),
                    "plugin" => Ok(json!({
                        "name":"plugin","version":"1.0.0","peerDependencies":{"x":"1"},
                        "peerDependenciesMeta":{"x":{"optional":true}}
                    })),
                    "x" if edge.spec == "2" => Ok(json!({"name":"x","version":"2.0.0"})),
                    "x" => Err(Error::new("ETARGET", "missing x")),
                    _ => panic!("unexpected request for {}", edge.name),
                });
            if strategy == Hoisted {
                assert_eq!(result.unwrap_err().code, "ETARGET");
                continue;
            }
            let tree = result.unwrap();
            let slot = "node_modules/group/node_modules/x";
            let failed = tree.inventory.get(slot).unwrap();
            assert!(failed.inert());
            assert_eq!(failed.errors[0].code, "ETARGET");
            let plugin = tree
                .inventory
                .get("node_modules/group/node_modules/plugin")
                .unwrap();
            assert!(!plugin.inert());
            let peer = &plugin.edges_out["x"];
            assert_eq!(peer.to.as_deref(), Some(slot));
            assert!(tree.peer_overrides().any(|edge| edge == peer));
            let flags = tree.calc_dep_flags(Default::default())[slot];
            assert!(flags.extraneous && flags.peer && flags.optional);
            let lock = tree.lockfile_v3().unwrap();
            assert!(lock["packages"].get(slot).is_none());
            assert_eq!(lock["packages"]["node_modules/x"]["version"], "2.0.0");
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #nodeFromSpec, #failureNode
// and #pruneFailedOptional. Extend #9342 to exhausted HTTP retries.
#[test]
fn registry_server_failures_follow_the_optional_boundary() {
    for err in [
        Error::new("E500", "registry request failed"),
        Error::new("EFETCH", "E503: registry request failed"),
        Error::new("EFETCH", "E429: registry request failed"),
        Error::new("E408", "registry request failed"),
    ] {
        let root = json!({"optionalDependencies":{"missing":"1"}});
        let tree = Arborist::build_ideal_tree(root, |_| Err(err.clone())).unwrap();
        let node = tree.inventory.get("node_modules/missing").unwrap();
        assert!(node.inert());
        assert_eq!(node.errors[0], err);
        let lock = tree.lockfile_v3().unwrap();
        assert!(lock["packages"].get("node_modules/missing").is_none());

        let root = json!({"dependencies":{"missing":"1"}});
        let failure = Arborist::build_ideal_tree(root, |_| Err(err.clone())).unwrap_err();
        assert_eq!(failure, err);
    }
}

#[test]
fn optional_registry_errors_do_not_hide_other_fetch_failures() {
    for message in [
        "E503: malformed package",
        "E5030: registry request failed",
        "E401: registry request failed",
        "EINTEGRITY: registry request failed",
    ] {
        let root = json!({"optionalDependencies":{"plugin":"1"}});
        let err = Error::new("EFETCH", message);
        let failure = Arborist::build_ideal_tree(root, |_| Err(err.clone())).unwrap_err();
        assert_eq!(failure, err);
    }
}
