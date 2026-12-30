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
                let prefix = if spec == specs[0] {
                    ""
                } else {
                    "node_modules/a/"
                };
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
        assert_eq!(
            flags["node_modules/a/node_modules/x"].optional,
            optional == "x"
        );
    }
}

fn sibling_pair(
    arb: &Arborist,
    versions: [&str; 2],
    optional: &str,
    declared: bool,
) -> Result<modpkg_arborist::Tree, modpkg_arborist::Error> {
    sibling_pair_with_children(arb, versions, optional, declared, &[])
}

fn sibling_pair_with_children(
    arb: &Arborist,
    versions: [&str; 2],
    optional: &str,
    declared: bool,
    optional_children: &[&str],
) -> Result<modpkg_arborist::Tree, modpkg_arborist::Error> {
    let root = json!({"dependencies":{"a":"1"}});
    arb.build_ideal_tree_at(root, None, &[], |edge| {
        let mut pkg = json!({
            "name":edge.name,"version":format!("{}.0.0",edge.spec),
            "resolved":format!("https://registry.example/{}-{}.tgz",edge.name,edge.spec),
            "integrity":"sha512-fixture"
        });
        if edge.name == "a" {
            for child in ["w", "x"] {
                let key = if optional_children.contains(&child) {
                    "optionalDependencies"
                } else {
                    "dependencies"
                };
                pkg[key][child] = json!("1");
            }
            if declared {
                pkg["dependencies"]["j"] = json!("1");
            }
        } else if edge.name != "j" {
            let spec = if edge.name == "w" {
                versions[0]
            } else {
                versions[1]
            };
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
                let result = sibling_pair(&arb, specs, optional, true);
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
            let tree = sibling_pair(&arb, ["1", "2"], optional, false).unwrap();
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
                let prefix = if name == optional {
                    ""
                } else {
                    "node_modules/a/"
                };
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
            let result = sibling_pair(&arb, [first, second], optional, true);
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
            let result = sibling_pair(&arb, ["2", "3"], optional, true);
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

// npm/cli 7acc3775 #loadPeerSet. One optional group and one
// disjoint required group can each share a provider across siblings.
#[test]
fn separate_missing_peer_groups_share_one_provider_per_range() {
    let root = json!({"dependencies":{"a":"1"}});
    for (advisory, displaced) in [
        ("y", "y"),
        ("wx", "wx"),
        ("x", "x"),
        ("wx", "w"),
        ("wx", "x"),
        ("wy", "y"),
        ("xy", "x"),
    ] {
        for strict in [false, true] {
            let tree = Arborist::new(".")
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    if edge.name == "a" {
                        pkg["dependencies"] = json!({"w":"1","x":"1","y":"1"});
                    } else if edge.name != "j" {
                        let spec = if displaced.contains(edge.name.as_str()) {
                            "1"
                        } else {
                            "2"
                        };
                        pkg["peerDependencies"] = json!({"j":spec});
                        if advisory.contains(edge.name.as_str()) {
                            pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                        }
                    }
                    Ok(pkg)
                })
                .unwrap();
            let outer = tree.inventory.get("node_modules/j").unwrap();
            let inner = tree.inventory.get("node_modules/a/node_modules/j").unwrap();
            assert_eq!(outer.edges_in.len(), displaced.len());
            assert_eq!(inner.edges_in.len(), 3 - displaced.len());
            assert_eq!(outer.version(), "1.0.0");
            assert_eq!(inner.version(), "2.0.0");
            assert_eq!(tree.peer_overrides().count(), 0);
        }
    }
}

// npm/cli 7acc3775 #325. Ordinary children queued on the provider
// or either consumer are resolved relative to the final parent.
#[test]
fn nested_peer_groups_rebase_unplaced_children() {
    let root = json!({"dependencies":{"a":"1"}});
    for parent in ["j", "w", "x"] {
        let tree = Arborist::build_ideal_tree(root.clone(), |edge| {
            let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
            if edge.name == parent && edge.spec == "1" {
                pkg["dependencies"] = json!({"d":"1"});
            }
            match edge.name.as_str() {
                "a" => pkg["dependencies"] = json!({"w":"1","x":"1","j":"1"}),
                "w" => pkg["peerDependencies"] = json!({"j":"1"}),
                "x" => pkg["peerDependencies"] = json!({"j":"2"}),
                "j" | "d" => {}
                _ => panic!("{edge:?}"),
            }
            Ok(pkg)
        })
        .unwrap();
        let prefix = if parent == "x" { "" } else { "node_modules/a/" };
        let location = format!("{prefix}node_modules/{parent}");
        let child = &tree.inventory.get(&location).unwrap().edges_out["d"];
        assert_eq!(child.from, location);
        assert_eq!(child.to.as_deref(), Some("node_modules/d"));
        assert_eq!(tree.inventory.query("name", Some("j")).count(), 2);
        assert_eq!(tree.peer_overrides().count(), 0);
    }
}

// npm/cli 7acc3775 #loadPeerSet, reify.js and shrinkwrap.js. Compare
// the public lock with the installed files and hidden lock under omit.
#[test]
fn split_missing_peers_are_omitted_only_from_the_installed_tree() {
    use modpkg_arborist::{Flags, ReifyOptions};
    use std::fs;

    // npm 11.21.3 keeps the private peer in the public lock under
    // every strategy. Only hoisting adds an advisory outer copy.
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};
    for (strategy, advisory) in [
        (Hoisted, "w"),
        (Hoisted, "x"),
        (Nested, "w"),
        (Nested, ""),
        (Shallow, "w"),
        (Shallow, ""),
    ] {
        for (optional, peer) in [(false, false), (true, false), (false, true)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path();
            let arb = Arborist::new(path).with_install_strategy(strategy);
            let tree = sibling_pair(&arb, ["1", "2"], advisory, false).unwrap();
            let root = tree.root().unwrap().package.clone();
            fs::write(path.join("package.json"), root.to_string()).unwrap();
            let public = tree.lockfile_v3().unwrap();
            let top = "node_modules/j";
            let private = "node_modules/a/node_modules/j";
            if strategy == Hoisted {
                assert_eq!(public["packages"][top]["extraneous"], true);
            } else {
                assert!(public["packages"].get(top).is_none());
            }
            assert_eq!(public["packages"][private]["peer"], true);
            let options = ReifyOptions {
                omit: Flags {
                    optional,
                    peer,
                    ..Default::default()
                },
                ..Default::default()
            };
            let install = |ideal| {
                arb.reify_tree(ideal, options, |node, dest| {
                    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
                    Ok(())
                })
                .unwrap();
                let bytes = fs::read(path.join("node_modules/.package-lock.json")).unwrap();
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
            };
            // npm 11.21.3 prunes an extraneous outer slot without
            // lookups. A private conflict retries the unsatisfied range.
            let lock = modpkg_arborist::Shrinkwrap::from_json(public.clone()).unwrap();
            let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let check = |hidden: serde_json::Value, keep_top| {
                for (slot, kept) in [(top, keep_top), (private, !peer)] {
                    assert_eq!(path.join(slot).join("package.json").is_file(), kept);
                    let record = hidden["packages"].get(slot);
                    assert_eq!(record, kept.then_some(&public["packages"][slot]));
                }
            };
            check(install(tree), strategy == Hoisted && !optional && !peer);
            let mut lookups = Vec::new();
            let next = arb
                .build_ideal_tree_at(root, Some(&prior), &[], |edge| {
                    assert_eq!(edge.name, "j");
                    lookups.push(edge.spec.clone());
                    Ok(json!({"name":"j","version":format!("{}.0.0",edge.spec)}))
                })
                .unwrap();
            if strategy == Hoisted {
                assert!(lookups.is_empty());
            } else {
                assert_eq!(lookups, [if advisory == "w" { "1" } else { "2" }]);
            }
            let saved = next.lockfile_v3().unwrap();
            assert!(saved["packages"].get(top).is_none());
            assert_eq!(saved["packages"][private]["peer"], true);
            check(install(next), false);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. A broad parent request can share
// a narrower peer pin even when the first registry answer was newer.
#[test]
fn a_broad_sibling_request_is_refined_to_the_cached_peer_manifest() {
    let root = json!({"dependencies":{"a":"1"}});
    for provider in ["j", "zz"] {
        for (strict, save, optional) in [
            (false, true, false),
            (true, true, false),
            (false, true, true),
            (true, true, true),
            (false, false, true),
            (true, false, true),
        ] {
            let mut lookups = 0;
            let tree = Arborist::new(".")
                .with_save(save)
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    if edge.name == "a" {
                        pkg["dependencies"] = json!({"w":"1","x":"1",(provider):"*"});
                    } else if edge.name == provider {
                        if edge.spec == "*" {
                            pkg["version"] = json!("2.0.0");
                        } else {
                            lookups += 1;
                        }
                    } else {
                        pkg["peerDependencies"] = json!({(provider):"1"});
                        if optional {
                            pkg["peerDependenciesMeta"] = json!({(provider):{"optional":true}});
                        }
                    }
                    Ok(pkg)
                })
                .unwrap();
            assert_eq!(lookups, 1);
            assert_eq!(tree.inventory.query("name", Some(provider)).count(), 1);
            let slot = format!("node_modules/{provider}");
            let pin = tree.inventory.get(&slot).unwrap();
            assert_eq!(pin.version(), "1.0.0");
            assert_eq!(pin.edges_in.len(), 3);
            assert!(!tree.calc_dep_flags(Default::default())[slot.as_str()].peer);
            assert_eq!(tree.peer_overrides().count(), 0);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. If both peers satisfy the parent,
// strict mode allows the split and queue order chooses the outer slot.
#[test]
fn broad_parent_can_share_either_disjoint_peer() {
    let root = json!({"dependencies":{"a":"1"}});
    // npm 11.21.3 can replace the initial j@2 in both slots.
    for demand in ["*", "1 || 2", "1 || 2 || 3"] {
        for (first, second) in [("1", "2"), ("2", "1"), ("1", "3"), ("3", "1")] {
            if demand == "1 || 2" && (first == "3" || second == "3") {
                continue;
            }
            for strict in [false, true] {
                let tree = Arborist::new(".")
                    .with_strict_peer_deps(strict)
                    .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => pkg["dependencies"] = json!({"w":"1","x":"1","j":demand}),
                            "w" => pkg["peerDependencies"] = json!({"j":first}),
                            "x" => pkg["peerDependencies"] = json!({"j":second}),
                            "j" if edge.spec == "3" => pkg["version"] = json!("3.0.0"),
                            "j" if edge.spec != "1" => pkg["version"] = json!("2.0.0"),
                            "j" => {}
                            _ => panic!("{edge:?}"),
                        }
                        Ok(pkg)
                    })
                    .unwrap();
                let flags = tree.calc_dep_flags(Default::default());
                let top = "node_modules/j";
                let nested = "node_modules/a/node_modules/j";
                for (slot, major) in [(top, first), (nested, second)] {
                    let node = tree.inventory.get(slot).unwrap();
                    assert_eq!(node.version(), format!("{major}.0.0"));
                }
                assert!(flags[top].peer && !flags[nested].peer);
                assert_eq!(tree.peer_overrides().count(), 0);
            }
        }
    }
}

fn broad_groups(
    strict: bool,
    provider: &str,
    specs: [&str; 4],
) -> Result<modpkg_arborist::Tree, modpkg_arborist::Error> {
    let root = json!({"dependencies":{"a":"1"}});
    Arborist::new(".")
        .with_strict_peer_deps(strict)
        .build_ideal_tree_at(root, None, &[], |edge| {
            let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
            if edge.name == "a" {
                pkg["dependencies"] = json!({"w":"1","x":"1","y":"1","z":"1",(provider):"*"});
            } else if edge.name == provider {
                let v = if edge.spec == "*" { "2" } else { &edge.spec };
                pkg["version"] = json!(format!("{v}.0.0"));
            } else {
                let index = ["w", "x", "y", "z"]
                    .iter()
                    .position(|&name| name == edge.name)
                    .unwrap();
                pkg["peerDependencies"] = json!({(provider):specs[index]});
            }
            Ok(pkg)
        })
}

// npm/cli 7acc3775 #325 and #loadPeerSet. A run of matching
// peers shares a slot regardless of the provider's queue position.
#[test]
fn broad_parent_keeps_contiguous_peer_groups_together() {
    for specs in [
        ["1", "1", "1", "2"],
        ["2", "1", "1", "1"],
        ["3", "3", "1", "1"],
        ["1", "3", "3", "3"],
    ] {
        for provider in ["j", "zz"] {
            for strict in [false, true] {
                let tree = broad_groups(strict, provider, specs).unwrap();
                let flags = tree.calc_dep_flags(Default::default());
                for (name, spec) in ["w", "x", "y", "z"].into_iter().zip(specs) {
                    let top = spec == specs[0];
                    let prefix = if top { "" } else { "node_modules/a/" };
                    let consumer = format!("{prefix}node_modules/{name}");
                    let host = format!("{prefix}node_modules/{provider}");
                    let edge = &tree.inventory.get(&consumer).unwrap().edges_out[provider];
                    assert_eq!(edge.to.as_deref(), Some(host.as_str()));
                    assert!(tree.edge_valid(edge));
                    assert_eq!(flags[host.as_str()].peer, top);
                }
                assert_eq!(tree.peer_overrides().count(), 0);
            }
        }
    }
}

// npm/cli 7acc3775 #325. A broad parent can accept both versions,
// but a later consumer still sees the private provider after the split.
#[test]
fn repeated_outer_range_cannot_displace_a_private_peer() {
    for specs in [
        ["1", "1", "2", "1"],
        ["1", "2", "1", "2"],
        ["1", "2", "3", "1"],
        ["1", "3", "1", "3"],
        ["2", "1", "3", "2"],
    ] {
        for provider in ["j", "zz"] {
            let err = broad_groups(true, provider, specs).unwrap_err();
            assert_eq!(err.code, "ERESOLVE");
            let tree = broad_groups(false, provider, specs).unwrap();
            let private = format!("node_modules/a/node_modules/{provider}");
            let inner = if specs[1] == specs[0] {
                specs[2]
            } else {
                specs[1]
            };
            let expected = specs[2..].iter().filter(|&&spec| spec != inner).count();
            let host = tree.inventory.get(&private).unwrap();
            assert_eq!(host.version(), format!("{inner}.0.0"));
            assert_eq!(tree.peer_overrides().count(), expected);
            for edge in tree.peer_overrides() {
                assert_eq!(edge.to.as_deref(), Some(private.as_str()));
                assert!(!tree.edge_valid(edge));
            }
        }
    }
}

// npm/cli 7acc3775 place-dep.js. Neither depth limit permits the
// consumer to escape a conflicting direct dependency at its last slot.
#[test]
fn depth_limits_preserve_the_owners_peer_provider() {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    for (strategy, entry) in [(Shallow, "a"), (Nested, "a"), (Nested, "b")] {
        for (strict, force) in [(false, false), (true, false), (true, true)] {
            let root = json!({"dependencies":{(entry):"1"}});
            let result = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force)
                .build_ideal_tree_at(root, None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    match edge.name.as_str() {
                        "b" => pkg["dependencies"] = json!({"a":"1"}),
                        "a" => pkg["dependencies"] = json!({"j":"1","w":"1","x":"1"}),
                        "w" => pkg["peerDependencies"] = json!({"j":"2"}),
                        "x" => pkg["peerDependencies"] = json!({"j":"3"}),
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
            let prefix = if entry == "b" { "node_modules/b/" } else { "" };
            let slot = format!("{prefix}node_modules/a/node_modules/j");
            assert_eq!(tree.inventory.get(&slot).unwrap().version(), "1.0.0");
            assert_eq!(tree.peer_overrides().count(), 2);
            for edge in tree.peer_overrides() {
                assert_eq!(edge.to.as_deref(), Some(slot.as_str()));
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and #8726. Once installed, an
// optional peer can conflict even on replay. --no-save leaves it alone.
#[test]
fn private_optional_peer_rechecks_its_present_provider() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    let manifest = |edge: &modpkg_arborist::Edge| {
        Ok(match edge.name.as_str() {
            "a" => json!({"name":"a","version":"1.0.0","dependencies":{"j":"1","w":"1"}}),
            "j" => json!({"name":"j","version":"1.0.0"}),
            "w" => json!({
                "name":"w","version":"1.0.0","peerDependencies":{"j":"2"},
                "peerDependenciesMeta":{"j":{"optional":true}}
            }),
            _ => panic!("{edge:?}"),
        })
    };
    for strategy in [Nested, Shallow] {
        let arb = Arborist::new(".").with_install_strategy(strategy);
        let tree = arb
            .build_ideal_tree_at(root.clone(), None, &[], manifest)
            .unwrap();
        let slot = "node_modules/a/node_modules/j";
        let warning = tree.peer_overrides().next().unwrap();
        assert_eq!(warning.to.as_deref(), Some(slot));
        let lock = modpkg_arborist::Shrinkwrap::from_json(tree.lockfile_v3().unwrap()).unwrap();
        let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for replay in [strategy, Hoisted] {
            let strict = Arborist::new(".")
                .with_install_strategy(replay)
                .with_strict_peer_deps(true);
            let err = strict
                .build_ideal_tree_at(root.clone(), Some(&prior), &[], |edge| {
                    assert_eq!(edge.spec, "2");
                    Ok(json!({"name":"j","version":"2.0.0"}))
                })
                .unwrap_err();
            assert_eq!(err.code, "ERESOLVE");
        }
        let missing = arb
            .build_ideal_tree_at(root.clone(), Some(&prior), &[], |edge| {
                assert_eq!(edge.spec, "2");
                Err(modpkg_arborist::Error::new("ENOTCACHED", "offline"))
            })
            .unwrap_err();
        assert_eq!(missing.code, "ENOTCACHED");
        let unsaved = arb
            .with_strict_peer_deps(true)
            .with_save(false)
            .build_ideal_tree_at(root.clone(), None, &[], manifest)
            .unwrap();
        assert_eq!(unsaved.peer_overrides().count(), 0);
        assert!(unsaved.inventory.get(slot).is_some());
    }
}

// npm/cli 7acc3775 #325, npm 11.21.3 nested and shallow. The
// first consumer anchors the only slot when the parent has no pin.
#[test]
fn depth_limited_missing_provider_uses_the_first_peer_on_replay() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    let slot = "node_modules/a/node_modules/j";
    for strategy in [Nested, Shallow] {
        let arb = Arborist::new(".").with_install_strategy(strategy);
        for specs in [["1", "2"], ["2", "1"]] {
            let tree = sibling_pair(&arb, specs, "", false).unwrap();
            let host = tree.inventory.get(slot).unwrap();
            assert_eq!(host.version(), format!("{}.0.0", specs[0]));
            assert!(tree.calc_dep_flags(Default::default())[slot].peer);
            let warning = tree.peer_overrides().next().unwrap();
            assert_eq!(warning.from, "node_modules/a/node_modules/x");
            assert_eq!(warning.to.as_deref(), Some(slot));

            let lock = modpkg_arborist::Shrinkwrap::from_json(tree.lockfile_v3().unwrap()).unwrap();
            let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            for strict in [false, true] {
                let result = Arborist::new(".")
                    .with_install_strategy(Hoisted)
                    .with_strict_peer_deps(strict)
                    .build_ideal_tree_at(root.clone(), Some(&prior), &[], |edge| {
                        assert_eq!(edge.spec, specs[1]);
                        Ok(json!({"name":"j","version":format!("{}.0.0",edge.spec)}))
                    });
                if strict {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                } else {
                    let next = result.unwrap();
                    assert_eq!(next.inventory.get(slot).unwrap().version(), host.version());
                    assert_eq!(next.peer_overrides().count(), 1);
                }
            }
        }
    }
}

// npm/cli 7acc3775 #8726. The required sibling selects the private
// provider even when the first peer in queue order was optional.
#[test]
fn private_required_peer_precedes_optional_sibling_in_either_order() {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    for strategy in [Shallow, Nested] {
        for (optional, version) in [("w", "2.0.0"), ("x", "1.0.0")] {
            for (strict, save) in [(false, true), (true, true), (true, false)] {
                let arb = Arborist::new(".")
                    .with_install_strategy(strategy)
                    .with_strict_peer_deps(strict)
                    .with_save(save);
                let result = sibling_pair(&arb, ["1", "2"], optional, false);
                if strict && save {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                let provider = "node_modules/a/node_modules/j";
                let path = format!("node_modules/a/node_modules/{optional}");
                let peer = &tree.inventory.get(&path).unwrap().edges_out["j"];
                assert!(!tree.edge_valid(peer));
                assert_eq!(peer.to.as_deref(), Some(provider));
                assert_eq!(tree.inventory.get(provider).unwrap().version(), version);
                assert_eq!(tree.peer_overrides().count(), usize::from(save));
            }
        }
    }
}

// npm/cli 7acc3775 #325 with --install-strategy=nested. The
// anchor's own child must survive both peer placement and the later
// ordinary dependency pass, even two levels below the project.
#[test]
fn deep_private_peer_keeps_its_consumers_ordinary_child() {
    for strict in [false, true] {
        let result = Arborist::new(".")
            .with_install_strategy(modpkg_arborist::InstallStrategy::Nested)
            .with_strict_peer_deps(strict)
            .build_ideal_tree_at(json!({"dependencies":{"b":"1"}}), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "b" => pkg["dependencies"] = json!({"a":"1"}),
                    "a" => pkg["dependencies"] = json!({"w":"1","x":"1"}),
                    "w" => {
                        pkg["peerDependencies"] = json!({"j":"1"});
                        pkg["dependencies"] = json!({"child":"1"});
                    }
                    "x" => pkg["peerDependencies"] = json!({"j":"2"}),
                    "j" | "child" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            });
        if strict {
            assert_eq!(result.unwrap_err().code, "ERESOLVE");
            continue;
        }
        let tree = result.unwrap();
        let prefix = "node_modules/b/node_modules/a/node_modules";
        let child = format!("{prefix}/w/node_modules/child");
        assert!(tree.inventory.get(&child).is_some());
        let peer = tree.peer_overrides().next().unwrap();
        assert_eq!(peer.from, format!("{prefix}/x"));
        assert_eq!(peer.to, Some(format!("{prefix}/j")));
    }
}

// npm/cli 7acc3775 #loadPeerSet. A broad parent with a single
// eligible slot takes the first required peer, even if a later
// sibling could have used the registry's original answer.
#[test]
fn private_broad_parent_narrows_before_later_peers_are_checked() {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    for strategy in [Nested, Shallow] {
        for name in ["j", "zz"] {
            for (first, second) in [("1", "1"), ("1", "2"), ("2", "1"), ("3", "1")] {
                for strict in [false, true] {
                    let arb = Arborist::new(".")
                        .with_install_strategy(strategy)
                        .with_strict_peer_deps(strict);
                    let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => pkg["dependencies"] = json!({"w":"1","x":"1",(name):"*"}),
                            "w" => pkg["peerDependencies"] = json!({(name):first}),
                            "x" => pkg["peerDependencies"] = json!({(name):second}),
                            _ => {
                                let v = if edge.spec == "*" { "2" } else { &edge.spec };
                                pkg["version"] = json!(format!("{v}.0.0"));
                            }
                        }
                        Ok(pkg)
                    });
                    if strict && first != second {
                        assert_eq!(result.unwrap_err().code, "ERESOLVE");
                        continue;
                    }
                    let tree = result.unwrap();
                    let slot = format!("node_modules/a/node_modules/{name}");
                    let host = tree.inventory.get(&slot).unwrap();
                    assert_eq!(host.version(), format!("{first}.0.0"));
                    assert!(!tree.calc_dep_flags(Default::default())[slot.as_str()].peer);
                    assert_eq!(tree.peer_overrides().count(), usize::from(first != second));
                }
            }
        }
    }
}

// npm/cli 7acc3775 #fetchManifest. Replay requests each conflicting
// range once, while keeping both invalid edges visible to diagnostics.
#[test]
fn private_peer_replay_shares_a_manifest_by_range() {
    let arb = Arborist::new(".").with_install_strategy(modpkg_arborist::InstallStrategy::Nested);
    let root = json!({"dependencies":{"a":"1"}});
    for last in ["2", "3"] {
        let tree = arb
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "a" => pkg["dependencies"] = json!({"w":"1","x":"1","y":"1"}),
                    "w" => pkg["peerDependencies"] = json!({"j":"1"}),
                    "x" => pkg["peerDependencies"] = json!({"j":"2"}),
                    "y" => pkg["peerDependencies"] = json!({"j":last}),
                    "j" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            })
            .unwrap();
        let lock = modpkg_arborist::Shrinkwrap::from_json(tree.lockfile_v3().unwrap()).unwrap();
        let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let mut calls = Vec::new();
        let replay = arb
            .build_ideal_tree_at(root.clone(), Some(&prior), &[], |edge| {
                calls.push(format!("{}@{}", edge.name, edge.spec));
                Ok(json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)}))
            })
            .unwrap();
        if last == "2" {
            assert_eq!(calls, ["j@2"]);
        } else {
            assert_eq!(calls, ["j@2", "j@3"]);
        }
        assert_eq!(replay.peer_overrides().count(), 2);
    }
}

fn overlapping_peers(
    arb: &Arborist,
    name: &str,
    owner: &str,
    peer: &str,
    initial: &str,
    selected: &str,
) -> Result<modpkg_arborist::Tree, modpkg_arborist::Error> {
    let root = json!({"dependencies":{"a":"1"}});
    arb.build_ideal_tree_at(root, None, &[], |edge| {
        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
        match edge.name.as_str() {
            "a" => pkg["dependencies"] = json!({"w":"1",(name):owner}),
            "w" => pkg["peerDependencies"] = json!({(name):peer}),
            _ => {
                assert_eq!(edge.name, name);
                let v = if edge.spec == owner {
                    initial
                } else {
                    selected
                };
                pkg["version"] = json!(format!("{v}.0.0"));
            }
        }
        Ok(pkg)
    })
}

// npm/cli 7acc3775 #loadPeerSet and place-dep.js compare the resolved
// manifests. If neither can satisfy both ranges, hoisting permits a split.
// With only one eligible slot the explicit pin takes precedence.
#[test]
fn overlapping_ranges_split_only_when_neither_selection_is_shared() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for (owner, peer, initial, selected) in [
        (">=2", "<3", "3", "2"),
        ("1 || 2", ">=2", "1", "2"),
        (">=2", "<3", "3", "1"),
        ("1 || 2", ">=2", "1", "3"),
    ] {
        let conflict = selected != "2";
        for strategy in [Hoisted, Nested, Shallow] {
            for (strict, force) in [(false, false), (true, false), (true, true)] {
                let arb = Arborist::new(".")
                    .with_install_strategy(strategy)
                    .with_strict_peer_deps(strict)
                    .with_force_peer_deps(force);
                for name in ["j", "zz"] {
                    let result = overlapping_peers(&arb, name, owner, peer, initial, selected);
                    if strict && !force && conflict {
                        assert_eq!(result.unwrap_err().code, "ERESOLVE");
                        continue;
                    }
                    let tree = result.unwrap();
                    let outer = format!("node_modules/{name}");
                    let private = format!("node_modules/a/node_modules/{name}");
                    let flags = tree.calc_dep_flags(Default::default());
                    if strategy == Hoisted {
                        let host = tree.inventory.get(&outer).unwrap();
                        assert_eq!(host.version(), format!("{selected}.0.0"));
                        assert_eq!(flags[outer.as_str()].peer, conflict);
                    } else {
                        assert!(tree.inventory.get(&outer).is_none());
                    }
                    if strategy != Hoisted || conflict {
                        let v = if conflict { initial } else { selected };
                        let nested = tree.inventory.get(&private).unwrap();
                        assert_eq!(nested.version(), format!("{v}.0.0"));
                        assert!(!flags[private.as_str()].peer);
                    } else {
                        assert!(tree.inventory.get(&private).is_none());
                    }
                    let warnings: Vec<_> = tree.peer_overrides().collect();
                    if strategy != Hoisted && conflict {
                        assert_eq!(warnings.len(), 1);
                        assert_eq!(warnings[0].to.as_deref(), Some(private.as_str()));
                    } else {
                        assert!(warnings.is_empty());
                    }
                }
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and calc-dep-flags.js. An installed
// optional pin is still a provider, and even an invalid required peer
// clears its optional flag when the consumer itself is required.
#[test]
fn depth_limited_optional_siblings_keep_their_actual_dependency_flags() {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    for strategy in [Nested, Shallow] {
        for optional in ["j", "w", "both"] {
            for (strict, advisory) in [(false, false), (true, false), (false, true), (true, true)] {
                let result = Arborist::new(".")
                    .with_install_strategy(strategy)
                    .with_strict_peer_deps(strict)
                    .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let version = format!("{}.0.0", edge.spec);
                        let mut pkg = json!({"name":edge.name,"version":version});
                        if edge.name == "a" {
                            for name in ["j", "w"] {
                                let field = if optional == name || optional == "both" {
                                    "optionalDependencies"
                                } else {
                                    "dependencies"
                                };
                                pkg[field][name] = json!("1");
                            }
                        } else if edge.name == "w" {
                            pkg["peerDependencies"] = json!({"j":"2"});
                            if advisory {
                                pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                            }
                        }
                        Ok(pkg)
                    });
                if strict {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                let flags = tree.calc_dep_flags(Default::default());
                let host_optional = optional == "both" || advisory && optional == "j";
                assert_eq!(
                    flags["node_modules/a/node_modules/j"].optional,
                    host_optional
                );
                assert_eq!(
                    flags["node_modules/a/node_modules/w"].optional,
                    optional != "j"
                );
                assert_eq!(tree.peer_overrides().count(), 1);
            }
        }
    }
}

// npm/cli 7acc3775 #325. A present optional consumer can anchor the
// root or private provider, or be the sibling left with a conflict.
#[test]
fn optional_consumers_participate_in_sibling_peer_placement() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    for strategy in [Hoisted, Shallow, Nested] {
        for optional in ["w", "x", "y"] {
            for strict in [false, true] {
                let arb = Arborist::new(".")
                    .with_install_strategy(strategy)
                    .with_strict_peer_deps(strict);
                let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    if edge.name == "a" {
                        for name in ["w", "x", "y"] {
                            let key = if optional == name {
                                "optionalDependencies"
                            } else {
                                "dependencies"
                            };
                            pkg[key][name] = json!("1");
                        }
                    } else if edge.name != "j" {
                        let major = match edge.name.as_str() {
                            "w" => "1",
                            "x" => "2",
                            _ => "3",
                        };
                        pkg["peerDependencies"] = json!({"j":major});
                    }
                    Ok(pkg)
                });
                if strict {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                let flags = tree.calc_dep_flags(Default::default());
                let private = "node_modules/a/node_modules/j";
                assert!(flags[private].peer && !flags[private].optional);
                let host = tree.inventory.get(private).unwrap();
                if strategy == Hoisted {
                    assert_eq!(host.version(), "2.0.0");
                    assert_eq!(flags["node_modules/j"].optional, optional == "w");
                    assert_eq!(tree.peer_overrides().count(), 1);
                } else {
                    assert_eq!(host.version(), "1.0.0");
                    assert_eq!(tree.peer_overrides().count(), 2);
                }
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. A present broad optional dependency
// can be narrowed just like a required one without losing its flags.
#[test]
fn a_broad_optional_pin_can_share_the_selected_peer() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    for strategy in [Hoisted, Nested, Shallow] {
        let prefix = if strategy == Hoisted {
            ""
        } else {
            "node_modules/a/"
        };
        let slot = format!("{prefix}node_modules/j");
        for optional in ["j", "w", "both"] {
            for (advisory, save) in [(false, true), (true, true), (true, false)] {
                let arb = Arborist::new(".")
                    .with_save(save)
                    .with_install_strategy(strategy)
                    .with_strict_peer_deps(true);
                let tree = arb
                    .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        if edge.name == "a" {
                            for (name, spec) in [("j", "*"), ("w", "1")] {
                                let field = if optional == name || optional == "both" {
                                    "optionalDependencies"
                                } else {
                                    "dependencies"
                                };
                                pkg[field][name] = json!(spec);
                            }
                        } else if edge.name == "w" {
                            pkg["peerDependencies"] = json!({"j":"2"});
                            if advisory {
                                pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                            }
                        } else if edge.spec == "2" {
                            pkg["version"] = json!("2.0.0");
                        }
                        Ok(pkg)
                    })
                    .unwrap();
                assert_eq!(tree.inventory.get(&slot).unwrap().version(), "2.0.0");
                assert_eq!(tree.inventory.query("name", Some("j")).count(), 1);
                let flags = tree.calc_dep_flags(Default::default());
                let expected = optional == "both" || advisory && optional == "j";
                assert_eq!(flags[slot.as_str()].optional, expected);
                assert!(!flags[slot.as_str()].peer);
                assert_eq!(tree.peer_overrides().count(), 0);
            }
        }
    }
}

// npm/cli 7acc3775 calc-dep-flags.js and reify.js. The required
// consumer keeps a nested provider even if its peer range is invalid
// and the original consumer is omitted from disk.
#[test]
fn omitted_consumers_only_remove_exclusively_optional_peer_providers() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested};
    use modpkg_arborist::{Flags, ReifyOptions};
    use std::fs;

    for strategy in [Hoisted, Nested] {
        for children in [&["w"][..], &["x"][..], &["w", "x"][..]] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path();
            let arb = Arborist::new(path).with_install_strategy(strategy);
            let tree = sibling_pair_with_children(&arb, ["1", "2"], "", false, children).unwrap();
            let root = tree.root().unwrap().package.to_string();
            fs::write(path.join("package.json"), root).unwrap();
            let public = tree.lockfile_v3().unwrap();
            let opts = ReifyOptions {
                omit: Flags {
                    optional: true,
                    ..Default::default()
                },
                ..Default::default()
            };
            arb.reify_tree(tree, opts, |node, dest| {
                fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
            let bytes = fs::read(path.join("node_modules/.package-lock.json")).unwrap();
            let hidden: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let outer = "node_modules/j";
            let private = "node_modules/a/node_modules/j";
            let check = |slot: &str, version: &str, omitted: bool| {
                let entry = &public["packages"][slot];
                assert_eq!(entry["version"], version);
                assert_eq!(entry["peer"], true);
                assert_eq!(entry["optional"] == true, omitted);
                assert_eq!(hidden["packages"].get(slot), (!omitted).then_some(entry));
                assert_eq!(path.join(slot).join("package.json").is_file(), !omitted);
            };
            if strategy == Hoisted {
                check(outer, "1.0.0", children.contains(&"w"));
                check(private, "2.0.0", children.contains(&"x"));
            } else {
                assert!(public["packages"].get(outer).is_none());
                check(private, "1.0.0", children.len() == 2);
            }
        }
    }
}

// npm/cli 7acc3775 #325 and #8726. A displaced advisory version
// remains extraneous even when a later required sibling wanted it.
// That sibling must see the private provider before the strict check.
#[test]
fn optional_peer_displacement_leaves_one_private_provider() {
    let root = json!({"dependencies":{"a":"1"}});
    for (advisory, specs, inner, conflict) in [
        ("w", ["1", "2", "1"], "2", "y"),
        ("x", ["1", "2", "2"], "1", "y"),
        ("y", ["1", "2", "2"], "1", "x"),
        ("w", ["1", "2", "3"], "3", "x"),
        ("x", ["1", "2", "3"], "3", "w"),
        ("y", ["1", "2", "3"], "2", "w"),
    ] {
        for (strict, force, save) in [
            (false, false, true),
            (true, false, true),
            (true, true, true),
            (true, false, false),
        ] {
            let arb = Arborist::new(".")
                .with_save(save)
                .with_force_peer_deps(force)
                .with_strict_peer_deps(strict);
            let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                if edge.name == "a" {
                    pkg["dependencies"] = json!({"w":"1","x":"1","y":"1"});
                } else if edge.name != "j" {
                    let index = ["w", "x", "y"]
                        .iter()
                        .position(|&name| name == edge.name)
                        .unwrap();
                    pkg["peerDependencies"] = json!({"j":specs[index]});
                    if edge.name == advisory {
                        pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                    }
                }
                Ok(pkg)
            });
            if strict && !force && save {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let flags = tree.calc_dep_flags(Default::default());
            if !save {
                // #8726 leaves the advisory consumer invalid instead of
                // displacing the first required peer from the outer slot.
                let path = format!("node_modules/{advisory}");
                let edge = &tree.inventory.get(&path).unwrap().edges_out["j"];
                assert!(!tree.edge_valid(edge));
                assert!(!flags["node_modules/j"].extraneous);
                for (index, (_, spec)) in ["w", "x", "y"]
                    .into_iter()
                    .zip(specs)
                    .filter(|(name, _)| *name != advisory)
                    .enumerate()
                {
                    let prefix = if index == 0 { "" } else { "node_modules/a/" };
                    let slot = format!("{prefix}node_modules/j");
                    let host = tree.inventory.get(&slot).unwrap();
                    assert_eq!(host.version(), format!("{spec}.0.0"));
                }
                assert_eq!(tree.peer_overrides().count(), 0);
                continue;
            }
            assert!(flags["node_modules/j"].extraneous);
            let slot = "node_modules/a/node_modules/j";
            let host = tree.inventory.get(slot).unwrap();
            assert_eq!(host.version(), format!("{inner}.0.0"));
            let warnings: Vec<_> = tree.peer_overrides().collect();
            assert_eq!(warnings.len(), 1);
            assert_eq!(
                warnings[0].from,
                format!("node_modules/a/node_modules/{conflict}")
            );
            assert_eq!(warnings[0].to.as_deref(), Some(slot));
        }
    }
}

// npm/cli 7acc3775 #325 and #loadPeerSet. npm's 1, ^1 and 1.x
// comparator sets agree even when the registry requests differ.
#[test]
fn equivalent_peer_ranges_share_a_group_without_rewriting_specs() {
    let root = json!({"dependencies":{"a":"1"}});
    for (advisory, specs, invalid) in [
        ("", ["1", "^1", "2.x"], false),
        ("", ["1", "^2", "2.x"], false),
        ("", ["1", "2", "^1"], true),
        ("w", ["1", "^2", "2"], false),
        ("w", ["^1", "2", "1"], true),
        ("y", ["1", "2", "2.x"], true),
    ] {
        for strict in [false, true] {
            let arb = Arborist::new(".").with_strict_peer_deps(strict);
            let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                match edge.name.as_str() {
                    "a" => pkg["dependencies"] = json!({"w":"1","x":"1","y":"1"}),
                    "j" => {
                        if matches!(edge.spec.as_str(), "2" | "^2" | "2.x") {
                            pkg["version"] = json!("2.0.0");
                        }
                    }
                    name => {
                        let index = ["w", "x", "y"].iter().position(|&n| n == name).unwrap();
                        pkg["peerDependencies"] = json!({"j":specs[index]});
                        if name == advisory {
                            pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                        }
                    }
                }
                Ok(pkg)
            });
            if strict && invalid {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            assert_eq!(tree.inventory.query("name", Some("j")).count(), 2);
            assert_eq!(tree.peer_overrides().count(), usize::from(invalid));
            let flags = tree.calc_dep_flags(Default::default());
            assert_eq!(flags["node_modules/j"].extraneous, !advisory.is_empty());
            for (name, spec) in ["w", "x", "y"].into_iter().zip(specs) {
                let node = tree.inventory.query("name", Some(name)).next().unwrap();
                assert_eq!(node.edges_out["j"].raw_spec, spec);
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. Equivalent sibling ranges must
// follow the same slot when the parent also declares their provider.
#[test]
fn equivalent_sibling_ranges_stay_together_with_a_direct_pin() {
    let root = json!({"dependencies":{"a":"1"}});
    for demand in ["*", "2"] {
        for specs in [["1", "1.x", "2"], ["2", "^2", "1"], ["1", "2", "^2"]] {
            for strict in [false, true] {
                let arb = Arborist::new(".").with_strict_peer_deps(strict);
                let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    if edge.name == "a" {
                        pkg["dependencies"] = json!({"j":demand,"w":"1","x":"1","y":"1"});
                    } else if edge.name == "j" {
                        if matches!(edge.spec.as_str(), "*" | "2" | "^2") {
                            pkg["version"] = json!("2.0.0");
                        }
                    } else {
                        let index = ["w", "x", "y"]
                            .iter()
                            .position(|&name| name == edge.name)
                            .unwrap();
                        pkg["peerDependencies"] = json!({"j":specs[index]});
                    }
                    Ok(pkg)
                });
                if strict && demand == "2" {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                let first = if demand == "*" { specs[0] } else { "1" };
                for (name, spec) in ["w", "x", "y"].into_iter().zip(specs) {
                    let prefix = if spec.contains(first) {
                        ""
                    } else {
                        "node_modules/a/"
                    };
                    let path = format!("{prefix}node_modules/{name}");
                    let request = &tree.inventory.get(&path).unwrap().edges_out["j"];
                    assert!(tree.edge_valid(request));
                    assert_eq!(request.to, Some(format!("{prefix}node_modules/j")));
                }
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. A broad peer follows a compatible
// narrow sibling even when that sibling sorts after it. Only the
// owner's incompatible direct request requires a second provider.
#[test]
fn a_broad_sibling_can_follow_the_narrow_peer_to_the_root() {
    let root = json!({"dependencies":{"a":"1"}});
    for name in ["j", "zz"] {
        for demand in ["*", "2"] {
            for specs in [["1", "*"], [">=1", "1"], ["1 || 2", "1"]] {
                for strict in [false, true] {
                    let arb = Arborist::new(".").with_strict_peer_deps(strict);
                    let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => pkg["dependencies"] = json!({"w":"1","x":"1",(name):demand}),
                            "w" => pkg["peerDependencies"] = json!({(name):specs[0]}),
                            "x" => pkg["peerDependencies"] = json!({(name):specs[1]}),
                            _ if edge.spec != "1" => pkg["version"] = json!("2.0.0"),
                            _ => {}
                        }
                        Ok(pkg)
                    });
                    if strict && demand == "2" {
                        assert_eq!(result.unwrap_err().code, "ERESOLVE");
                        continue;
                    }
                    let tree = result.unwrap();
                    let outer = format!("node_modules/{name}");
                    let private = format!("node_modules/a/node_modules/{name}");
                    assert_eq!(tree.inventory.get(&outer).unwrap().version(), "1.0.0");
                    assert_eq!(tree.inventory.get(&private).is_some(), demand == "2");
                    for child in ["node_modules/w", "node_modules/x"] {
                        let peer = &tree.inventory.get(child).unwrap().edges_out[name];
                        assert_eq!(peer.to.as_deref(), Some(outer.as_str()));
                        assert!(tree.edge_valid(peer));
                    }
                }
            }
        }
    }
}

// npm/cli 7acc3775 #325 and #8726. A third consumer accepting both
// versions keeps the displaced optional provider reachable.
#[test]
fn flexible_sibling_shares_the_displaced_optional_version() {
    let root = json!({"dependencies":{"a":"1"}});
    for (advisory, flexible, range) in [
        ("w", "x", "*"),
        ("w", "y", "1 || 2"),
        ("x", "w", ">=1"),
        ("y", "x", "*"),
    ] {
        let tree = Arborist::new(".")
            .with_strict_peer_deps(true)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                if edge.name == "a" {
                    pkg["dependencies"] = json!({"w":"1","x":"1","y":"1"});
                } else if edge.name == "j" {
                    if edge.spec != "1" {
                        pkg["version"] = json!("2.0.0");
                    }
                } else if edge.name == advisory {
                    pkg["peerDependencies"] = json!({"j":"1"});
                    pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                } else if edge.name == flexible {
                    pkg["peerDependencies"] = json!({"j":range});
                } else {
                    pkg["peerDependencies"] = json!({"j":"2"});
                }
                Ok(pkg)
            })
            .unwrap();
        let flags = tree.calc_dep_flags(Default::default());
        let top = "node_modules/j";
        let nested = "node_modules/a/node_modules/j";
        assert_eq!(tree.inventory.get(top).unwrap().version(), "1.0.0");
        assert_eq!(tree.inventory.get(nested).unwrap().version(), "2.0.0");
        assert!(!flags[top].extraneous && !flags[top].optional);
        let location = format!("node_modules/{flexible}");
        let peer = &tree.inventory.get(&location).unwrap().edges_out["j"];
        assert_eq!(peer.to.as_deref(), Some(top));
        assert_eq!(tree.peer_overrides().count(), 0);
    }
}

// npm/cli 7acc3775 #loadPeerSet and #buildDepStep. A narrower peer
// replaces the provisional manifest. npm may prefetch the old child's
// metadata, but only the selected version's children enter the tree.
#[test]
fn provider_refinement_keeps_children_of_the_selected_version() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    for (strategy, prefix) in [
        (Hoisted, ""),
        (Shallow, "node_modules/a/"),
        (Nested, "node_modules/a/node_modules/j/"),
    ] {
        for strict in [false, true] {
            let arb = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_strict_peer_deps(strict);
            let mut loads = 0;
            let tree = arb
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => pkg["dependencies"] = json!({"j":"*","w":"1","x":"1"}),
                        "j" if edge.spec == "*" => {
                            pkg["version"] = json!("2.0.0");
                            pkg["dependencies"] = json!({"old":"1"});
                        }
                        "j" => pkg["dependencies"] = json!({"fresh":"1"}),
                        "w" | "x" => pkg["peerDependencies"] = json!({"j":"1"}),
                        "fresh" => loads += 1,
                        "old" => {}
                        _ => panic!("unexpected request {edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            assert_eq!(loads, 1);
            assert_eq!(tree.inventory.query("name", Some("old")).count(), 0);
            let location = format!("{prefix}node_modules/fresh");
            assert!(tree.inventory.get(&location).is_some());
            let host = tree.inventory.query("name", Some("j")).next().unwrap();
            assert_eq!(host.version(), "1.0.0");
            assert_eq!(
                host.edges_out["fresh"].to.as_deref(),
                Some(location.as_str())
            );
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and place-dep.js. Both versions
// provide a peer of their own. Their ordinary children are still
// unplaced when the root and private groups separate.
#[test]
fn split_sibling_provider_finishes_the_outer_peer_group_first() {
    // npm 11.21.3 also places h@1 before the private group's h@2
    // when only the outer group reaches h through another peer.
    for indirect in [false, true] {
        check_split_sibling_provider(indirect);
    }
}

fn check_split_sibling_provider(indirect: bool) {
    let root = json!({"dependencies":{"a":"1"}});
    for provider in ["j", "zz"] {
        for (strict, force) in [(false, false), (true, false), (true, true)] {
            let arb = Arborist::new(".")
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force);
            let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "a" => pkg["dependencies"] = json!({"w":"1",(provider):"2"}),
                    "w" => {
                        pkg["peerDependencies"] = json!({(provider):"1"});
                        pkg["dependencies"] = json!({"d":"1"});
                    }
                    "j" | "zz" => {
                        let child = if edge.spec == "1" { "fresh" } else { "old" };
                        pkg["dependencies"] = json!({(child):"1"});
                        if indirect && edge.spec == "2" {
                            pkg["peerDependencies"] = json!({"h":"2"});
                        } else {
                            pkg["peerDependencies"] = json!({"k":edge.spec});
                        }
                    }
                    "k" if indirect => pkg["peerDependencies"] = json!({"h":"1"}),
                    "k" | "h" | "d" | "fresh" | "old" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            });
            if strict && !force {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            for (prefix, version) in [("", "1.0.0"), ("node_modules/a/", "2.0.0")] {
                let host = format!("{prefix}node_modules/{provider}");
                let node = tree.inventory.get(&host).unwrap();
                assert_eq!(node.version(), version);
                let name = if indirect && !prefix.is_empty() {
                    "h"
                } else {
                    "k"
                };
                let peer = &node.edges_out[name];
                assert_eq!(peer.to, Some(format!("{prefix}node_modules/{name}")));
                assert!(tree.edge_valid(peer));
            }
            if indirect {
                let h = tree.inventory.get("node_modules/h").unwrap();
                assert_eq!(h.version(), "1.0.0");
                let k = tree.inventory.get("node_modules/k").unwrap();
                assert!(tree.edge_valid(&k.edges_out["h"]));
            }
            for child in ["w", "fresh", "old", "d"] {
                let slot = format!("node_modules/{child}");
                assert!(tree.inventory.get(&slot).is_some());
            }
            assert_eq!(tree.peer_overrides().count(), 0);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and #buildDepStep. npm 11.21.3
// enqueues both peers introduced by the narrower provider. The
// provisional version has only an ordinary dependency.
#[test]
fn refined_provider_enqueues_its_new_peer_group() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for optional in [false, true] {
            for pin in [None, Some("root"), Some("a")] {
                check_refined_provider(strategy, optional, pin);
            }
        }
    }
}

fn check_refined_provider(
    strategy: modpkg_arborist::InstallStrategy,
    optional: bool,
    pin: Option<&str>,
) {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested};

    let mut root = json!({"dependencies":{"a":"1"}});
    if pin == Some("root") {
        root["dependencies"]["k"] = json!("1");
    }
    for provider in ["j", "zz"] {
        for strict in [false, true] {
            let tree = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => {
                            pkg["dependencies"] = json!({(provider):"*","w":"1","x":"1"});
                            if pin == Some("a") {
                                pkg["dependencies"]["k"] = json!("1");
                            }
                        }
                        "w" | "x" => {
                            pkg["peerDependencies"] = json!({(provider):"1"});
                            pkg["dependencies"] = json!({"d":"1"});
                        }
                        "j" | "zz" if edge.spec == "*" => {
                            pkg["version"] = json!("2.0.0");
                            pkg["dependencies"] = json!({"old":"1"});
                        }
                        "j" | "zz" => {
                            pkg["dependencies"] = json!({"fresh":"1"});
                            pkg["peerDependencies"] = json!({"k":"1","h":"1"});
                            if optional {
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                            }
                        }
                        "k" | "h" | "d" | "fresh" | "old" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            assert_eq!(tree.inventory.query("name", Some("old")).count(), 0);
            assert_eq!(tree.inventory.query("name", Some(provider)).count(), 1);
            let prefix = if strategy == Hoisted {
                ""
            } else {
                "node_modules/a/"
            };
            let fresh = if strategy == Nested {
                format!("{prefix}node_modules/{provider}/node_modules/fresh")
            } else {
                format!("{prefix}node_modules/fresh")
            };
            assert!(tree.inventory.get(&fresh).is_some());
            let count = if strategy == Nested { 2 } else { 1 };
            assert_eq!(tree.inventory.query("name", Some("d")).count(), count);
            let host = format!("{prefix}node_modules/{provider}");
            let peer = &tree.inventory.get(&host).unwrap().edges_out["k"];
            if pin == Some("root") {
                assert_eq!(peer.to.as_deref(), Some("node_modules/k"));
            } else if optional && pin.is_none() {
                assert!(peer.to.is_none());
            } else {
                assert_eq!(peer.to, Some(format!("{prefix}node_modules/k")));
            }
            for name in [provider, "w", "x", "h"] {
                let location = format!("{prefix}node_modules/{name}");
                let node = tree.inventory.get(&location).unwrap();
                assert_eq!(node.version(), "1.0.0");
                for edge in node.edges_out.values() {
                    assert!(edge.optional() && edge.to.is_none() || tree.edge_valid(edge));
                }
            }
            assert_eq!(tree.peer_overrides().count(), 0);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and calc-dep-flags.js. A required
// consumer makes the refined optional pin and its own peers required.
// With only optional paths, both the pin and its peers stay optional.
#[test]
fn refined_optional_pin_inherits_the_consumers_flags() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Linked, Nested, Shallow};

    let root = json!({"dependencies":{"a":"1"}});
    for strategy in [Hoisted, Linked, Nested, Shallow] {
        let prefix = match strategy {
            Hoisted | Linked => "",
            Nested | Shallow => "node_modules/a/",
        };
        for optional in [false, true] {
            let tree = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_strict_peer_deps(true)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => {
                            pkg["optionalDependencies"] = json!({"j":"*","w":"1"});
                            if optional {
                                pkg["optionalDependencies"]["x"] = json!("1");
                            } else {
                                pkg["dependencies"] = json!({"x":"1"});
                            }
                        }
                        "w" | "x" => pkg["peerDependencies"] = json!({"j":"1"}),
                        "j" if edge.spec == "*" => pkg["version"] = json!("2.0.0"),
                        "j" => pkg["peerDependencies"] = json!({"k":"1","h":"1"}),
                        "k" | "h" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let flags = tree.calc_dep_flags(Default::default());
            for name in ["j", "w", "x", "k", "h"] {
                let slot = format!("{prefix}node_modules/{name}");
                let node = tree.inventory.get(&slot).unwrap();
                assert_eq!(node.version(), "1.0.0");
                let f = &flags[slot.as_str()];
                assert_eq!(f.optional, optional || name == "w");
                assert_eq!(f.peer, matches!(name, "k" | "h"));
                assert!(!f.extraneous);
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and deepest-nesting-target.js.
// A peer introduced by refinement has a free private slot even
// though an incompatible version is pinned at the project root.
#[test]
fn refined_private_peer_can_shadow_the_project_pin() {
    for optional in [false, true] {
        for save in [false, true] {
            for pin in ["2", "*", "1 || 2"] {
                check_refined_shadow(optional, save, pin);
            }
        }
    }
}

fn check_refined_shadow(optional: bool, save: bool, pin: &str) {
    use modpkg_arborist::InstallStrategy::{Nested, Shallow};

    // Depth-limited installs keep the root provider even when its
    // range could have been narrowed by a hoisted consumer.
    let root = json!({"dependencies":{"a":"1","k":pin}});
    for strategy in [Nested, Shallow] {
        for strict in [false, true] {
            let tree = Arborist::new(".")
                .with_save(save)
                .with_install_strategy(strategy)
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => pkg["dependencies"] = json!({"j":"*","w":"1"}),
                        "w" => pkg["peerDependencies"] = json!({"j":"1"}),
                        "j" if edge.spec == "*" => pkg["version"] = json!("2.0.0"),
                        "j" => {
                            pkg["peerDependencies"] = json!({"k":"1"});
                            if optional {
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                            }
                        }
                        "k" if edge.spec == pin => pkg["version"] = json!("2.0.0"),
                        "k" if edge.spec == "1" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let project = tree.inventory.get("node_modules/k").unwrap();
            let host = tree.inventory.get("node_modules/a/node_modules/j").unwrap();
            let private = "node_modules/a/node_modules/k";
            assert_eq!(project.version(), "2.0.0");
            assert_eq!(host.version(), "1.0.0");
            assert_eq!(host.edges_out["k"].to.as_deref(), Some(private));
            assert_eq!(tree.inventory.get(private).unwrap().version(), "1.0.0");
            // npm 11.21.3 keeps the advisory shadow in the fresh tree
            // and serializes only extraneous, even though it is a peer.
            let lock = tree.lockfile_v3().unwrap();
            let expected = if optional {
                json!({"version":"1.0.0","extraneous":true})
            } else {
                json!({"version":"1.0.0","peer":true})
            };
            assert_eq!(lock["packages"][private], expected);
            assert_eq!(tree.peer_overrides().count(), 0);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and #8726. A project pin is already
// fixed when a transitive peer resolves. --no-save does not suppress
// the initial placement, but a missing optional peer stays missing.
#[test]
fn no_save_places_the_private_shadow_of_a_project_pin() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for pinned in [false, true] {
            let mut root = json!({"dependencies":{"a":"1"}});
            if pinned {
                root["dependencies"]["k"] = json!("2");
            }
            let tree = Arborist::new(".")
                .with_save(false)
                .with_strict_peer_deps(true)
                .with_install_strategy(strategy)
                .build_ideal_tree_at(root, None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    match edge.name.as_str() {
                        "a" => pkg["dependencies"] = json!({"j":"1"}),
                        "j" => {
                            pkg["peerDependencies"] = json!({"k":"1"});
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                        }
                        "k" if pinned => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let private = "node_modules/a/node_modules/k";
            assert_eq!(tree.inventory.get(private).is_some(), pinned);
            if pinned {
                assert_eq!(tree.inventory.get(private).unwrap().version(), "1.0.0");
                assert_eq!(
                    tree.inventory.get("node_modules/k").unwrap().version(),
                    "2.0.0"
                );
            }
            assert_eq!(tree.peer_overrides().count(), 0);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and can-place-dep.js. The root
// request accepts either version. Hoisting the plugin narrows it,
// while shallow and nested installs keep the project's selection.
#[test]
fn a_transitive_peer_can_narrow_an_unused_project_leaf() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for pin in ["*", "1 || 2"] {
        for strategy in [Hoisted, Nested, Shallow] {
            for optional in [false, true] {
                for save in [false, true] {
                    let root = json!({"dependencies":{"a":"1","k":pin}});
                    let tree = Arborist::new(".")
                        .with_install_strategy(strategy)
                        .with_save(save)
                        .with_strict_peer_deps(true)
                        .build_ideal_tree_at(root, None, &[], |edge| {
                            let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                            match edge.name.as_str() {
                                "a" => pkg["dependencies"] = json!({"j":"1"}),
                                "j" => {
                                    pkg["peerDependencies"] = json!({"k":"1"});
                                    let meta = json!({"k":{"optional":optional}});
                                    pkg["peerDependenciesMeta"] = meta;
                                }
                                "k" if edge.spec == pin => pkg["version"] = json!("2.0.0"),
                                "k" if edge.spec == "1" => {}
                                _ => panic!("{edge:?}"),
                            }
                            Ok(pkg)
                        })
                        .unwrap();
                    let top = tree.inventory.get("node_modules/k").unwrap();
                    let private = "node_modules/a/node_modules/k";
                    if strategy == Hoisted {
                        assert_eq!(top.version(), "1.0.0");
                        assert!(tree.inventory.get(private).is_none());
                        assert!(tree.inventory.get("node_modules/j").is_some());
                    } else {
                        assert_eq!(top.version(), "2.0.0");
                        assert_eq!(tree.inventory.get(private).unwrap().version(), "1.0.0");
                    }
                    assert_eq!(tree.peer_overrides().count(), 0);
                }
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and Node.canReplaceWith. A second
// direct dependency must still be able to use the project's provider.
#[test]
fn a_shared_project_leaf_must_satisfy_the_other_consumer() {
    for owner in ["a", "z"] {
        check_shared_project_leaf(owner);
    }
}

fn check_shared_project_leaf(owner: &str) {
    for demand in ["*", "1", "2"] {
        for optional in [false, true] {
            for save in [false, true] {
                let root = json!({"dependencies":{(owner):"1","b":"1","k":"*"}});
                let tree = Arborist::new(".")
                    .with_save(save)
                    .with_strict_peer_deps(true)
                    .build_ideal_tree_at(root, None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" | "z" => pkg["dependencies"] = json!({"j":"1"}),
                            "b" => pkg["dependencies"] = json!({"k":demand}),
                            "j" => {
                                pkg["peerDependencies"] = json!({"k":"1"});
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":optional}});
                            }
                            "k" if edge.spec != "1" => pkg["version"] = json!("2.0.0"),
                            "k" => {}
                            _ => panic!("{edge:?}"),
                        }
                        Ok(pkg)
                    })
                    .unwrap();
                let split = demand == "2";
                let pin = tree.inventory.get("node_modules/k").unwrap();
                assert_eq!(pin.version(), if split { "2.0.0" } else { "1.0.0" });
                let sibling = tree.inventory.get("node_modules/b").unwrap();
                assert_eq!(sibling.edges_out["k"].to.as_deref(), Some("node_modules/k"));
                let prefix = if split {
                    format!("node_modules/{owner}/")
                } else {
                    String::new()
                };
                let host = format!("{prefix}node_modules/j");
                let peer = &tree.inventory.get(&host).unwrap().edges_out["k"];
                assert_eq!(peer.to, Some(format!("{prefix}node_modules/k")));
                assert!(tree.edge_valid(peer));
                assert_eq!(tree.peer_overrides().count(), 0);
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. With only versions 1 and 2 in
// the registry, 1 can serve both ranges. If the peer selects 3,
// neither selected version works for both requests, even with no-save.
#[test]
fn overlapping_project_ranges_check_the_actual_peer_candidate() {
    let root = json!({"dependencies":{"a":"1","k":"1 || 2"}});
    for version in ["1.0.0", "3.0.0"] {
        for optional in [false, true] {
            for save in [false, true] {
                let tree = Arborist::new(".")
                    .with_save(save)
                    .with_strict_peer_deps(true)
                    .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => pkg["dependencies"] = json!({"j":"1"}),
                            "j" => {
                                pkg["peerDependencies"] = json!({"k":"1 || 3"});
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":optional}});
                            }
                            "k" if edge.spec == "1 || 2" => pkg["version"] = json!("2.0.0"),
                            "k" if edge.spec == "1 || 3" => pkg["version"] = json!(version),
                            _ => panic!("{edge:?}"),
                        }
                        Ok(pkg)
                    })
                    .unwrap();
                let split = version == "3.0.0";
                let project = tree.inventory.get("node_modules/k").unwrap();
                assert_eq!(project.version(), if split { "2.0.0" } else { version });
                let prefix = if split { "node_modules/a/" } else { "" };
                let consumer = format!("{prefix}node_modules/j");
                let provider = format!("{prefix}node_modules/k");
                let edge = &tree.inventory.get(&consumer).unwrap().edges_out["k"];
                assert_eq!(edge.to.as_deref(), Some(provider.as_str()));
                assert_eq!(tree.inventory.get(&provider).unwrap().version(), version);
                assert!(tree.edge_valid(edge));
                assert_eq!(tree.peer_overrides().count(), 0);
            }
        }
    }
}

// npm/cli 7acc3775 #325 and #8726. Two advisory consumers plus
// one required consumer request three disjoint versions. The first
// advisory takes the root and the next consumer takes the private slot.
#[test]
fn three_disjoint_peers_with_two_advisory_requests() {
    let root = json!({"dependencies":{"a":"1"}});
    for (advisory, outer, private) in [("wx", "1", "2"), ("wy", "1", "2"), ("xy", "2", "1")] {
        for strict in [false, true] {
            let arb = Arborist::new(".").with_strict_peer_deps(strict);
            let result = arb.build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                if edge.name == "a" {
                    pkg["dependencies"] = json!({"w":"1","x":"1","y":"1"});
                } else if edge.name != "j" {
                    let spec = match edge.name.as_str() {
                        "w" => "1",
                        "x" => "2",
                        _ => "3",
                    };
                    pkg["peerDependencies"] = json!({"j":spec});
                    if advisory.contains(edge.name.as_str()) {
                        pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
                    }
                }
                Ok(pkg)
            });
            if strict {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let flags = tree.calc_dep_flags(Default::default());
            let top = "node_modules/j";
            let inner = "node_modules/a/node_modules/j";
            assert!(flags[top].extraneous && flags[top].optional);
            assert!(!flags[inner].extraneous && !flags[inner].optional);
            let host = tree.inventory.get(top).unwrap();
            assert_eq!(host.version(), format!("{outer}.0.0"));
            let host = tree.inventory.get(inner).unwrap();
            assert_eq!(host.version(), format!("{private}.0.0"));
            let warnings: Vec<_> = tree.peer_overrides().collect();
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0].from, "node_modules/a/node_modules/y");
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and calc-dep-flags.js. The root's
// development, optional or peer declaration participates in placement.
// The installed paths then determine the shared provider's lock flags.
#[test]
fn project_pin_refinement_recomputes_dev_optional_and_peer_flags() {
    for field in [
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        for pin in ["*", "2"] {
            for optional in [false, true] {
                let root = json!({"dependencies":{"a":"1"},(field):{"k":pin}});
                let tree = Arborist::new(".")
                    .with_save(false)
                    .with_strict_peer_deps(true)
                    .build_ideal_tree_at(root, None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => pkg["dependencies"] = json!({"j":"1"}),
                            "j" => {
                                pkg["peerDependencies"] = json!({"k":"1"});
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":optional}});
                            }
                            "k" if edge.spec == pin => pkg["version"] = json!("2.0.0"),
                            "k" if edge.spec == "1" => {}
                            _ => panic!("{edge:?}"),
                        }
                        Ok(pkg)
                    })
                    .unwrap();
                let split = pin == "2";
                let lock = tree.lockfile_v3().unwrap();
                let packages = &lock["packages"];
                let version = if split { "2.0.0" } else { "1.0.0" };
                let mut expected = json!({"version":version});
                if field == "peerDependencies" {
                    expected["peer"] = json!(true);
                } else if split || optional {
                    let flag = match (field, split) {
                        ("devDependencies", true) => "dev",
                        ("devDependencies", false) => "devOptional",
                        _ => "optional",
                    };
                    expected[flag] = json!(true);
                }
                assert_eq!(packages["node_modules/k"], expected);
                let private = "node_modules/a/node_modules/k";
                assert_eq!(packages.get(private).is_some(), split);
                if split {
                    let flag = if optional { "extraneous" } else { "peer" };
                    assert_eq!(packages[private][flag], true);
                }
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet, calc-dep-flags.js and shrinkwrap.js.
// A plugin under a dev or optional branch can narrow a production pin.
// Its flags only reach the private provider when the versions split.
#[test]
fn transitive_plugin_flags_do_not_leak_onto_the_project_pin() {
    for (field, child, dev, optional) in [
        ("devDependencies", "dependencies", true, false),
        ("devDependencies", "optionalDependencies", true, true),
        ("optionalDependencies", "dependencies", false, true),
        ("optionalDependencies", "optionalDependencies", false, true),
    ] {
        for pin in ["*", "2"] {
            let root = json!({"dependencies":{"k":pin},(field):{"a":"1"}});
            let tree = Arborist::new(".")
                .with_save(false)
                .with_strict_peer_deps(true)
                .build_ideal_tree_at(root, None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => pkg[child] = json!({"j":"1"}),
                        "j" => pkg["peerDependencies"] = json!({"k":"1"}),
                        "k" if edge.spec == pin => pkg["version"] = json!("2.0.0"),
                        "k" if edge.spec == "1" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let split = pin == "2";
            let lock = tree.lockfile_v3().unwrap();
            let packages = &lock["packages"];
            let version = if split { "2.0.0" } else { "1.0.0" };
            assert_eq!(packages["node_modules/k"], json!({"version":version}));
            let prefix = if split { "node_modules/a/" } else { "" };
            let plugin = format!("{prefix}node_modules/j");
            assert_eq!(packages[&plugin]["optional"] == true, optional);
            assert_eq!(packages[&plugin]["dev"] == true, dev);
            if split {
                let peer = &packages["node_modules/a/node_modules/k"];
                assert_eq!(peer["peer"], true);
                assert_eq!(peer["optional"] == true, optional);
                assert_eq!(peer["dev"] == true, dev);
            }
        }
    }
}

// npm/cli 7acc3775 #fixDepFlags and reify.js, npm 11.21.3 two installs.
// A shared devOptional provider needs both omissions. A private shadow
// follows the peer/optional switches, then disappears on lock replay.
#[test]
fn reify_project_pin_omission_and_advisory_shadow_replay() {
    use modpkg_arborist::{Flags, ReifyOptions, Shrinkwrap};
    use std::fs;

    for pin in ["*", "2"] {
        for (dev, optional, peer) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path();
            let root = json!({"dependencies":{"a":"1"},"devDependencies":{"k":pin}});
            fs::write(path.join("package.json"), root.to_string()).unwrap();
            let arb = Arborist::new(path);
            let tree = arb
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => pkg["dependencies"] = json!({"j":"1"}),
                        "j" => {
                            pkg["peerDependencies"] = json!({"k":"1"});
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                        }
                        "k" if edge.spec == pin => pkg["version"] = json!("2.0.0"),
                        "k" if edge.spec == "1" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let options = ReifyOptions {
                omit: Flags {
                    dev,
                    optional,
                    peer,
                    ..Default::default()
                },
                ..Default::default()
            };
            let top = "node_modules/k";
            let private = "node_modules/a/node_modules/k";
            let split = pin == "2";
            let public = tree.lockfile_v3().unwrap();
            assert_eq!(public["packages"].get(private).is_some(), split);
            let install = |ideal, replay: bool| {
                arb.reify_tree(ideal, options, |node, dest| {
                    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
                    Ok(())
                })
                .unwrap();
                let bytes = fs::read(path.join("node_modules/.package-lock.json")).unwrap();
                let hidden: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                let keep_top = !dev || !split && !optional;
                let keep_private = split && !replay && !peer && !optional;
                for (slot, keep) in [(top, keep_top), (private, keep_private)] {
                    assert_eq!(path.join(slot).join("package.json").is_file(), keep);
                    let row = hidden["packages"].get(slot);
                    assert_eq!(row, keep.then_some(&public["packages"][slot]));
                }
            };
            let lock = Shrinkwrap::from_json(public.clone()).unwrap();
            let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            install(tree, false);
            let next = arb
                .build_ideal_tree_at(root, Some(&prior), &[], |_| panic!("unexpected fetch"))
                .unwrap();
            let saved = next.lockfile_v3().unwrap();
            assert!(saved["packages"].get(private).is_none());
            assert_eq!(saved["packages"][top], public["packages"][top]);
            install(next, true);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and #fixDepFlags. In a depth-limited
// tree the nearest ancestor provider is itself private. Its invalid
// fallback must remain visible after pruning the advisory shadow.
#[test]
fn advisory_shadow_below_a_private_ancestor_survives_only_the_first_install() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};
    use modpkg_arborist::Shrinkwrap;

    let root = json!({"dependencies":{"a":"1"}});
    for strategy in [Hoisted, Nested, Shallow] {
        for save in [false, true] {
            let arb = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_save(save);
            let first = arb
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    match edge.name.as_str() {
                        "a" => pkg["dependencies"] = json!({"b":"1","k":"2"}),
                        "b" => pkg["dependencies"] = json!({"j":"1"}),
                        "j" => {
                            pkg["peerDependencies"] = json!({"k":"1"});
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                        }
                        "k" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let prefix = if strategy == Hoisted {
                ""
            } else {
                "node_modules/a/"
            };
            let ancestor = format!("{prefix}node_modules/k");
            let shadow = format!("{prefix}node_modules/b/node_modules/k");
            let consumer = format!("{prefix}node_modules/b/node_modules/j");
            let lock = first.lockfile_v3().unwrap();
            assert_eq!(lock["packages"][&shadow]["extraneous"], true);
            let prior = Shrinkwrap::from_json(lock).unwrap();
            let prior = Arborist::load_from_shrinkwrap(prior, None).unwrap();
            let next = arb
                .build_ideal_tree_at(root.clone(), Some(&prior), &[], |_| {
                    panic!("unexpected fetch")
                })
                .unwrap();
            assert!(next.inventory.get(&shadow).is_none());
            let peer = &next.inventory.get(&consumer).unwrap().edges_out["k"];
            assert_eq!(peer.to.as_deref(), Some(ancestor.as_str()));
            assert!(!next.edge_valid(peer));
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and CanPlaceDep.checkCanPlace.
// An absent optional project peer can keep the entire incoming group
// below the root. Two missing optional requests never fetch the provider.
#[test]
fn missing_optional_project_peer_constrains_the_incoming_group() {
    for pin in ["*", "2"] {
        for indirect in [false, true] {
            for optional in [false, true] {
                check_missing_project_peer(pin, indirect, optional);
            }
        }
    }
}

fn check_missing_project_peer(pin: &str, indirect: bool, optional: bool) {
    let root = json!({
        "dependencies":{"a":"1"},
        "peerDependencies":{"k":pin},
        "peerDependenciesMeta":{"k":{"optional":true}}
    });
    for force in [false, true] {
        let tree = Arborist::new(".")
            .with_strict_peer_deps(true)
            .with_force_peer_deps(force)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                match edge.name.as_str() {
                    "a" => pkg["dependencies"] = json!({"j":"1"}),
                    "j" if indirect => pkg["peerDependencies"] = json!({"x":"1"}),
                    "j" | "x" => {
                        pkg["peerDependencies"] = json!({"k":"1"});
                        pkg["peerDependenciesMeta"] = json!({"k":{"optional":optional}});
                    }
                    "k" if !optional => assert_eq!(edge.spec, "1"),
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            })
            .unwrap();
        let split = pin == "2" && !optional;
        let prefix = if split { "node_modules/a/" } else { "" };
        let plugin = format!("{prefix}node_modules/j");
        assert!(tree.inventory.get(&plugin).is_some());
        if indirect {
            let transitive = format!("{prefix}node_modules/x");
            assert!(tree.inventory.get(&transitive).is_some());
        }
        let top = &tree.root().unwrap().edges_out["k"];
        assert_eq!(top.to.is_some(), !split && !optional);
        if optional {
            assert_eq!(tree.inventory.query("name", Some("k")).count(), 0);
        } else {
            let slot = format!("{prefix}node_modules/k");
            assert!(tree.calc_dep_flags(Default::default())[slot.as_str()].peer);
        }
        assert_eq!(tree.peer_overrides().count(), 0);
    }
}

// npm/cli 7acc3775 #8726 and PlaceDep.replaceOldDep. When a direct
// optional peer becomes invalid, npm nests the competing consumer
// and provider together. With save disabled the advisory stays invalid.
#[test]
fn repaired_direct_optional_peer_relocates_a_later_required_group() {
    for sibling in [false, true] {
        for save in [false, true] {
            for force in [false, true] {
                check_repaired_group(sibling, save, force);
            }
        }
    }
}

fn check_repaired_group(sibling: bool, save: bool, force: bool) {
    let mut root = json!({"dependencies":{"a":"1"}});
    if sibling {
        root["dependencies"]["b"] = json!("1");
    }
    let tree = Arborist::new(".")
        .with_strict_peer_deps(true)
        .with_force_peer_deps(force)
        .with_save(save)
        .build_ideal_tree_at(root, None, &[], |edge| {
            let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
            match edge.name.as_str() {
                "a" => {
                    pkg["peerDependencies"] = json!({"k":"2"});
                    pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                    if !sibling {
                        pkg["dependencies"] = json!({"b":"1"});
                    }
                }
                "b" => pkg["dependencies"] = json!({"j":"1"}),
                "j" => pkg["peerDependencies"] = json!({"k":"1"}),
                "k" => {}
                _ => panic!("{edge:?}"),
            }
            Ok(pkg)
        })
        .unwrap();
    let prefix = if save { "node_modules/b/" } else { "" };
    let consumer = format!("{prefix}node_modules/j");
    let provider = format!("{prefix}node_modules/k");
    let peer = &tree.inventory.get(&consumer).unwrap().edges_out["k"];
    assert_eq!(peer.to.as_deref(), Some(provider.as_str()));
    assert!(tree.edge_valid(peer));
    let advisory = &tree.inventory.get("node_modules/a").unwrap().edges_out["k"];
    assert_eq!(tree.edge_valid(advisory), save);
    let lock = tree.lockfile_v3().unwrap();
    let expected = if save {
        json!({"version":"2.0.0","extraneous":true})
    } else {
        json!({"version":"1.0.0","peer":true})
    };
    assert_eq!(lock["packages"]["node_modules/k"], expected);
}

// npm/cli 7acc3775 #8726 and #buildDepStep. At retirement the
// consumer, old provider and replacement all have ordinary requests
// still pending. Replay the owner before processing the moved children.
#[test]
fn repaired_peer_group_keeps_both_providers_pending_children() {
    for direct in [false, true] {
        check_repaired_children(direct, "a", false);
        // With z sorted last, both j and k have already been visited.
        // Repeat with their ordinary children pinned at the project root.
        check_repaired_children(direct, "z", false);
        check_repaired_children(direct, "z", true);
    }
}

fn check_repaired_children(direct: bool, plugin: &str, pinned: bool) {
    let mut root = json!({"dependencies":{(plugin):"1"}});
    if plugin == "z" {
        root["dependencies"]["b"] = json!("1");
    }
    if pinned {
        root["dependencies"]["old"] = json!("1");
        root["dependencies"]["d"] = json!("1");
    }
    let tree = Arborist::build_ideal_tree(root, |edge| {
        let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
        match edge.name.as_str() {
            "a" | "z" => {
                if plugin == "a" {
                    pkg["dependencies"] = json!({"b":"1"});
                }
                pkg["peerDependencies"] = json!({"k":"2"});
                pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
            }
            "b" => {
                pkg["dependencies"] = json!({"j":"1"});
                if direct {
                    pkg["dependencies"]["k"] = json!("1");
                }
            }
            "j" => {
                pkg["dependencies"] = json!({"d":"1"});
                pkg["peerDependencies"] = json!({"k":"1"});
            }
            "k" if edge.spec == "1" => pkg["dependencies"] = json!({"old":"1"}),
            "k" => pkg["dependencies"] = json!({"fresh":"1"}),
            "old" | "d" | "fresh" => {}
            _ => panic!("{edge:?}"),
        }
        Ok(pkg)
    })
    .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    let old_flag = if direct || pinned { "" } else { "peer" };
    for (owner, child, flag) in [
        ("node_modules/k", "fresh", "extraneous"),
        ("node_modules/b/node_modules/k", "old", old_flag),
        ("node_modules/b/node_modules/j", "d", ""),
    ] {
        let request = &tree.inventory.get(owner).unwrap().edges_out[child];
        let slot = format!("node_modules/{child}");
        assert_eq!(request.to.as_deref(), Some(slot.as_str()));
        let mut expected = json!({"version":"1.0.0"});
        if !flag.is_empty() {
            expected[flag] = json!(true);
        }
        assert_eq!(lock["packages"][&slot], expected);
    }
}

// npm/cli 7acc3775 #8726. A later ordinary dependency can occupy
// the slot that previously made a direct optional peer valid by absence.
// PlaceDep can re-evaluate that sole owner without a second peer entry.
#[test]
fn direct_advisory_can_displace_a_later_ordinary_leaf() {
    for sibling in [false, true] {
        for save in [false, true] {
            let mut root = json!({"dependencies":{"a":"1"}});
            if sibling {
                root["dependencies"]["b"] = json!("1");
            }
            let tree = Arborist::new(".")
                .with_save(save)
                .with_strict_peer_deps(true)
                .build_ideal_tree_at(root, None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    match edge.name.as_str() {
                        "a" => {
                            pkg["peerDependencies"] = json!({"k":"2"});
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                            if !sibling {
                                pkg["dependencies"] = json!({"b":"1"});
                            }
                        }
                        "b" => pkg["dependencies"] = json!({"k":"1"}),
                        "k" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let top = "node_modules/k";
            let nested = "node_modules/b/node_modules/k";
            let edge = &tree.inventory.get("node_modules/b").unwrap().edges_out["k"];
            assert_eq!(edge.to.as_deref(), Some(if save { nested } else { top }));
            let lock = tree.lockfile_v3().unwrap();
            let rows = &lock["packages"];
            assert_eq!(rows.get(nested).is_some(), save);
            if save {
                assert_eq!(rows[top], json!({"version":"2.0.0","extraneous":true}));
                assert_eq!(rows[nested], json!({"version":"1.0.0"}));
            } else {
                assert_eq!(rows[top], json!({"version":"1.0.0"}));
            }
        }
    }
}

// npm/cli 7acc3775 #8726, PlaceDep.replaceOldDep. Three consumers
// share the same private provider after retirement. An ordinary
// declaration on their owner changes the peer flag, not the layout.
#[test]
fn direct_advisory_moves_all_consumers_of_a_shared_private_provider() {
    for advisory in ["", "j", "x", "y"] {
        check_shared_private_provider(advisory);
    }
}

fn check_shared_private_provider(advisory: &str) {
    let root = json!({"dependencies":{"a":"1"}});
    for direct in [false, true] {
        let tree = Arborist::new(".")
            .with_strict_peer_deps(true)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "a" => {
                        pkg["dependencies"] = json!({"b":"1"});
                        pkg["peerDependencies"] = json!({"k":"2"});
                        pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                    }
                    "b" => {
                        pkg["dependencies"] = json!({"j":"1","x":"1","y":"1"});
                        if direct {
                            pkg["dependencies"]["k"] = json!("1");
                        }
                    }
                    "j" | "x" | "y" => {
                        pkg["peerDependencies"] = json!({"k":"1"});
                        if edge.name == advisory {
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                        }
                    }
                    "k" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            })
            .unwrap();
        let private = "node_modules/b/node_modules/k";
        let provider = tree.inventory.get(private).unwrap();
        assert_eq!(provider.version(), "1.0.0");
        let flags = tree.calc_dep_flags(Default::default());
        assert_eq!(flags[private].peer, !direct);
        assert!(!flags[private].optional && !flags[private].extraneous);
        assert!(flags["node_modules/k"].extraneous);
        for name in ["j", "x", "y"] {
            let slot = format!("node_modules/b/node_modules/{name}");
            let edge = &tree.inventory.get(&slot).unwrap().edges_out["k"];
            assert_eq!(edge.to.as_deref(), Some(private));
            assert!(tree.edge_valid(edge));
        }
    }
}

// npm/cli 7acc3775 #8726 and calc-dep-flags.js. Once the losing
// group has been restored, its dev and optional flags come from
// its own branch, independently of the direct advisory at the root.
#[test]
fn restored_private_provider_inherits_only_its_own_branch_flags() {
    for (field, branch, dev, optional) in [
        ("devDependencies", "a", false, false),
        ("devDependencies", "b", true, false),
        ("optionalDependencies", "a", false, false),
        ("optionalDependencies", "b", false, true),
    ] {
        let other = if branch == "a" { "b" } else { "a" };
        let root = json!({"dependencies":{(other):"1"},(field):{(branch):"1"}});
        check_restored_flags(root, false, false, dev, optional);
    }
    for optional in [false, true] {
        let root = json!({"dependencies":{"a":"1","b":"1"}});
        check_restored_flags(root.clone(), optional, false, false, optional);
        check_restored_flags(root, optional, true, false, optional);
    }
}

fn check_restored_flags(
    root: serde_json::Value,
    child_optional: bool,
    pinned: bool,
    dev: bool,
    optional: bool,
) {
    let tree = Arborist::new(".")
        .with_strict_peer_deps(true)
        .build_ideal_tree_at(root, None, &[], |edge| {
            let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
            match edge.name.as_str() {
                "a" => {
                    pkg["peerDependencies"] = json!({"k":"2"});
                    pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                }
                "b" => {
                    let field = if child_optional {
                        "optionalDependencies"
                    } else {
                        "dependencies"
                    };
                    pkg[field] = json!({"j":"1"});
                    if pinned {
                        pkg["optionalDependencies"]["k"] = json!("1");
                    }
                }
                "j" => pkg["peerDependencies"] = json!({"k":"1"}),
                "k" => {}
                _ => panic!("{edge:?}"),
            }
            Ok(pkg)
        })
        .unwrap();
    let flags = tree.calc_dep_flags(Default::default());
    assert!(flags["node_modules/k"].extraneous);
    let provider = flags["node_modules/b/node_modules/k"];
    assert_eq!(provider.dev, dev);
    assert_eq!(provider.optional, optional);
    assert_eq!(provider.peer, !pinned);
    assert!(!provider.extraneous);
}

// npm/cli 7acc3775 PlaceDep.replaceOldDep and #8726. The owner
// initially resolves 1. A later advisory selects 2 or 3. Only the
// requests that reject that selected version need private slots.
#[test]
fn advisory_moves_only_requests_that_reject_the_selected_version() {
    let root = json!({"dependencies":{"a":"1"}});
    for pin in ["*", "1 || 2"] {
        for version in ["2.0.0", "3.0.0"] {
            let tree = Arborist::new(".")
                .with_strict_peer_deps(true)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        "a" => {
                            pkg["dependencies"] = json!({"b":"1"});
                            pkg["peerDependencies"] = json!({"k":"2 || 3"});
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                        }
                        "b" => pkg["dependencies"] = json!({"j":"1","k":pin}),
                        "j" => pkg["peerDependencies"] = json!({"k":"1 || 3"}),
                        "k" if edge.spec == "2 || 3" => pkg["version"] = json!(version),
                        "k" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let top = "node_modules/k";
            let inner = "node_modules/b/node_modules/k";
            let move_plugin = version == "2.0.0";
            let split = move_plugin || pin != "*";
            assert_eq!(tree.inventory.get(top).unwrap().version(), version);
            assert_eq!(tree.inventory.get(inner).is_some(), split);
            let prefix = if move_plugin { "node_modules/b/" } else { "" };
            let slot = format!("{prefix}node_modules/j");
            let edge = &tree.inventory.get(&slot).unwrap().edges_out["k"];
            assert_eq!(
                edge.to.as_deref(),
                Some(if move_plugin { inner } else { top })
            );
            assert!(tree.edge_valid(edge));
            let flags = tree.calc_dep_flags(Default::default());
            assert_eq!(flags[top].extraneous, move_plugin);
            assert_eq!(flags[top].peer, split);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and #8726. The owner declares an
// advisory peer and its child requires an incompatible version.
// The child cannot introduce a private provider inside that owner.
#[test]
fn direct_advisory_and_child_share_the_only_eligible_provider() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for child in ["j", "x"] {
            for save in [false, true] {
                check_advisory_owner(strategy, child, save);
            }
        }
    }
}

fn check_advisory_owner(strategy: modpkg_arborist::InstallStrategy, child: &str, save: bool) {
    let root = json!({"dependencies":{"a":"1"}});
    for (strict, force) in [(false, false), (true, false), (true, true)] {
        let result = Arborist::new(".")
            .with_install_strategy(strategy)
            .with_save(save)
            .with_strict_peer_deps(strict)
            .with_force_peer_deps(force)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "a" => {
                        pkg["dependencies"] = json!({(child):"1"});
                        pkg["peerDependencies"] = json!({"k":"2"});
                        pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                    }
                    "j" | "x" => pkg["peerDependencies"] = json!({"k":"1"}),
                    "k" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            });
        if strict && !force {
            assert_eq!(result.unwrap_err().code, "ERESOLVE");
            continue;
        }
        let tree = result.unwrap();
        let host = tree.inventory.get("node_modules/k").unwrap();
        assert_eq!(host.version(), if save { "2.0.0" } else { "1.0.0" });
        assert_eq!(tree.inventory.query("name", Some("k")).count(), 1);
        let owner = tree.inventory.get("node_modules/a").unwrap();
        let plugin = tree.inventory.query("name", Some(child)).next().unwrap();
        assert_eq!(tree.edge_valid(&owner.edges_out["k"]), save);
        assert_eq!(tree.edge_valid(&plugin.edges_out["k"]), !save);
        assert!(tree.calc_dep_flags(Default::default())["node_modules/k"].peer);
    }
}

// npm/cli 7acc3775 #loadPeerSet, #8726. Reverse the roles. The
// parent's mandatory provider is already present, and --no-save skips
// rechecking the child's advisory peer even with strict mode enabled.
#[test]
fn mandatory_parent_peer_keeps_precedence_over_both_child_peer_types() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for save in [false, true] {
            check_child_of_mandatory_peer(strategy, save, true);
            check_child_of_mandatory_peer(strategy, save, false);
        }
    }
}

fn check_child_of_mandatory_peer(
    strategy: modpkg_arborist::InstallStrategy,
    save: bool,
    optional: bool,
) {
    let root = json!({"dependencies":{"a":"1"}});
    for (strict, force) in [(false, false), (true, false), (true, true)] {
        let result = Arborist::new(".")
            .with_install_strategy(strategy)
            .with_save(save)
            .with_strict_peer_deps(strict)
            .with_force_peer_deps(force)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "a" => {
                        pkg["dependencies"] = json!({"j":"1"});
                        pkg["peerDependencies"] = json!({"k":"2"});
                    }
                    "j" => {
                        pkg["peerDependencies"] = json!({"k":"1"});
                        pkg["peerDependenciesMeta"] = json!({"k":{"optional":optional}});
                    }
                    "k" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            });
        if (save || !optional) && strict && !force {
            assert_eq!(result.unwrap_err().code, "ERESOLVE");
            continue;
        }
        let tree = result.unwrap();
        let slot = if strategy == modpkg_arborist::InstallStrategy::Hoisted {
            "node_modules/j"
        } else {
            "node_modules/a/node_modules/j"
        };
        let edge = &tree.inventory.get(slot).unwrap().edges_out["k"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/k"));
        assert!(!tree.edge_valid(edge));
        assert_eq!(
            tree.inventory.get("node_modules/k").unwrap().version(),
            "2.0.0"
        );
        assert_eq!(tree.inventory.query("name", Some("k")).count(), 1);
    }
}

// npm/cli 7acc3775 #8726 and PlaceDep.replaceOldDep. A direct
// advisory visited after both branches can displace their shared
// provider. Each branch then has its own provider and valid peers.
#[test]
fn late_advisory_restores_each_independent_consumer_group() {
    let root = json!({"dependencies":{"z":"1","b":"1","c":"1"}});
    for direct in [false, true] {
        let tree = Arborist::new(".")
            .with_strict_peer_deps(true)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                match edge.name.as_str() {
                    "z" => {
                        pkg["peerDependencies"] = json!({"k":"2"});
                        pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                    }
                    "b" | "c" => {
                        let child = if edge.name == "b" { "j" } else { "x" };
                        pkg["dependencies"] = json!({(child):"1"});
                        if direct {
                            pkg["dependencies"]["k"] = json!("1");
                        }
                    }
                    "j" | "x" => pkg["peerDependencies"] = json!({"k":"1"}),
                    "k" => {}
                    _ => panic!("{edge:?}"),
                }
                Ok(pkg)
            })
            .unwrap();
        let flags = tree.calc_dep_flags(Default::default());
        assert!(flags["node_modules/k"].extraneous);
        assert_eq!(tree.inventory.query("name", Some("k")).count(), 3);
        for (owner, child) in [("b", "j"), ("c", "x")] {
            let prefix = format!("node_modules/{owner}/node_modules");
            let slot = format!("{prefix}/k");
            let plugin = format!("{prefix}/{child}");
            let edge = &tree.inventory.get(&plugin).unwrap().edges_out["k"];
            assert_eq!(edge.to.as_deref(), Some(slot.as_str()));
            assert!(tree.edge_valid(edge));
            assert_eq!(flags[slot.as_str()].peer, !direct);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and calc-dep-flags.js. A direct
// parent's peer wins even on dev and optional branches. Both incoming
// edges still contribute to the selected provider's flags.
#[test]
fn direct_peer_precedence_preserves_branch_flags() {
    for entry in ["dependencies", "devDependencies", "optionalDependencies"] {
        for child in ["dependencies", "optionalDependencies"] {
            for advisory in [false, true] {
                let root = json!({(entry):{"a":"1"}});
                let tree = Arborist::new(".")
                    .build_ideal_tree_at(root, None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => {
                                pkg[child] = json!({"j":"1"});
                                pkg["peerDependencies"] = json!({"k":"2"});
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":advisory}});
                            }
                            "j" => pkg["peerDependencies"] = json!({"k":"1"}),
                            "k" => pkg["version"] = json!(format!("{}.0.0", edge.spec)),
                            _ => panic!("{edge:?}"),
                        }
                        Ok(pkg)
                    })
                    .unwrap();
                let host = tree.inventory.get("node_modules/k").unwrap();
                let plugin = tree.inventory.get("node_modules/j").unwrap();
                assert_eq!(host.version(), "2.0.0");
                assert_eq!(tree.inventory.query("name", Some("k")).count(), 1);
                assert!(!tree.edge_valid(&plugin.edges_out["k"]));
                let flags = tree.calc_dep_flags(Default::default());
                let k = &flags["node_modules/k"];
                assert!(k.peer);
                assert_eq!(k.dev, entry == "devDependencies");
                assert_eq!(
                    k.optional,
                    entry == "optionalDependencies" || advisory && child == "optionalDependencies"
                );
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and PlaceDep.canPlace. Two consumers
// require the same peer. Their parent's advisory can no longer
// displace it with --force, while --no-save skips normal repairs.
#[test]
fn multiple_children_can_hold_the_shared_peer_against_a_parent_advisory() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    for strategy in [Hoisted, Nested, Shallow] {
        for save in [false, true] {
            for (strict, force) in [(false, false), (true, false), (true, true)] {
                let root = json!({"dependencies":{"a":"1"}});
                let result = Arborist::new(".")
                    .with_install_strategy(strategy)
                    .with_save(save)
                    .with_strict_peer_deps(strict)
                    .with_force_peer_deps(force)
                    .build_ideal_tree_at(root, None, &[], |edge| {
                        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                        match edge.name.as_str() {
                            "a" => {
                                pkg["dependencies"] = json!({"j":"1","x":"1"});
                                pkg["peerDependencies"] = json!({"k":"2"});
                                pkg["peerDependenciesMeta"] = json!({"k":{"optional":true}});
                            }
                            "j" | "x" => pkg["peerDependencies"] = json!({"k":"1"}),
                            "k" => pkg["version"] = json!(format!("{}.0.0", edge.spec)),
                            _ => panic!("{edge:?}"),
                        }
                        Ok(pkg)
                    });
                if !force && (strict || save) {
                    assert_eq!(result.unwrap_err().code, "ERESOLVE");
                    continue;
                }
                let tree = result.unwrap();
                let provider = tree.inventory.get("node_modules/k").unwrap();
                assert_eq!(provider.version(), "1.0.0");
                assert_eq!(provider.edges_in.len(), 3);
                assert_eq!(tree.inventory.query("name", Some("k")).count(), 1);
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and PlaceDep. The ordinary child
// of a conflicting peer consumer is resolved from the final placement.
#[test]
fn ordinary_dependencies_follow_the_competing_consumer() {
    use modpkg_arborist::InstallStrategy::{Hoisted, Nested, Shallow};

    let nested = "node_modules/a/node_modules/j/node_modules/d";
    let shallow = "node_modules/a/node_modules/d";
    let owner = "node_modules/a/";
    for (strategy, prefix, child) in [
        (Hoisted, "", "node_modules/d"),
        (Shallow, owner, shallow),
        (Nested, owner, nested),
    ] {
        for optional in [false, true] {
            let root = json!({"dependencies":{"a":"1"}});
            let tree = Arborist::new(".")
                .with_install_strategy(strategy)
                .with_strict_peer_deps(optional)
                .with_save(!optional)
                .build_ideal_tree_at(root, None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    match edge.name.as_str() {
                        "a" => {
                            pkg["dependencies"] = json!({"j":"1"});
                            pkg["peerDependencies"] = json!({"k":"2"});
                        }
                        "j" => {
                            pkg["peerDependencies"] = json!({"k":"1"});
                            pkg["peerDependenciesMeta"] = json!({"k":{"optional":optional}});
                            pkg["dependencies"] = json!({"d":"1"});
                        }
                        "k" | "d" => {}
                        _ => panic!("{edge:?}"),
                    }
                    Ok(pkg)
                })
                .unwrap();
            let loc = format!("{prefix}node_modules/j");
            let plugin = tree.inventory.get(&loc).unwrap();
            let request = &plugin.edges_out["d"];
            assert_eq!(request.from, loc);
            assert_eq!(request.to.as_deref(), Some(child));
            assert!(tree.edge_valid(request));
            assert_eq!(
                tree.inventory.get("node_modules/k").unwrap().version(),
                "2.0.0"
            );
        }
    }
}

// npm/cli 7acc3775 #fixDepFlags and calc-dep-flags.js after replacing
// either endpoint. Immediately after lock replay the ancestor keeps
// its dev flag. A new optional peer edge also counts the other path,
// even when that peer is invalid.
#[test]
fn replacing_a_pruned_peer_endpoint_recomputes_the_ancestor_flags() {
    use modpkg_arborist::{Flags, Node, Shrinkwrap};

    let root = json!({"name":"root","dependencies":{"a":"1"},"devDependencies":{"k":"2"}});
    let consumer = "node_modules/a/node_modules/j";
    let private = "node_modules/a/node_modules/k";
    let top = "node_modules/k";
    let plugin = |version: &str, request: &str| {
        json!({
            "name":"j","version":version,"peerDependencies":{"k":request},
            "peerDependenciesMeta":{"k":{"optional":true}}
        })
    };
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"requires":true,"packages":{
            "":root,
            "node_modules/a":{"version":"1.0.0","dependencies":{"j":"1"}},
            (consumer):plugin("1.0.0","1"),
            (private):{"version":"1.0.0","extraneous":true,"optional":true,"peer":true},
            (top):{"version":"2.0.0","dev":true}
        }
    }))
    .unwrap();
    let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let replay = || {
        let tree = Arborist::build_ideal_tree_with_lock(root.clone(), Some(&prior), |edge| {
            panic!("unexpected fetch {edge:?}")
        })
        .unwrap();
        assert!(tree.inventory.get(private).is_none());
        let before = tree.calc_dep_flags(Flags::default())[top];
        assert!(before.dev && !before.dev_optional);
        tree
    };
    for replace_consumer in [true, false] {
        let mut tree = replay();
        let replacement = if replace_consumer {
            Node::new(consumer, plugin("1.1.0", "2"))
        } else {
            Node::new(top, json!({"name":"k","version":"2.1.0"}))
        };
        tree.inventory.add(replacement.unwrap());
        tree.reload_edges().unwrap();
        let peer = &tree.inventory.get(consumer).unwrap().edges_out["k"];
        assert_eq!(tree.edge_valid(peer), replace_consumer);
        let flags = tree.calc_dep_flags(Flags::default())[top];
        assert!(flags.dev_optional && !flags.dev && !flags.optional && !flags.peer);
        let mut omit = Flags {
            dev: true,
            ..Default::default()
        };
        assert!(!tree.should_omit_at(top, flags, omit));
        omit.optional = true;
        assert!(tree.should_omit_at(top, flags, omit));
    }

    // npm 11.21.3 reattaches j's edge when a new private k is added and
    // then detached. Even an invalid edge participates in calc-dep-flags.
    for version in ["1.0.0", "3.0.0"] {
        let mut tree = replay();
        let pkg = json!({"name":"k","version":version});
        tree.inventory.add(Node::new(private, pkg).unwrap());
        tree.reload_edges().unwrap();
        let peer = &tree.inventory.get(consumer).unwrap().edges_out["k"];
        assert_eq!(peer.to.as_deref(), Some(private));
        assert_eq!(tree.edge_valid(peer), version == "1.0.0");
        assert!(tree.calc_dep_flags(Flags::default())[top].dev);
        assert!(tree.inventory.delete(private).is_some());
        tree.reload_edges().unwrap();
        let peer = &tree.inventory.get(consumer).unwrap().edges_out["k"];
        assert_eq!(peer.to.as_deref(), Some(top));
        let flags = tree.calc_dep_flags(Flags::default())[top];
        assert!(flags.dev_optional && !flags.dev && !flags.optional && !flags.peer);
    }

    // npm 11.21.3 after replacing a.package and recalculating flags.
    // An owner edit can change the route to j without replacing j or k.
    for field in [Some("dependencies"), Some("optionalDependencies"), None] {
        let mut tree = replay();
        let mut pkg = json!({"name":"a","version":"1.1.0"});
        if let Some(key) = field {
            pkg[key] = json!({"j":"1"});
        }
        tree.inventory.add(Node::new("node_modules/a", pkg).unwrap());
        tree.reload_edges().unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        assert_eq!(flags[consumer].extraneous, field.is_none());
        assert_eq!(flags[top].dev, field.is_none());
        assert_eq!(flags[top].dev_optional, field.is_some());
        assert!(!flags[top].optional && !flags[top].peer);
    }

    // npm 11.21.3 after resetting flags on a new project manifest.
    // Without the direct pin only the optional peer remains, keeping
    // the provider extraneous but clearing its obsolete dev flags.
    for (field, optional, peer, extraneous) in [
        (None, true, true, true),
        (Some("dependencies"), false, false, false),
        (Some("optionalDependencies"), true, false, false),
        (Some("peerDependencies"), false, true, false),
    ] {
        let mut tree = replay();
        let mut pkg = json!({"name":"root","dependencies":{"a":"1"}});
        if let Some(key) = field {
            pkg[key]["k"] = json!("2");
        }
        tree.inventory.add(Node::new("", pkg).unwrap());
        tree.reload_edges().unwrap();
        let flags = tree.calc_dep_flags(Flags::default())[top];
        assert!(!flags.dev && !flags.dev_optional);
        assert_eq!(flags.peer, peer);
        assert_eq!(flags.optional, optional);
        assert_eq!(flags.extraneous, extraneous);
    }
}

// npm/cli 7acc3775 #findHoistableNode, calc-dep-flags.js and reify.js.
// npm 11.21.3 reify({omit}) with a locked alias and local extraction:
// a production plugin's optional peer supplies a second path through
// a dev-only owner, but cannot remove the peer flag of a peer owner.
#[test]
fn promoted_peer_alias_and_its_leaf_follow_both_paths_during_reify() {
    check_reified_alias("npm:@org/real@2", "npm:@org/real@2");
}

// npm 11.21.3 reify with a tagged owner and a range-based peer.
// The alias and its leaf retain the ordinary owner's path to the root.
#[test]
fn promoted_tagged_alias_and_its_leaf_follow_both_paths_during_reify() {
    check_reified_alias("npm:@org/real@latest", "npm:@org/real@2");
}

// npm 11.21.3 reify with a bare peer tag and a tagged alias owner.
// The peer constrains the slot without changing the selected registry name.
#[test]
fn bare_peer_tags_preserve_alias_flags_in_both_locks_and_on_disk() {
    check_reified_alias("npm:@org/real@latest", "next");
}

fn check_reified_alias(request: &str, advisory: &str) {
    use modpkg_arborist::{Flags, ReifyOptions, Shrinkwrap};
    use std::fs;

    let slot = "node_modules/util";
    let prior = "node_modules/b/node_modules/util";
    let leaf = "node_modules/leaf";
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let mut root = json!({"name":"root","dependencies":{"plugin":"1"}});
        root[field]["b"] = json!("1");
        let mut data = json!({
            "lockfileVersion":3,"requires":true,"packages":{
                "":root,
                "node_modules/b":{
                    "name":"b","version":"1.0.0","dependencies":{"util":request}
                },
                "node_modules/plugin":{
                    "name":"plugin","version":"1.0.0",
                    "peerDependencies":{"util":advisory},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"name":"retired","version":"1.0.0"},
                (prior):{"name":"@org/real","version":"2.0.0","dependencies":{"leaf":"1"}},
                (leaf):{"name":"leaf","version":"1.0.0"}
            }
        });
        if request.ends_with("@latest") {
            let url = "https://registry.npmjs.org/@org/real/-/real-2.0.0.tgz";
            data["packages"][prior]["resolved"] = json!(url);
        }
        let lock = Shrinkwrap::from_json(data).unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for (dev, optional, peer) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path();
            fs::write(path.join("package.json"), root.to_string()).unwrap();
            let arb = Arborist::new(path);
            let tree = arb
                .build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                    panic!("unexpected request for {edge:?}")
                })
                .unwrap();
            let public = tree.lockfile_v3().unwrap();
            let rows = &public["packages"];
            assert!(rows.get(prior).is_none());
            assert_eq!(rows[slot]["name"], "@org/real");
            let options = ReifyOptions {
                omit: Flags {
                    dev,
                    optional,
                    peer,
                    ..Default::default()
                },
                ..Default::default()
            };
            arb.reify_tree(tree, options, |node, dest| {
                fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
            let bytes = fs::read(path.join("node_modules/.package-lock.json")).unwrap();
            let hidden: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            for loc in ["node_modules/b", slot, leaf] {
                let shared = field == "devDependencies" && loc != "node_modules/b";
                let omit = match field {
                    "devDependencies" => dev && (!shared || optional),
                    "optionalDependencies" => optional,
                    "peerDependencies" => peer,
                    _ => false,
                };
                assert_eq!(rows[loc]["devOptional"] == true, shared);
                assert_eq!(rows[loc]["peer"] == true, field == "peerDependencies");
                assert_eq!(rows[loc]["optional"] == true, field == "optionalDependencies");
                let entry = hidden["packages"].get(loc);
                assert_eq!(entry, (!omit).then_some(&rows[loc]), "{field} {loc}");
                assert_eq!(path.join(loc).join("package.json").is_file(), !omit);
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and lib/dep-valid.js tag.
// npm 11.21.3 buildIdealTree reuses a locked nested tag without fetching.
#[test]
fn advisory_promotion_reuses_dist_tags_on_owners_and_peers() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    for (owner, name, peer, repeated) in [
        ("latest", "util", "2", false),
        ("beta", "util", "2", false),
        ("npm:@org/real@latest", "@org/real", "npm:@org/real@2", false),
        ("npm:@org/real@next", "@org/real", "npm:@org/real@2", false),
        ("2", "util", "latest", false),
        ("2", "util", "beta", true),
        ("latest", "util", "next", true),
        ("npm:@org/real@2", "@org/real", "npm:@org/real@latest", false),
        ("npm:@org/real@2", "@org/real", "npm:@org/real@next", true),
        ("npm:@org/real@beta", "@org/real", "npm:@org/real@next", true),
        ("npm:@org/real@2", "@org/real", "next", false),
        ("npm:@org/real@next", "@org/real", "next", true),
    ] {
        let mut root = json!({
            "name":"root","dependencies":{"plugin":"1"},"devDependencies":{"b":"1"}
        });
        let file = name.rsplit('/').next().unwrap();
        let url = format!("https://registry.npmjs.org/{name}/-/{file}-2.0.0.tgz");
        if repeated {
            root["dependencies"]["other"] = json!("1");
        }
        let mut data = json!({
            "lockfileVersion":3,"requires":true,"packages":{
                "":root,
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":owner}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":peer},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"name":"retired","version":"1.0.0"},
                (nested):{"name":name,"version":"2.0.0","resolved":url,
                    "dependencies":{"leaf":"1"}},
                "node_modules/leaf":{"version":"1.0.0"}
            }
        });
        if repeated {
            let second = data["packages"]["node_modules/plugin"].clone();
            data["packages"]["node_modules/other"] = second;
        }
        let lock = Shrinkwrap::from_json(data).unwrap();
        let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let tree = Arborist::build_ideal_tree_with_lock(root, Some(&prior), |edge| {
            panic!("unexpected fetch for {owner}: {edge:?}")
        })
        .unwrap();
        assert!(tree.inventory.get(nested).is_none());
        let provider = tree.inventory.get(slot).unwrap();
        assert_eq!(provider.package_name(), name);
        assert_eq!(provider.edges_in.len(), if repeated { 3 } else { 2 });
        assert_eq!(provider.package["resolved"], url);
        // npm 11.21.3 install --offline --package-lock-only retains only
        // the selected pin, and records the real name only for aliases.
        let mut pin = json!({
            "version":"2.0.0","resolved":url,"devOptional":true,"dependencies":{"leaf":"1"}
        });
        if name != "util" {
            pin["name"] = json!(name);
        }
        let lock = tree.lockfile_v3().unwrap();
        let rows = &lock["packages"];
        let leaf = json!({"version":"1.0.0","devOptional":true});
        assert_eq!(rows[slot], pin);
        assert_eq!(rows["node_modules/leaf"], leaf);
        assert!(rows.get(nested).is_none());
        let flags = tree.calc_dep_flags(Flags::default());
        for path in [slot, "node_modules/leaf"] {
            assert!(flags[path].dev_optional);
            assert!(!flags[path].dev && !flags[path].optional && !flags[path].peer);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode. npm 11.21.3 retains a nested
// sibling's tagged request while moving its provider to the project.
#[test]
fn a_sibling_tag_consumer_follows_the_promoted_optional_peer() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    let slot = "node_modules/util";
    let prior = "node_modules/b/node_modules/util";
    let helper = "node_modules/b/node_modules/helper";
    for (name, range, tag) in [
        ("util", "2", "latest"),
        ("@org/real", "npm:@org/real@2", "npm:@org/real@latest"),
    ] {
        let root = json!({
            "name":"root","dependencies":{"plugin":"1"},"devDependencies":{"b":"1"}
        });
        let file = name.rsplit('/').next().unwrap();
        let url = format!("https://registry.npmjs.org/{name}/-/{file}-2.0.0.tgz");
        for field in ["dependencies", "optionalDependencies", "peerDependencies"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"requires":true,"packages":{
                    "":root,
                    "node_modules/b":{
                        "version":"1.0.0","dependencies":{"util":range,"helper":"1"}
                    },
                    (helper):{"version":"1.0.0",(field):{"util":tag}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":range},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    (slot):{"name":"retired","version":"1.0.0"},
                    (prior):{"name":name,"version":"2.0.0","resolved":url,
                        "dependencies":{"leaf":"1"}},
                    "node_modules/leaf":{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::new(".")
                .build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                    panic!("unexpected fetch {edge:?}")
                })
                .unwrap();
            assert!(tree.inventory.get(prior).is_none());
            let edge = &tree.inventory.get(helper).unwrap().edges_out["util"];
            assert_eq!(edge.to.as_deref(), Some(slot));
            assert!(tree.edge_valid(edge));
            let flags = tree.calc_dep_flags(Flags::default());
            assert!(flags[helper].dev);
            assert!(flags[slot].dev_optional);
            assert!(flags["node_modules/leaf"].dev_optional);
        }
    }
}
