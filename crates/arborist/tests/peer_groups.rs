//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! The registry responses below reproduce the peer ranges and versions in
//! registry-mocks/content/isaacs/{peer-dep-conflict-infinite-loop-*,test-peer-looser-than-dev-*}.
use modpkg_arborist::Arborist;
use serde_json::json;

#[test]
fn broad_root_peer_allows_narrower_dev_requirement() {
    let provider = "@isaacs/test-peer-looser-than-dev-a-peer-dep";
    let consumer = "@isaacs/test-peer-looser-than-dev-devdep";
    let root = json!({"name":"@isaacs/test-peer-looser-than-dev","version":"1.0.0","devDependencies":{(consumer):"1"},"peerDependencies":{(provider):">=0"}});
    let tree = Arborist::build_ideal_tree(root, |edge| {
        Ok(if edge.name == consumer {
            json!({"name":consumer,"version":"1.0.1","peerDependencies":{(provider):"1"}})
        } else {
            assert_eq!(edge.name, provider);
            json!({"name":provider,"version":if edge.spec=="1"{"1.0.0"}else{"2.0.0"}})
        })
    })
    .unwrap();
    let root_provider = tree
        .inventory
        .get(&format!("node_modules/{provider}"))
        .unwrap();
    assert_eq!(root_provider.version.as_deref(), Some("1.0.0"));
    assert_eq!(tree.inventory.iter().len(), 3);
    assert_eq!(root_provider.edges_in.len(), 2);
}

fn split_groups(major: u8, hoisted: &str, nested: &str, root_version: &str, nested_version: &str) {
    let name = |n: &str| format!("@isaacs/peer-dep-conflict-infinite-loop-{n}");
    let root = json!({"dependencies":{(name("a")):major.to_string()}});
    let registry = |edge: &modpkg_arborist::Edge| {
        let suffix = edge.name.rsplit_once('-').unwrap().1;
        let manifest = match suffix {
            "a" => {
                let mut dependencies = json!({(name("x")):"",(name("y")):""});
                if major != 4 {
                    dependencies[name("j")] = major.to_string().into();
                }
                json!({"name":edge.name,"version":format!("{major}.0.0"),"dependencies":dependencies})
            }
            "x" | "y" => {
                let range = if suffix == "x" { "1" } else { "2" };
                json!({"name":edge.name,"version":"1.0.0","peerDependencies":{(name("j")):range}})
            }
            "j" => json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)}),
            _ => panic!("{edge:?}"),
        };
        Ok(manifest)
    };
    let tree = Arborist::build_ideal_tree(root.clone(), registry).unwrap();
    // npm/cli 7acc3775 #loadPeerSet and npm/arborist #325. A direct
    // provider conflicts even if placement can separate both groups.
    // Without that request, strict mode can still nest the second peer.
    for force in [false, true] {
        let result = Arborist::new(".")
            .with_strict_peer_deps(true)
            .with_force_peer_deps(force)
            .build_ideal_tree_at(root.clone(), None, &[], registry);
        if !force && major != 4 {
            assert_eq!(result.unwrap_err().code, "ERESOLVE");
        } else {
            let forced = result.unwrap();
            assert_eq!(forced.lockfile_v3().unwrap(), tree.lockfile_v3().unwrap());
        }
    }
    let a = format!("node_modules/{}/", name("a"));
    assert_eq!(tree.inventory.iter().len(), 6);
    assert_eq!(
        tree.inventory.get(a.trim_end_matches('/')).unwrap().version,
        Some(format!("{major}.0.0"))
    );
    for (prefix, consumer, absent, version) in [
        ("", hoisted, nested, root_version),
        (a.as_str(), nested, hoisted, nested_version),
    ] {
        let location = |n: &str| format!("{prefix}node_modules/{}", name(n));
        assert!(tree.inventory.get(&location(absent)).is_none());
        let host = tree.inventory.get(&location(consumer)).unwrap();
        assert_eq!(host.version.as_deref(), Some("1.0.0"));
        assert_eq!(host.edges_out[&name("j")].to, Some(location("j")));
        assert_eq!(
            tree.inventory
                .get(&location("j"))
                .unwrap()
                .version
                .as_deref(),
            Some(version)
        );
    }
    let warnings: Vec<_> = tree.peer_overrides().collect();
    if major == 3 {
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].name, name("j"));
        assert_eq!(warnings[0].spec, "2");
        assert!(warnings[0].from.ends_with(&name("y")));
        let failure = Arborist::new(".")
            .with_strict_peer_deps(true)
            .build_ideal_tree_at(root.clone(), Some(&tree), &[], |e| panic!("{e:?}"))
            .unwrap_err();
        assert_eq!(failure.code, "ERESOLVE");
    } else {
        assert!(warnings.is_empty());
    }
    let replay =
        Arborist::build_ideal_tree_with_lock(root, Some(&tree), |e| panic!("{e:?}")).unwrap();
    assert_eq!(tree.lockfile_v3().unwrap(), replay.lockfile_v3().unwrap());
}

#[test]
fn nest_x_with_j1() {
    split_groups(1, "y", "x", "2.0.0", "1.0.0");
}
#[test]
fn nest_y_with_j2() {
    split_groups(2, "x", "y", "1.0.0", "2.0.0");
}
#[test]
fn nest_y_without_a_direct_provider_request() {
    split_groups(4, "x", "y", "1.0.0", "2.0.0");
}

#[test]
fn nested_explicit_provider_overrides_transitive_peer() {
    split_groups(3, "x", "y", "1.0.0", "3.0.0");
}

#[test]
fn explicit_root_provider_wins_when_parent_also_peers_on_it() {
    let a = "@isaacs/testing-transitive-conflicted-peer-a";
    let b = "@isaacs/testing-transitive-conflicted-peer-b";
    let c = "@isaacs/testing-transitive-conflicted-peer-c";
    let root = json!({"dependencies":{(a):"1",(b):"2"}});
    let build = |strict| {
        Arborist::new(".").with_strict_peer_deps(strict).build_ideal_tree_at(root.clone(),None,&[],|edge|{
        let manifest=match edge.name.as_str(){
            name if name==a=>json!({"name":a,"version":"1.0.0","dependencies":{(c):"1"},"peerDependencies":{(b):"1||2"}}),
            name if name==c=>json!({"name":c,"version":"1.0.0","peerDependencies":{(b):"1"}}),
            name if name==b=>json!({"name":b,"version":format!("{}.0.0",edge.spec)}),
            _=>panic!("{edge:?}"),
        };
        Ok(manifest)
    })
    };
    let tree = build(false).unwrap();
    let expected = format!("node_modules/{a}/node_modules/{c}");
    let overridden = tree.peer_overrides().collect::<Vec<_>>();
    assert_eq!(overridden.len(), 1);
    assert_eq!(overridden[0].from, expected);
    assert_eq!(overridden[0].to, Some(format!("node_modules/{b}")));
    assert_eq!(tree.inventory.iter().len(), 4);
    assert_eq!(build(true).unwrap_err().code, "ERESOLVE");
}

// npm/cli 7acc3775 build-ideal-tree.js, npm/arborist #325 with
// repeated consumers. The first contiguous group keeps the root.
#[test]
fn repeated_consumers_share_the_same_nested_peer_provider() {
    let root = json!({"dependencies":{"a":"1"}});
    for specs in [["1", "2", "2"], ["1", "1", "2"], ["2", "1", "1"]] {
        for strict in [false, true] {
            let names = ["x", "y", "z"];
            let tree = Arborist::new(".")
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    if edge.name == "a" {
                        return Ok(json!({
                            "name":"a","version":"1.0.0",
                            "dependencies":{"x":"1","y":"1","z":"1"}
                        }));
                    }
                    if edge.name == "j" {
                        return Ok(json!({"name":"j","version":format!("{}.0.0",edge.spec)}));
                    }
                    let index = names.iter().position(|name| *name == edge.name).unwrap();
                    Ok(json!({
                        "name":edge.name,"version":"1.0.0","peerDependencies":{"j":specs[index]}
                    }))
                })
                .unwrap();
            assert_eq!(tree.inventory.query("name", Some("j")).count(), 2);
            for (name, spec) in names.into_iter().zip(specs) {
                let prefix = if spec == specs[0] { "" } else { "node_modules/a/" };
                let path = format!("{prefix}node_modules/{name}");
                let node = tree.inventory.get(&path).unwrap();
                let peer = &node.edges_out["j"];
                assert!(tree.edge_valid(peer));
                assert_eq!(peer.to, Some(format!("{prefix}node_modules/j")));
            }
        }
    }
}

// npm/cli 7acc3775 #325. npm 11.21.3 warns on z even when the
// root version would have satisfied it before nesting.
#[test]
fn a_later_sibling_cannot_bypass_the_private_provider() {
    let root = json!({"dependencies":{"a":"1"}});
    for spec in ["1", "3", "4"] {
        for (strict, force) in [(false, false), (true, false), (true, true)] {
            let result = Arborist::new(".")
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    match edge.name.as_str() {
                        "a" => pkg["dependencies"] = json!({"x":"1","y":"1","z":"1"}),
                        "x" => pkg["peerDependencies"] = json!({"j":"1"}),
                        "y" => pkg["peerDependencies"] = json!({"j":"2"}),
                        "z" => pkg["peerDependencies"] = json!({"j":spec}),
                        "j" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                });
            if strict && !force {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let warnings: Vec<_> = tree.peer_overrides().collect();
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0].from, "node_modules/a/node_modules/z");
            assert_eq!(warnings[0].spec, spec);
            assert_eq!(
                warnings[0].to.as_deref(),
                Some("node_modules/a/node_modules/j")
            );
            assert_eq!(tree.inventory.query("name", Some("j")).count(), 2);
        }
    }
}

// npm/cli 7acc3775 #325. The owner's j@1 remains private alongside
// every compatible consumer, even if a consumer sorts before j.
#[test]
fn explicit_parent_provider_splits_interleaved_siblings_by_range() {
    let root = json!({"dependencies":{"a":"1"}});
    for provider in ["j", "zz"] {
        for specs in [["1", "2", "1"], ["2", "1", "2"], ["2", "1", "3"]] {
            let names = ["w", "x", "y"];
            for strict in [false, true] {
                let result = Arborist::new(".")
                    .with_strict_peer_deps(strict)
                    .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let mut pkg = json!({
                            "name":edge.name,"version":format!("{}.0.0",edge.spec)
                        });
                        if edge.name == "a" {
                            pkg["dependencies"] = json!({"w":"1","x":"1","y":"1",(provider):"1"});
                        } else if edge.name != provider {
                            let index = names.iter().position(|name| *name == edge.name).unwrap();
                            pkg["peerDependencies"] = json!({(provider):specs[index]});
                        }
                        Ok(pkg)
                    });
                if strict {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                assert_eq!(tree.inventory.query("name", Some(provider)).count(), 2);
                for (name, spec) in names.into_iter().zip(specs) {
                    let prefix = if spec == "2" { "" } else { "node_modules/a/" };
                    let path = format!("{prefix}node_modules/{name}");
                    let node = tree.inventory.get(&path).unwrap();
                    let peer = &node.edges_out[provider];
                    assert_eq!(tree.edge_valid(peer), spec != "3");
                    assert_eq!(peer.to, Some(format!("{prefix}node_modules/{provider}")));
                }
            }
        }
    }
}

// npm/cli 7acc3775 #325. An installed optional sibling can constrain
// the group, but only a required consumer clears its optional flag.
#[test]
fn optional_siblings_keep_the_installed_private_provider() {
    let root = json!({"dependencies":{"a":"1"}});
    for optional in ["j", "x"] {
        let tree = Arborist::build_ideal_tree(root.clone(), |edge| {
            let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
            match edge.name.as_str() {
                "a" => {
                    let required = if optional == "x" { "j" } else { "x" };
                    pkg["dependencies"] = json!({"w":"1",(required):"1"});
                    pkg["optionalDependencies"] = json!({(optional):"1"});
                }
                "w" => pkg["peerDependencies"] = json!({"j":"2"}),
                "x" => pkg["peerDependencies"] = json!({"j":"3"}),
                "j" => {}
                _ => panic!("{edge:?}"),
            }
            Ok(pkg)
        })
        .unwrap();
        let warnings: Vec<_> = tree.peer_overrides().collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].from, "node_modules/a/node_modules/x");
        let flags = tree.calc_dep_flags(Default::default());
        assert!(!flags["node_modules/a/node_modules/j"].optional);
        assert_eq!(flags["node_modules/a/node_modules/x"].optional, optional == "x");
    }
}

fn sibling_pair(
    arb: Arborist,
    versions: [&str; 2],
    optional: &str,
    declared: bool,
) -> Result<modpkg_arborist::Tree, modpkg_arborist::Error> {
    let root = json!({"dependencies":{"a":"1"}});
    arb.build_ideal_tree_at(root, None, &[], |edge| {
        let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
        if edge.name == "a" {
            pkg["dependencies"] = json!({"w":"1","x":"1"});
            if declared {
                pkg["dependencies"]["j"] = json!("1");
            }
        } else if edge.name != "j" {
            let spec = if edge.name == "w" { versions[0] } else { versions[1] };
            pkg["peerDependencies"] = json!({"j":spec});
            if optional == "both" || edge.name == optional {
                pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
            }
        }
        Ok(pkg)
    })
}

// npm/cli 7acc3775 #loadPeerSet and #325. An optional peer can
// displace the provider without making the strict check fail.
#[test]
fn optional_sibling_peers_constrain_placement_but_not_strictness() {
    for optional in ["w", "x", "both"] {
        for outer in ["w", "x"] {
            for strict in [false, true] {
                let arb = Arborist::new(".").with_strict_peer_deps(strict);
                let specs = if outer == "w" { ["2", "1"] } else { ["1", "2"] };
                let result = sibling_pair(arb, specs, optional, true);
                let advisory = optional == "both" || optional == outer;
                if strict && !advisory {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                let flags = tree.calc_dep_flags(Default::default());
                let slot = "node_modules/j";
                assert_eq!(flags[slot].extraneous, advisory);
                assert_eq!(tree.inventory.get(slot).unwrap().version(), "2.0.0");
                let private = "node_modules/a/node_modules/j";
                assert_eq!(tree.inventory.get(private).unwrap().version(), "1.0.0");
                assert_eq!(tree.peer_overrides().count(), 0);
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. With no parent request, a required
// sibling introduces the optional peer conflict. Two optional peers
// alone do not cause either version to be installed.
#[test]
fn optional_peer_can_displace_its_required_sibling_without_a_parent_request() {
    for optional in ["w", "x", "both"] {
        for strict in [false, true] {
            let arb = Arborist::new(".").with_strict_peer_deps(strict);
            let tree = sibling_pair(arb, ["1", "2"], optional, false).unwrap();
            if optional == "both" {
                assert_eq!(tree.inventory.query("name", Some("j")).count(), 0);
                continue;
            }
            let flags = tree.calc_dep_flags(Default::default());
            let top = "node_modules/j";
            let nested = "node_modules/a/node_modules/j";
            assert!(flags[top].extraneous && flags[top].optional);
            assert!(!flags[nested].extraneous && !flags[nested].optional);
            for name in ["w", "x"] {
                let prefix = if name == optional { "" } else { "node_modules/a/" };
                let path = format!("{prefix}node_modules/{name}");
                let peer = &tree.inventory.get(&path).unwrap().edges_out["j"];
                assert!(tree.edge_valid(peer));
            }
        }
    }
}

// npm/cli 7acc3775 #8726 and #325. Without saving, only the required
// sibling can cause the parent's ordinary provider to move.
#[test]
fn no_save_only_splits_for_required_sibling_peers() {
    for (first, second, required) in [("1", "2", "w"), ("1", "2", "x"), ("2", "3", "x")] {
        for strict in [false, true] {
            let arb = Arborist::new(".")
                .with_save(false)
                .with_strict_peer_deps(strict);
            let optional = if required == "x" { "w" } else { "x" };
            let result = sibling_pair(arb, [first, second], optional, true);
            let split = required == "x";
            if strict && split {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let top = tree.inventory.get("node_modules/j").unwrap();
            let major = if split { second } else { first };
            assert_eq!(top.version(), format!("{major}.0.0"));
            let private = "node_modules/a/node_modules/j";
            assert_eq!(tree.inventory.get(private).is_some(), split);
            assert!(tree.inventory.get("node_modules/x").is_some());
            let inner = "node_modules/a/node_modules/w";
            assert_eq!(tree.inventory.get(inner).is_some(), split);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. Once the outer peer and the
// explicit sibling occupy both slots, an optional peer can still
// trigger a warning or a strict conflict.
#[test]
fn an_optional_peer_with_no_compatible_slot_warns() {
    for optional in ["w", "x", "both"] {
        for (strict, force) in [(false, false), (true, false), (true, true)] {
            let arb = Arborist::new(".")
                .with_force_peer_deps(force)
                .with_strict_peer_deps(strict);
            let result = sibling_pair(arb, ["2", "3"], optional, true);
            if strict && !force {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let warnings: Vec<_> = tree.peer_overrides().collect();
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0].from, "node_modules/a/node_modules/x");
            assert_eq!(warnings[0].spec, "3");
            let flags = tree.calc_dep_flags(Default::default());
            assert_eq!(flags["node_modules/j"].extraneous, optional != "x");
        }
    }
}
