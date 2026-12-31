//! Fixture-driven ports from npm/cli test/arborist/build-ideal-tree.js.
use modpkg_arborist::{Arborist, EdgeType, Error, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write(root: &Path, loc: &str, pkg: &Value) {
    let dir = root.join(loc);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn workspace_edits_and_stale_dependencies() {
    for stale in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = json!({"name":"root","workspaces":["workspace-a","workspace-b"]});
        let a = json!({"name":"workspace-a","version":"1.0.0"});
        let b = json!({"name":"workspace-b","version":"1.0.0"});
        write(dir.path(), "", &root);
        let mut arb = Arborist::new(dir.path());
        let lock = if stale {
            let lock = json!({"name":"root","lockfileVersion":2,"requires":true,"packages":{
 "":root,"node_modules/workspace-a":{"resolved":"workspace-a","link":true},"node_modules/workspace-b":{"resolved":"workspace-b","link":true},
 "workspace-a":{"name":"workspace-a","version":"1.0.0","dependencies":{"workspace-b":"1.0.0"}},"workspace-b":b},
 "dependencies":{"workspace-a":{"version":"file:workspace-a","requires":{"workspace-b":"1.0.0"}},"workspace-b":{"version":"file:workspace-b"}}});
            fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
            write(
                dir.path(),
                "workspace-a",
                &json!({"name":"workspace-a","version":"2.0.0","dependencies":{"workspace-b":"2.0.0"}}),
            );
            write(
                dir.path(),
                "workspace-b",
                &json!({"name":"workspace-b","version":"2.0.0"}),
            );
            Some(arb.load_virtual().unwrap())
        } else {
            write(dir.path(), "workspace-a", &a);
            write(dir.path(), "workspace-b", &b);
            let mut overlay = a.clone();
            overlay["dependencies"] = json!({"workspace-b":"^1.0.0"});
            arb = arb.with_workspace_manifest("workspace-a", overlay).unwrap();
            None
        };
        let tree = arb
            .build_ideal_tree_at(root.clone(), lock.as_ref(), &[], |_| {
                panic!("valid workspace fetched from registry")
            })
            .unwrap();
        for name in ["workspace-a", "workspace-b"] {
            let edge = &tree.root().unwrap().edges_out[name];
            assert!(tree.edge_valid(edge) && edge.workspace());
            let node = tree.inventory.get(edge.to.as_ref().unwrap()).unwrap();
            assert_eq!(node.target.as_deref(), Some(name));
            assert_eq!(
                node.version.as_deref(),
                Some(if stale { "2.0.0" } else { "1.0.0" })
            );
        }
        let dep = &tree.inventory.get("workspace-a").unwrap().edges_out["workspace-b"];
        assert!(tree.edge_valid(dep));
        assert_eq!(dep.to, tree.root().unwrap().edges_out["workspace-b"].to);
        assert_eq!(tree.inventory.iter().len(), 5);

        // npm/cli 7acc3775 "workspace nodes are used instead of fetching
        // manifests when they are valid". #problemEdges checks workspace
        // validity before update.names, even with a stale v2 lock.
        let updated = arb
            .with_named_update(true)
            .build_ideal_tree_at(root, lock.as_ref(), &["workspace-b".into()], |edge| {
                panic!("unexpected registry request for {}", edge.name)
            })
            .unwrap();
        let dep = &updated.inventory.get("workspace-a").unwrap().edges_out["workspace-b"];
        assert!(updated.edge_valid(dep));
        assert_eq!(dep.to.as_deref(), Some("node_modules/workspace-b"));
        assert_eq!(updated.inventory.iter().len(), 5);
    }
}

#[test]
fn workspace_peer_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let root =
        json!({"name":"root","dependencies":{"workspace-a":"*"},"workspaces":["workspace-a"]});
    write(dir.path(), "", &root);
    write(
        dir.path(),
        "workspace-a",
        &json!({"name":"workspace-a","version":"1.0.0","dependencies":{"foo":">=1.0.0"}}),
    );
    let tree = Arborist::new(dir.path())
        .build_ideal_tree_at(root, None, &["foo".into()], |edge| {
            assert_eq!(edge.name, "foo");
            Ok(json!({"name":"foo","version":"1.0.0","peerDependencies":{"workspace-a":"1.0.0"}}))
        })
        .unwrap();
    let peer = &tree.inventory.get("node_modules/foo").unwrap().edges_out["workspace-a"];
    assert!(tree.edge_valid(peer) && peer.peer());
    assert_eq!(peer.to.as_deref(), Some("node_modules/workspace-a"));
    assert_eq!(tree.inventory.iter().len(), 4);
}

#[test]
fn optional_peer_presence_and_reuse() {
    let host = json!({"name":"host","version":"1.0.0","peerDependencies":{"plugin":"^1.0.0"},"peerDependenciesMeta":{"plugin":{"optional":true}}});
    let other = json!({"name":"other","version":"1.0.0","dependencies":{"plugin":"^1.0.0"}});
    let plugin = json!({"name":"plugin","version":"1.0.0"});
    for (required, installed) in [(false, false), (true, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let arb = Arborist::new(dir.path());
        let mut root = json!({"dependencies":{}});
        if required {
            root["dependencies"]["other"] = "^1.0.0".into();
        }
        write(dir.path(), "", &root);
        let actual = if installed {
            write(dir.path(), "node_modules/other", &other);
            write(dir.path(), "node_modules/plugin", &plugin);
            Some(arb.load_actual().unwrap())
        } else {
            None
        };
        root["dependencies"]["host"] = "^1.0.0".into();
        let tree = arb
            .build_ideal_tree_at(root, actual.as_ref(), &[], |edge| {
                Ok(match edge.name.as_str() {
                    "host" => host.clone(),
                    "other" if !installed => other.clone(),
                    "plugin" if !installed && required => plugin.clone(),
                    name => panic!("unexpected fetch of {name}"),
                })
            })
            .unwrap();
        let node = tree.inventory.get("node_modules/host").unwrap();
        assert_eq!(node.version.as_deref(), Some("1.0.0"));
        let edge = &node.edges_out["plugin"];
        assert_eq!(edge.kind, EdgeType::PeerOptional);
        assert_eq!(
            edge.to.as_deref(),
            required.then_some("node_modules/plugin")
        );
        assert_eq!(tree.edge_error(edge), None);
        if required {
            assert_eq!(
                tree.inventory
                    .get("node_modules/plugin")
                    .unwrap()
                    .version
                    .as_deref(),
                Some("1.0.0")
            );
        }
    }
}

#[test]
fn optional_peer_prefers_existing_matching_version() {
    optional_peer_resolution(&[], "29.0.0");
}

#[test]
fn optional_peer_named_update_skips_reuse() {
    optional_peer_resolution(&["jest-util".into()], "30.0.0");
}

fn optional_peer_resolution(updates: &[String], expected: &str) {
    let root =
        json!({"dependencies":{"jest":"^29.0.0","ts-jest":"^29.0.0","@types/jest":"^28.0.0"}});
    let mut count = 0;
    let tree = Arborist::build_ideal_tree_with_updates(root, None, updates, |edge| {
        Ok(match edge.name.as_str() {
            "jest" => {
                json!({"name":"jest","version":"29.0.0","dependencies":{"jest-util":"^29.0.0"}})
            }
            "ts-jest" => json!({
                "name":"ts-jest","version":"29.0.0",
                "peerDependencies":{"jest":"^29.0.0","jest-util":"^29.0.0 || ^30.0.0"},
                "peerDependenciesMeta":{"jest-util":{"optional":true}}
            }),
            "@types/jest" => {
                json!({"name":"@types/jest","version":"28.0.0","dependencies":{"expect":"^28.0.0"}})
            }
            "expect" => {
                json!({"name":"expect","version":"28.0.0","dependencies":{"jest-util":"^28.0.0"}})
            }
            "jest-util" => {
                count += 1;
                let version = ["30.0.0", "29.0.0", "28.0.0"]
                    .into_iter()
                    .find(|v| modpkg_node_semver::satisfies(v, &edge.spec))
                    .unwrap();
                json!({"name":"jest-util","version":version})
            }
            _ => panic!("unexpected request for {}", edge.name),
        })
    })
    .unwrap();
    assert_eq!(count, 2 + updates.len());
    if !updates.is_empty() {
        assert_eq!(
            tree.inventory
                .get("node_modules/jest/node_modules/jest-util")
                .unwrap()
                .version
                .as_deref(),
            Some("29.0.0")
        );
    }
    let loc = "node_modules/jest-util";
    assert_eq!(
        tree.inventory.get(loc).unwrap().version.as_deref(),
        Some(expected)
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/ts-jest")
            .unwrap()
            .edges_out["jest-util"]
            .to
            .as_deref(),
        Some(loc)
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/expect/node_modules/jest-util")
            .unwrap()
            .version
            .as_deref(),
        Some("28.0.0")
    );
}

#[test]
fn load_error_precedes_peer_conflict() {
    for root in [
        json!({"dependencies":{"react":"^99.0.0","react-dom":"18.2.0"}}),
        json!({"dependencies":{"a":"1.0.0","x":"^99.0.0"}}),
    ] {
        let err=Arborist::build_ideal_tree(root,|edge|{
 if edge.spec=="^99.0.0"{return Err(Error::new("ETARGET","missing registry version"))}
 Ok(match edge.name.as_str(){
 "react-dom"=>json!({"name":"react-dom","version":"18.2.0","peerDependencies":{"react":"^18.2.0"}}),
 "react"=>json!({"name":"react","version":"18.2.0"}),
 "a"=>json!({"name":"a","version":"1.0.0","peerDependencies":{"b":"^1.0.0","x":"^1.0.0"}}),
 "b"=>json!({"name":"b","version":"1.0.0","peerDependencies":{"x":"^1.0.0"}}),
 "x"=>json!({"name":"x","version":"1.0.0"}),
 _=>unreachable!(),
 })
 }).unwrap_err();
        assert_eq!(err.code, "ETARGET");
    }
}

#[test]
fn tab_indented_manifest() {
    let root = json!({"name":"pkg","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}});
    let text = serde_json::to_string_pretty(&root)
        .unwrap()
        .replace("  ", "\t");
    let tree = Arborist::build_ideal_tree(root, |_| Ok(json!({"name":"abbrev","version":"1.1.1"})))
        .unwrap();
    let lock = tree.lockfile().unwrap();
    let bytes = Shrinkwrap::render(&lock, text.as_bytes()).unwrap();
    assert!(bytes.contains("\n\t\"packages\":"));
    assert!(bytes.contains("\n\t\t\"node_modules/abbrev\":"));
}

#[test]
fn named_update_does_not_create_an_unrequested_optional_peer() {
    let root = json!({"dependencies":{"host":"^1.0.0"}});
    let tree = Arborist::build_ideal_tree_with_updates(root, None, &["plugin".into()], |edge| {
        assert_eq!(edge.name, "host");
        Ok(json!({
            "name":"host","version":"1.0.0",
            "peerDependencies":{"plugin":"^1.0.0"},
            "peerDependenciesMeta":{"plugin":{"optional":true}}
        }))
    })
    .unwrap();
    assert!(tree.inventory.get("node_modules/plugin").is_none());
}

// npm/cli #5222. The new plugin points back at its already installed
// consumer. Resolving that peer can detach the plugin being processed.
#[test]
fn circular_optional_peer_can_back_off_an_added_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let mut root =
        json!({"name":"test-5222","version":"1.0.0","devDependencies":{"host":"^1.0.0"}});
    let host = json!({
        "name":"host","version":"1.0.0",
        "peerDependencies":{"plugin":"^1.0.0"},
        "peerDependenciesMeta":{"plugin":{"optional":true}}
    });
    write(tmp.path(), "", &root);
    write(tmp.path(), "node_modules/host", &host);
    let actual = arb.load_actual().unwrap();
    root["devDependencies"]["plugin"] = json!("*");
    let mut versions = Vec::new();
    let tree = arb
        .build_ideal_tree_at(root, Some(&actual), &["plugin".into()], |edge| {
            if edge.name == "host" {
                return Ok(host.clone());
            }
            assert_eq!(edge.name, "plugin");
            let version = if edge.spec == "*" { "2.0.0" } else { "1.0.0" };
            versions.push(version);
            Ok(json!({"name":"plugin","version":version,"peerDependencies":{"host":"*"}}))
        })
        .unwrap();
    assert_eq!(versions, ["2.0.0", "1.0.0"]);
    let plugin = tree.inventory.get("node_modules/plugin").unwrap();
    assert_eq!(plugin.version.as_deref(), Some("1.0.0"));
    assert_eq!(
        plugin.edges_out["host"].to.as_deref(),
        Some("node_modules/host")
    );
    assert!(tree.edge_valid(&tree.inventory.get("node_modules/host").unwrap().edges_out["plugin"]));
}

#[test]
fn optional_peer_reuses_a_concrete_provider_with_other_requests_pending() {
    let root = json!({"dependencies":{"a":"1","b":"1","plugin":"1","z":"1"}});
    let mut fetched = Vec::new();
    let tree = Arborist::build_ideal_tree(root, |edge| {
        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
        match edge.name.as_str() {
            "a" => pkg["dependencies"] = json!({"util":"^28 || ^30"}),
            "b" => pkg["dependencies"] = json!({"util":"^29"}),
            "z" => pkg["dependencies"] = json!({"util":"^27"}),
            "plugin" => {
                pkg["peerDependencies"] = json!({"util":"^29 || ^30"});
                pkg["peerDependenciesMeta"] = json!({"util":{"optional":true}});
            }
            "util" => {
                fetched.push(edge.spec.clone());
                pkg["version"] = match edge.spec.as_str() {
                    "^28 || ^30" => "28.0.0",
                    "^29" => "29.0.0",
                    "^27" => "27.0.0",
                    other => panic!("unexpected peer fetch {other}"),
                }
                .into();
            }
            other => panic!("unexpected package {other}"),
        }
        Ok(pkg)
    })
    .unwrap();
    assert_eq!(fetched, ["^28 || ^30", "^29", "^27"]);
    for (owner, path, version) in [
        ("a", "node_modules/a/node_modules/util", "28.0.0"),
        ("b", "node_modules/util", "29.0.0"),
        ("plugin", "node_modules/util", "29.0.0"),
        ("z", "node_modules/z/node_modules/util", "27.0.0"),
    ] {
        let node = tree
            .inventory
            .get(&format!("node_modules/{owner}"))
            .unwrap();
        let edge = &node.edges_out["util"];
        assert!(tree.edge_valid(edge));
        assert_eq!(edge.to.as_deref(), Some(path));
        assert_eq!(tree.inventory.get(path).unwrap().version(), version);
    }
    let duplicate = "node_modules/b/node_modules/util";
    assert!(tree.inventory.get(duplicate).is_none());
}

// npm/cli 7acc3775 build-ideal-tree.js #9249. With no earlier
// incompatible request, npm 11.21.3 keeps the ordinary provider
// even when update.names includes the optional peer.
#[test]
fn named_optional_peer_update_does_not_displace_the_first_compatible_owner() {
    for plugin in ["a-plugin", "z-plugin"] {
        // An optional first owner can also establish the stable pin.
        // A later production range then makes it non-optional.
        for (field, later) in [
            ("dependencies", None),
            ("dependencies", Some("^28")),
            ("optionalDependencies", Some("^28 || ^29")),
        ] {
            let mut root = json!({"dependencies":{"jest":"29",(plugin):"29"}});
            if later.is_some() {
                root["dependencies"]["z-owner"] = "28".into();
            }
            let tree = Arborist::build_ideal_tree_with_updates(
                root,
                None,
                &["jest-util".into()],
                |edge| {
                    Ok(match edge.name.as_str() {
                        "jest" => json!({
                            "name":"jest","version":"29.0.0",(field):{"jest-util":"^29"}
                        }),
                        "z-owner" => json!({
                            "name":"z-owner","version":"28.0.0","dependencies":{"jest-util":later}
                        }),
                        "jest-util" => {
                            let version = match edge.spec.as_str() {
                                "^28" => "28.0.0",
                                "^29" | "^28 || ^29" => "29.0.0",
                                "^29 || ^30" => "30.0.0",
                                _ => panic!("unexpected request {edge:?}"),
                            };
                            json!({"name":"jest-util","version":version})
                        }
                        _ if edge.name == plugin => json!({
                            "name":plugin,"version":"29.0.0",
                            "peerDependencies":{"jest":"29","jest-util":"^29 || ^30"},
                            "peerDependenciesMeta":{"jest-util":{"optional":true}}
                        }),
                        _ => panic!("unexpected request {edge:?}"),
                    })
                },
            )
            .unwrap();
            let slot = "node_modules/jest-util";
            let provider = tree.inventory.get(slot).unwrap();
            assert_eq!(provider.version(), "29.0.0");
            let consumer = tree
                .inventory
                .get(&format!("node_modules/{plugin}"))
                .unwrap();
            assert_eq!(consumer.edges_out["jest-util"].to.as_deref(), Some(slot));
            let private = "node_modules/jest/node_modules/jest-util";
            assert!(tree.inventory.get(private).is_none());
            let nested = "node_modules/z-owner/node_modules/jest-util";
            assert_eq!(tree.inventory.get(nested).is_some(), later == Some("^28"));
            let flags = tree.calc_dep_flags(Default::default());
            assert!(!flags[slot].peer && !flags[slot].optional);
        }
    }
}

// npm/cli 7acc3775 lib/arborist/build-ideal-tree.js #problemEdges:
// a registry package can also consume a satisfying workspace link.
#[test]
fn named_update_reuses_workspaces_from_transitive_registry_requests() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","workspaces":["local"],"dependencies":{"app":"1"}});
    write(dir.path(), "", &root);
    write(
        dir.path(),
        "local",
        &json!({"name":"local","version":"1.0.0"}),
    );
    let tree = Arborist::new(dir.path())
        .with_named_update(true)
        .build_ideal_tree_at(root, None, &["local".into()], |edge| {
            assert_eq!(edge.name, "app");
            Ok(json!({"name":"app","version":"1.0.0","dependencies":{"local":"^1"}}))
        })
        .unwrap();
    let edge = &tree.inventory.get("node_modules/app").unwrap().edges_out["local"];
    assert!(tree.edge_valid(edge));
    assert_eq!(edge.to.as_deref(), Some("node_modules/local"));
}
