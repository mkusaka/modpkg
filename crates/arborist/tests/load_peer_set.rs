//! Ported from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js
//! and test/place-dep.js. Fixture inputs from the pinned npm/cli revision.
use modpkg_arborist::{Arborist, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn fixture(scenario: &str) -> Tree {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/test-conflicted-optional-peer-dep");
    let read = |name: &str| {
        serde_json::from_slice::<Value>(&fs::read(base.join(name).join("package.json")).unwrap())
            .unwrap()
    };
    let registry = [
        "meta-peer",
        "meta-peer-optional",
        "has-peer",
        "has-peer-optional",
        "peer/1",
        "peer/2",
    ]
    .map(read);
    Arborist::build_ideal_tree(read(scenario), |edge| {
        Ok(registry
            .iter()
            .find(|pkg| {
                pkg["name"] == edge.name
                    && modpkg_node_semver::satisfies(pkg["version"].as_str().unwrap(), &edge.spec)
            })
            .unwrap()
            .clone())
    })
    .unwrap()
}

#[test]
fn nest_when_peer_optional_conflicts() {
    let tree = fixture("nest-peer-optional");
    let name = "@isaacs/test-conflicted-optional-peer-dep-peer";
    let required = "@isaacs/test-conflicted-optional-peer-dep-has-peer";
    let optional = "@isaacs/test-conflicted-optional-peer-dep-has-peer-optional";
    let meta = "@isaacs/test-conflicted-optional-peer-dep-meta-peer-optional";
    assert_eq!(tree.inventory.query("name", Some(name)).count(), 2);
    for (prefix, consumer, version) in [
        ("node_modules/".to_owned(), required, "1.0.0"),
        (
            format!("node_modules/{meta}/node_modules/"),
            optional,
            "2.0.0",
        ),
    ] {
        let host = tree.inventory.get(&format!("{prefix}{consumer}")).unwrap();
        let peer = tree.inventory.get(&format!("{prefix}{name}")).unwrap();
        assert_eq!(host.edges_out[name].to.as_ref(), Some(&peer.location));
        assert_eq!(peer.version.as_deref(), Some(version));
    }
    assert!(tree
        .inventory
        .get(&format!("node_modules/{optional}"))
        .is_none());
}

#[test]
fn omit_peer_optional_when_not_needed() {
    let tree = fixture("omit-peer-optional");
    assert_eq!(
        tree.inventory
            .query(
                "name",
                Some("@isaacs/test-conflicted-optional-peer-dep-peer")
            )
            .count(),
        0
    );
}

#[test]
fn nest_peer_set_of_non_root_dep() {
    let tree = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1","k":"2"}}), |edge| {
        Ok(match edge.name.as_str() {
            "a" => json!({"name":"a","version":"1.0.0","dependencies":{"b":"1"}}),
            "b" => json!({"name":"b","version":"1.0.0","peerDependencies":{"y":"1"}}),
            "k" => json!({"name":"k","version":"2.0.0","dependencies":{"x":"2"}}),
            "x" => json!({"name":"x","version":"2.0.0","peerDependencies":{"y":"2"}}),
            "y" => json!({"name":"y","version":format!("{}.0.0",edge.spec)}),
            _ => panic!("unexpected dependency"),
        })
    })
    .unwrap();
    assert_eq!(
        tree.inventory
            .get("node_modules/y")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    let x = tree.inventory.get("node_modules/k/node_modules/x").unwrap();
    assert_eq!(
        x.edges_out["y"].to.as_deref(),
        Some("node_modules/k/node_modules/y")
    );
}

// npm/cli 7acc3775 #initTree, loadVirtual({ root }) and #fixDepFlags.
// npm 11.21.3 installs the advisory shadow once. Both ci and the next
// unchanged install drop the provider marked extraneous in the lock.
#[test]
fn nested_optional_peer_is_extraneous_during_clean_install() {
    let tree = fixture("nest-peer-optional");
    let mut lock = tree.lockfile_v3().unwrap();
    let nested = "node_modules/@isaacs/test-conflicted-optional-peer-dep-meta-peer-optional/node_modules/@isaacs/test-conflicted-optional-peer-dep-peer";
    assert_eq!(
        lock["packages"][nested],
        json!({"version":"2.0.0","extraneous":true})
    );
    let tmp = tempfile::tempdir().unwrap();
    let root = tree.root().unwrap().package.clone();
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    for (loc, pkg) in lock["packages"].as_object_mut().unwrap() {
        if loc.is_empty() {
            continue;
        }
        pkg["resolved"] = format!("https://registry.example/{loc}.tgz").into();
        pkg["integrity"] = "sha512-fixture".into();
    }
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(tmp.path());
    let frozen = arb.frozen_tree().unwrap();
    assert!(frozen.inventory.get(nested).is_none());
    assert_eq!(frozen.inventory.iter().len(), 6);
    let reloaded = arb.load_virtual().unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, Some(&reloaded), &[], |_| {
            panic!("existing providers should be reused")
        })
        .unwrap();
    assert!(ideal.inventory.get(nested).is_none());
    let public = ideal.lockfile_v3().unwrap();
    let hidden = ideal.hidden_lockfile().unwrap();
    assert!(public["packages"].get(nested).is_none());
    assert!(hidden["packages"].get(nested).is_none());
}

// npm/cli #8726. A previously absent optional peer becomes invalid after the
// second branch brings in a provider. CI preserves it, install resolves it.
#[test]
fn requeue_optional_peer_after_later_placement() {
    let root = json!({"name":"test-8726-install","version":"1.0.0","dependencies":{"alpha":"1.0.0","beta":"1.0.0"}});
    let tree=Arborist::build_ideal_tree(root.clone(),|edge|{
        Ok(match edge.name.as_str(){
            "alpha"=>json!({"name":"alpha","version":"1.0.0","peerDependencies":{"shared":"1.0.0"},"peerDependenciesMeta":{"shared":{"optional":true}}}),
            "beta"=>json!({"name":"beta","version":"1.0.0","dependencies":{"shared":"^1.0.0"}}),
            "shared"=>json!({"name":"shared","version":if edge.spec=="1.0.0"{"1.0.0"}else{"1.1.0"}}),
            _=>panic!("unexpected dependency")
        })
    }).unwrap();
    assert_eq!(
        tree.inventory
            .get("node_modules/shared")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    let mut lock = tree.lockfile_v3().unwrap();
    lock["packages"]["node_modules/shared"]["version"] = "1.1.0".into();
    for (loc, pkg) in lock["packages"].as_object_mut().unwrap() {
        if !loc.is_empty() {
            pkg["integrity"] = "sha512-fixture".into();
            pkg["resolved"] = format!("https://registry.example/{loc}.tgz").into();
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    let frozen = Arborist::new(tmp.path()).frozen_tree().unwrap();
    assert_eq!(
        frozen
            .inventory
            .get("node_modules/shared")
            .unwrap()
            .version
            .as_deref(),
        Some("1.1.0")
    );
}

// Reduced from the pinned npm/cli lockfile. The git client has an optional
// peer that cannot use the filter version installed by the parent project.
#[test]
fn install_prunes_new_nested_optional_provider_from_existing_lock() {
    use modpkg_arborist::{Error, Shrinkwrap};
    let root = json!({"name":"demo","dependencies":{"git-raw-commits":"5","conventional-commits-filter":"3"}});
    let mut lock = json!({"name":"demo","lockfileVersion":3,"requires":true,"packages":{
        "":root,
        "node_modules/conventional-commits-filter":{"version":"3.0.0"},
        "node_modules/git-raw-commits":{"version":"5.0.1","dependencies":{"@conventional-changelog/git-client":"^2.6.0"}},
        "node_modules/git-raw-commits/node_modules/@conventional-changelog/git-client":{
            "version":"2.7.0","peerDependencies":{"conventional-commits-filter":"^5.0.0"},
            "peerDependenciesMeta":{"conventional-commits-filter":{"optional":true}}
        }
    }});
    let current =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock.clone()).unwrap(), None).unwrap();
    let mut fetched = Vec::new();
    let ideal = Arborist::build_ideal_tree_with_lock(root.clone(), Some(&current), |edge| {
        fetched.push(edge.name.clone());
        Ok(json!({"name":edge.name,"version":"5.0.0"}))
    })
    .unwrap();
    assert_eq!(fetched, ["conventional-commits-filter"]);
    assert_eq!(ideal.lockfile_v3().unwrap(), lock);
    assert!(ideal
        .inventory
        .get("node_modules/git-raw-commits/node_modules/conventional-commits-filter")
        .is_none());

    let build = |data: &Value, failure: &str| {
        let current =
            Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data.clone()).unwrap(), None)
                .unwrap();
        Arborist::build_ideal_tree_with_lock(root.clone(), Some(&current), |edge| {
            assert_eq!(edge.name, "conventional-commits-filter");
            Err(Error::new("EFETCH", failure))
        })
    };
    let unavailable = "ENOTCACHED: registry metadata unavailable offline";
    let ideal = build(&lock, unavailable).unwrap();
    assert_eq!(ideal.lockfile_v3().unwrap(), lock);
    assert_eq!(build(&lock, "EIO").unwrap_err().code, "EFETCH");

    // npm/cli 7acc3775 Node._loadDeps uses pm[name]?.optional.
    // Replay must classify the original advisory by the same truthiness
    // as the active edge, retaining its exact lock metadata.
    let plugin = "node_modules/git-raw-commits/node_modules/@conventional-changelog/git-client";
    let host = "conventional-commits-filter";
    for marker in [json!(1), json!("false"), json!([]), json!({})] {
        lock["packages"][plugin]["peerDependenciesMeta"][host]["optional"] = marker;
        let ideal = build(&lock, unavailable).unwrap();
        assert_eq!(ideal.lockfile_v3().unwrap(), lock);
        assert_eq!(build(&lock, "EIO").unwrap_err().code, "EFETCH");
    }
    for marker in [json!(false), json!(0), json!(""), Value::Null] {
        lock["packages"][plugin]["peerDependenciesMeta"][host]["optional"] = marker;
        assert_eq!(build(&lock, unavailable).unwrap_err().code, "EFETCH");
    }
    lock["packages"]
        ["node_modules/git-raw-commits/node_modules/@conventional-changelog/git-client"]
        .as_object_mut()
        .unwrap()
        .shift_remove("peerDependenciesMeta");
    assert_eq!(build(&lock, unavailable).unwrap_err().code, "EFETCH");
}

// npm/cli 7acc3775 lib/node.js _loadDeps and build-ideal-tree.js
// #nodeFromSpec. Invalid peers are ignored only in legacy mode.
#[test]
fn legacy_ideal_skips_invalid_peers_before_placement() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("owner");
    fs::create_dir(&dir).unwrap();
    let package = json!({
        "name":"owner","version":"1.0.0","dependencies":{"leaf":"1"},
        "peerDependencies":{"bad":31},"peerDependenciesMeta":{"bad":{"optional":true}}
    });
    fs::write(dir.join("package.json"), package.to_string()).unwrap();
    for (spec, path) in [("1", "node_modules/owner"), ("file:owner", "owner")] {
        let root = json!({"name":"root","dependencies":{"owner":spec}});
        fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        let build = |legacy| {
            let fetch = |edge: &modpkg_arborist::Edge| match edge.name.as_str() {
                "owner" => Ok(package.clone()),
                "leaf" => Ok(json!({"name":"leaf","version":"1.0.0"})),
                other => panic!("unexpected request for {other}"),
            };
            Arborist::new(tmp.path())
                .with_legacy_peer_deps(legacy)
                .build_ideal_tree_at(root.clone(), None, &[], fetch)
        };
        assert_eq!(build(false).unwrap_err().code, "EINVALIDSPEC");
        let tree = build(true).unwrap();
        let owner = tree.inventory.get(path).unwrap();
        assert_eq!(owner.package["peerDependencies"]["bad"], 31);
        assert!(!owner.edges_out.contains_key("bad"));
        assert!(tree.edge_valid(&owner.edges_out["leaf"]));
    }

    let arb = Arborist::new(tmp.path()).with_legacy_peer_deps(true);
    let invalid = json!({"peerDependencies":{"bad":31},"dependencies":{"bad":null}});
    let err = arb
        .build_ideal_tree_at(invalid, None, &[], |_| panic!("unexpected fetch"))
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDSPEC");
}

// npm/cli 7acc3775 lib/commands/ci.js validates inventories, and
// lib/node.js _loadDeps excludes all peer edges under --legacy-peer-deps.
#[test]
fn frozen_legacy_peer_edits_do_not_invalidate_ordinary_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path()).with_legacy_peer_deps(true);
    let root = json!({"name":"root","version":"1.0.0"});
    let mut before = root.clone();
    before["peerDependencies"] = json!({"peer":"1"});
    let mut after = root.clone();
    after["peerDependencies"] = json!({"peer":"2"});
    let mut optional = before.clone();
    optional["peerDependenciesMeta"] = json!({"peer":{"optional":true}});
    let mut malformed = root.clone();
    malformed["peerDependencies"] = json!({"peer":31});
    for (original, edited) in [
        (&before, &after),
        (&root, &after),
        (&before, &optional),
        (&malformed, &malformed),
    ] {
        let lock = json!({"lockfileVersion":3,"packages":{"":original}});
        fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
        fs::write(tmp.path().join("package.json"), edited.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        let current = tree.root().unwrap();
        assert!(current.edges_out.is_empty());
        assert_eq!(
            current.package["peerDependencies"],
            edited["peerDependencies"]
        );
    }
    let mut changed = malformed;
    changed["optionalDependencies"] = json!({"peer":"1"});
    fs::write(tmp.path().join("package.json"), changed.to_string()).unwrap();
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EUSAGE");
    assert!(!tmp.path().join("node_modules").exists());
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/utils/validate-lockfile.js.
// A changed peer range may use an existing pin, never a fresh resolution.
#[test]
fn frozen_peer_range_edits_require_a_compatible_reachable_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"root","version":"1.0.0","peerDependencies":{"peer":"1"}},
            "node_modules/peer":{
                "version":"1.2.3","peer":true,
                "resolved":"https://registry.npmjs.org/peer/-/peer-1.2.3.tgz",
                "integrity":"sha512-fixture"
            }
        }
    });
    let lock_path = tmp.path().join("package-lock.json");
    fs::write(&lock_path, lock.to_string()).unwrap();
    let manifest = tmp.path().join("package.json");
    for spec in ["^1.2.0", "2", "file:peer"] {
        let edited = json!({"name":"root","version":"1.0.0","peerDependencies":{"peer":spec}});
        fs::write(&manifest, edited.to_string()).unwrap();
        let result = arb.frozen_tree();
        if spec == "^1.2.0" {
            let tree = result.unwrap();
            let edge = &tree.root().unwrap().edges_out["peer"];
            assert_eq!(edge.spec, spec);
            assert!(tree.edge_valid(edge));
            let provider = tree.inventory.get("node_modules/peer").unwrap();
            assert_eq!(provider.version(), "1.2.3");
        } else {
            assert_eq!(result.unwrap_err().code, "EUSAGE");
        }
    }
    fs::write(&manifest, r#"{"name":"root","version":"1.0.0"}"#).unwrap();
    let tree = arb.frozen_tree().unwrap();
    assert!(tree.inventory.get("node_modules/peer").is_none());
    assert_eq!(fs::read_to_string(lock_path).unwrap(), lock.to_string());
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/arborist/reify.js.
// A linked manifest can change its ignored peers without changing the
// inventory. The hidden lock records the live manifest after publication.
#[test]
fn legacy_ci_refreshes_peer_metadata_on_local_and_workspace_targets() {
    for workspace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("owner");
        fs::create_dir(&dir).unwrap();
        let root = if workspace {
            json!({"name":"root","workspaces":["owner"]})
        } else {
            json!({"name":"root","dependencies":{"owner":"file:owner"}})
        };
        let lock = json!({
            "lockfileVersion":3,
            "packages":{
                "":root,
                "owner":{"name":"owner","version":"1.0.0","peerDependencies":{"peer":"1"}},
                "node_modules/owner":{"link":true,"resolved":"owner"}
            }
        });
        let public = tmp.path().join("package-lock.json");
        fs::write(&public, lock.to_string()).unwrap();
        fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        let mut live = json!({
            "name":"owner","version":"1.0.0","peerDependencies":{"peer":"2"},
            "peerDependenciesMeta":{"peer":{"optional":true}}
        });
        let manifest = dir.join("package.json");
        fs::write(&manifest, live.to_string()).unwrap();
        let arb = Arborist::new(tmp.path()).with_legacy_peer_deps(true);
        let tree = arb.frozen_tree().unwrap();
        let owner = tree.inventory.get("owner").unwrap();
        assert!(!owner.edges_out.contains_key("peer"));
        #[cfg(unix)]
        {
            arb.reify(|_, _| panic!("unexpected extraction")).unwrap();
            let path = tmp.path().join("node_modules/.package-lock.json");
            let hidden: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            for field in ["peerDependencies", "peerDependenciesMeta"] {
                assert_eq!(hidden["packages"]["owner"][field], live[field]);
            }
            assert_eq!(fs::read_to_string(&public).unwrap(), lock.to_string());
        }
        live["dependencies"] = json!({"peer":"1"});
        fs::write(manifest, live.to_string()).unwrap();
        assert_eq!(arb.frozen_tree().unwrap_err().code, "EUSAGE");
    }
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/utils/validate-lockfile.js.
// npm 11.21.3 ci --offline --dry-run reports "up to date" after making
// an existing root peer optional, even when the lock had no meta object.
#[test]
fn frozen_new_optional_peer_metadata_drops_the_peer_only_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let mut lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"root","peerDependencies":{"peer":"1"}},
            "node_modules/peer":{
                "version":"1.2.3","peer":true,
                "resolved":"https://registry.npmjs.org/peer/-/peer-1.2.3.tgz",
                "integrity":"sha512-fixture"
            }
        }
    });
    let path = tmp.path().join("package-lock.json");
    let manifest = tmp.path().join("package.json");
    let mut live = lock["packages"][""].clone();
    live["peerDependenciesMeta"] = json!({"peer":{"optional":true}});
    fs::write(&manifest, live.to_string()).unwrap();
    for prior in [None, Some(json!({})), Some(json!({"optional":false}))] {
        if let Some(meta) = prior {
            lock["packages"][""]["peerDependenciesMeta"] = json!({"peer":meta});
        }
        fs::write(&path, lock.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        assert!(tree.root().unwrap().edges_out["peer"].optional());
        assert!(tree.inventory.get("node_modules/peer").is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
    }
    live["peerDependenciesMeta"]["peer"]["extra"] = true.into();
    fs::write(manifest, live.to_string()).unwrap();
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EUSAGE");
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/utils/validate-lockfile.js.
// npm 11.21.3 ci --dry-run --offline accepts adding/removing a missing
// optional peer, but a required peer must resolve to a locked provider.
#[test]
fn frozen_missing_optional_peer_can_be_added_or_removed_without_a_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let path = tmp.path().join("package-lock.json");
    let manifest = tmp.path().join("package.json");
    let empty = json!({"name":"root"});
    let optional = json!({
        "name":"root","peerDependencies":{"peer":"1"},
        "peerDependenciesMeta":{"peer":{"optional":true}}
    });
    let required = json!({"name":"root","peerDependencies":{"peer":"1"}});
    let mut changed = optional.clone();
    changed["peerDependencies"]["peer"] = "2".into();
    // npm/cli 7acc3775 Node._loadDeps tests pm[name]?.optional by
    // truthiness. Frozen edits must not require a pin for such a peer.
    let mut advisory = optional.clone();
    advisory["peerDependenciesMeta"]["peer"]["optional"] = json!("false");
    for (old, live) in [
        (&empty, &optional),
        (&optional, &empty),
        (&required, &empty),
        (&required, &optional),
        (&required, &changed),
        (&empty, &advisory),
        (&advisory, &empty),
        (&required, &advisory),
        (&advisory, &optional),
    ] {
        let lock = json!({"lockfileVersion":3,"packages":{"":old}});
        fs::write(&path, lock.to_string()).unwrap();
        fs::write(&manifest, live.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        let root = tree.root().unwrap();
        assert_eq!(root.edges_out.contains_key("peer"), live != &empty);
        if live != &empty {
            let peer = &root.edges_out["peer"];
            assert!(peer.optional() && peer.to.is_none());
            assert_eq!(live["peerDependencies"]["peer"], peer.spec);
        }
        assert!(tree.inventory.get("node_modules/peer").is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
        fs::write(&manifest, required.to_string()).unwrap();
        assert_eq!(arb.frozen_tree().unwrap_err().code, "EUSAGE");
    }
    // npm 11.21.3 ci --offline ignores even an invalid manifest at the
    // optional peer path when no other request installs that provider.
    let mut local = optional.clone();
    local["peerDependencies"]["peer"] = "file:peer".into();
    fs::create_dir(tmp.path().join("peer")).unwrap();
    fs::write(tmp.path().join("peer/package.json"), "{").unwrap();
    let mut directory = local.clone();
    directory["peerDependenciesMeta"]["peer"]["optional"] = json!(1);
    for (old, live) in [
        (&empty, &directory),
        (&directory, &empty),
        (&directory, &directory),
        (&empty, &local),
        (&required, &local),
        (&optional, &local),
        (&local, &optional),
        (&local, &empty),
        (&local, &local),
    ] {
        let lock = json!({"lockfileVersion":3,"packages":{"":old}});
        fs::write(&path, lock.to_string()).unwrap();
        fs::write(&manifest, live.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        assert_eq!(tree.inventory.iter().len(), 1);
        let root = tree.root().unwrap();
        assert_eq!(root.package["peerDependencies"], live["peerDependencies"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode, npm/cli#9249.
// npm 11.21.3 buildIdealTree reuses the nested pin without a pacote
// manifest request. Replaying the resulting lock must also stay offline.
#[test]
fn share_an_existing_provider_across_optional_peers_on_offline_replay() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({
        "name":"root","dependencies":{"a":"1","b":"1","first":"1","second":"1"}
    });
    let data = json!({
        "name":"root","lockfileVersion":3,"requires":true,"packages":{
            "":root,
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1 || 2"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/first":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/second":{
                "version":"1.0.0","peerDependencies":{"util":"*"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/util":{"version":"1.0.0"},
            "node_modules/b/node_modules/util":{"version":"2.0.0"}
        }
    });
    let build = |data| {
        let lock = Shrinkwrap::from_json(data).unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        Arborist::build_ideal_tree_with_lock(root.clone(), Some(&current), |edge| {
            panic!("unexpected fetch for {}@{}", edge.name, edge.spec)
        })
        .unwrap()
    };
    let ideal = build(data);
    let saved = ideal.lockfile_v3().unwrap();
    let replayed = build(saved.clone());
    assert_eq!(replayed.lockfile_v3().unwrap(), saved);
    for tree in [&ideal, &replayed] {
        assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
        let util = tree.inventory.get("node_modules/util").unwrap();
        assert_eq!(util.version(), "2.0.0");
        for name in ["a", "b", "first", "second"] {
            let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
            assert!(tree.edge_valid(&node.edges_out["util"]));
        }
    }
}

// npm/cli 7acc3775 lib/node.js _loadDeps and lib/arborist/load-virtual.js
// #loadNode. Legacy mode ignores peer specs on dependencies as well as the
// project. It must not bypass validation for an ordinary request.
#[test]
fn install_snapshot_validates_only_active_peer_specs() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = "node_modules/owner";
    let legacy = Arborist::new(tmp.path()).with_legacy_peer_deps(true);
    let strict = Arborist::new(tmp.path());
    for field in [
        "peerDependencies",
        "dependencies",
        "devDependencies",
        "optionalDependencies",
    ] {
        let bytes = serde_json::to_vec(&json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"root","dependencies":{"owner":"1"}},
                (owner):{"version":"1.0.0",(field):{"bad":31}}
            }
        }))
        .unwrap();
        fs::write(tmp.path().join("package-lock.json"), &bytes).unwrap();
        let err = strict.load_virtual_for_install().unwrap_err();
        assert_eq!(err.code, "EINVALIDLOCK");
        for result in [
            legacy.load_virtual_for_install(),
            legacy.load_install_snapshot(&bytes).map(|(tree, _)| tree),
        ] {
            if field == "peerDependencies" {
                let tree = result.unwrap();
                let node = tree.inventory.get(owner).unwrap();
                assert!(node.edges_out.is_empty());
                assert_eq!(node.package[field]["bad"], 31);
            } else {
                assert_eq!(result.unwrap_err().code, "EINVALIDLOCK");
            }
        }
    }
    assert!(!tmp.path().join("node_modules").exists());
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks and
// lib/commands/ci.js. npm 11.21.3 ci --offline updates the hidden entry
// from the linked manifest without rewriting the public package table.
#[test]
fn frozen_link_targets_refresh_missing_optional_registry_peers() {
    let empty = json!({"name":"owner","version":"1.0.0"});
    let optional = json!({
        "name":"owner","version":"1.0.0","peerDependencies":{"peer":"1"},
        "peerDependenciesMeta":{"peer":{"optional":true}}
    });
    let mut changed = optional.clone();
    changed["peerDependencies"]["peer"] = "2".into();
    let mut local = optional.clone();
    local["peerDependencies"]["peer"] = "file:peer".into();
    let mut nested = optional.clone();
    nested["peerDependencies"]["peer"] = "file:./sub/peer".into();
    let required = json!({"name":"owner","version":"1.0.0","peerDependencies":{"peer":"1"}});
    for workspace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("owner");
        fs::create_dir(&dir).unwrap();
        let root = if workspace {
            json!({"name":"root","workspaces":["owner"]})
        } else {
            json!({"name":"root","dependencies":{"owner":"file:owner"}})
        };
        let arb = Arborist::new(tmp.path());
        let public = tmp.path().join("package-lock.json");
        let manifest = dir.join("package.json");
        fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        for (old, live) in [
            (&empty, &optional),
            (&optional, &empty),
            (&required, &optional),
            (&required, &empty),
            (&optional, &changed),
            (&optional, &nested),
            (&optional, &local),
        ] {
            let lock = json!({
                "lockfileVersion":3,
                "packages":{
                    "":root,
                    "owner":old,
                    "node_modules/owner":{"link":true,"resolved":"owner"}
                }
            });
            fs::write(&public, lock.to_string()).unwrap();
            fs::write(&manifest, live.to_string()).unwrap();
            let tree = arb.frozen_tree().unwrap();
            let owner = tree.inventory.get("owner").unwrap();
            assert_eq!(tree.loaded_lock_snapshot().unwrap().packages["owner"], *old);
            assert_eq!(owner.edges_out.contains_key("peer"), live != &empty);
            if live != &empty {
                let edge = &owner.edges_out["peer"];
                assert!(edge.optional());
                assert!(edge.to.is_none());
                assert_eq!(live["peerDependencies"]["peer"], edge.spec);
            }
            #[cfg(unix)]
            {
                arb.reify(|_, _| panic!("unexpected extraction")).unwrap();
                let path = tmp.path().join("node_modules/.package-lock.json");
                let hidden: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
                for field in ["peerDependencies", "peerDependenciesMeta"] {
                    assert_eq!(hidden["packages"]["owner"][field], live[field]);
                }
            }
            assert_eq!(fs::read_to_string(&public).unwrap(), lock.to_string());
        }
        // npm 11.21.3 ci --offline with an empty cache reports ENOTCACHED
        // for a missing required registry peer. Frozen mode never fetches.
        let mut required_local = required.clone();
        required_local["peerDependencies"]["peer"] = "file:peer".into();
        for (invalid, code) in [(&required_local, "EINVALIDLOCATION"), (&required, "EUSAGE")] {
            fs::write(&manifest, invalid.to_string()).unwrap();
            assert_eq!(arb.frozen_tree().unwrap_err().code, code, "{invalid}");
        }

        // Missing peers must not authorize traversal beyond the project.
        let mut outside = optional.clone();
        outside["peerDependencies"]["peer"] = "file:../../peer".into();
        fs::write(&manifest, outside.to_string()).unwrap();
        assert_eq!(arb.frozen_tree().unwrap_err().code, "EINVALIDLOCATION");

        // npm 11.21.3 ci leaves an unprovided optional file peer unresolved
        // even if the directory exists. Its manifest must not be loaded.
        fs::create_dir(dir.join("peer")).unwrap();
        fs::write(dir.join("peer/package.json"), "{").unwrap();
        fs::write(&manifest, local.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        assert!(tree.inventory.get("owner/peer").is_none());
        assert!(tree.inventory.get("node_modules/peer").is_none());
    }
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/utils/validate-lockfile.js.
// npm 11.21.3 ci --dry-run --offline keeps a root production pin for
// a new workspace peer, a narrowed request and an optional-to-required edit.
#[test]
fn frozen_workspace_peer_edits_can_share_a_direct_production_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("owner");
    fs::create_dir(&dir).unwrap();
    let root = json!({"name":"root","workspaces":["owner"],"dependencies":{"peer":"1"}});
    let arb = Arborist::new(tmp.path());
    let public = tmp.path().join("package-lock.json");
    let manifest = dir.join("package.json");
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    let mut live = json!({
        "name":"owner","version":"1.0.0","peerDependencies":{"peer":"^1.2.0"}
    });
    for old in [
        json!({"name":"owner","version":"1.0.0"}),
        json!({"name":"owner","version":"1.0.0","peerDependencies":{"peer":"1"}}),
        json!({
            "name":"owner","version":"1.0.0","peerDependencies":{"peer":"1"},
            "peerDependenciesMeta":{"peer":{"optional":true}}
        }),
    ] {
        let lock = json!({
            "lockfileVersion":3,
            "packages":{
                "":root,
                "owner":old,
                "node_modules/owner":{"link":true,"resolved":"owner"},
                "node_modules/peer":{
                    "version":"1.2.3",
                    "resolved":"https://registry.npmjs.org/peer/-/peer-1.2.3.tgz",
                    "integrity":"sha512-fixture"
                }
            }
        });
        fs::write(&public, lock.to_string()).unwrap();
        fs::write(&manifest, live.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        let peer = &tree.inventory.get("owner").unwrap().edges_out["peer"];
        assert_eq!(peer.spec, "^1.2.0");
        assert!(peer.peer() && !peer.optional() && tree.edge_valid(peer));
        assert_eq!(peer.to.as_deref(), Some("node_modules/peer"));
        assert_eq!(tree.loaded_lock_snapshot().unwrap().packages["owner"], old);
        assert_eq!(fs::read_to_string(&public).unwrap(), lock.to_string());
    }
    // npm 11.21.3 ci --dry-run --offline keeps the explicit registry
    // provider for either optional request without installing a directory.
    for spec in ["2", "file:peer"] {
        let optional = json!({
            "name":"owner","version":"1.0.0","peerDependencies":{"peer":spec},
            "peerDependenciesMeta":{"peer":{"optional":true}}
        });
        fs::write(&manifest, optional.to_string()).unwrap();
        let tree = arb.frozen_tree().unwrap();
        let peer = &tree.inventory.get("owner").unwrap().edges_out["peer"];
        assert!(peer.optional());
        assert_eq!(peer.spec, spec);
        assert_eq!(peer.to.as_deref(), Some("node_modules/peer"));
        assert!(tree.inventory.get("owner/peer").is_none());
    }

    // npm 11.21.3 ci --offline also rejects the directory with ERESOLVE.
    // For "2" it attempts a fetch (ENOTCACHED with an empty cache), while
    // frozen validation rejects the incompatible pin directly with EUSAGE.
    for (invalid, code) in [("2", "EUSAGE"), ("file:peer", "ERESOLVE")] {
        live["peerDependencies"]["peer"] = invalid.into();
        fs::write(&manifest, live.to_string()).unwrap();
        assert_eq!(arb.frozen_tree().unwrap_err().code, code, "{invalid}");
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode (npm/cli#9249).
// npm 11.21.3 buildIdealTree reuses the same leaf without fetching for
// each pairing of production and optional owners. Only the optional-only
// pairing marks the promoted provider optional.
#[test]
fn hoisted_optional_peer_keeps_the_flags_of_its_ordinary_owners() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({
        "name":"root","dependencies":{"a":"1","b":"1","first":"1","second":"1"}
    });
    let plugin = json!({
        "version":"1.0.0","peerDependencies":{"util":"2"},
        "peerDependenciesMeta":{"util":{"optional":true}}
    });
    for a in ["dependencies", "optionalDependencies"] {
        for b in ["dependencies", "optionalDependencies"] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"requires":true,"packages":{
                    "":root,
                    "node_modules/a":{"version":"1.0.0",(a):{"util":"1 || 2"}},
                    "node_modules/b":{"version":"1.0.0",(b):{"util":"2"}},
                    "node_modules/first":plugin,
                    "node_modules/second":plugin,
                    "node_modules/util":{"version":"1.0.0"},
                    "node_modules/b/node_modules/util":{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let ideal = Arborist::build_ideal_tree_with_lock(root.clone(), Some(&current), |e| {
                panic!("unexpected request for {}@{}", e.name, e.spec)
            })
            .unwrap();
            let provider = ideal.inventory.get("node_modules/util").unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(provider.edges_in.len(), 4);
            assert_eq!(ideal.inventory.query("name", Some("util")).count(), 1);
            let flags = ideal.calc_dep_flags(Default::default());
            let state = flags["node_modules/util"];
            assert!(!state.extraneous && !state.peer);
            assert_eq!(state.optional, a == "optionalDependencies" && b == a);
        }
    }
}

// npm/cli 7acc3775 load-virtual.js #resolveLinks and calc-dep-flags.js.
// npm 11.21.3 ci --offline --package-lock-only recomputes the provider
// flags from both the direct request and the live workspace peer.
#[test]
fn frozen_workspace_peer_edits_reclassify_shared_registry_pins() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let dir = path.join("owner");
    fs::create_dir(&dir).unwrap();
    let arb = Arborist::new(path);
    let empty = json!({"name":"owner","version":"1.0.0"});
    let mut required = empty.clone();
    required["peerDependencies"] = json!({"peer":"1"});
    let mut optional = required.clone();
    optional["peerDependenciesMeta"] = json!({"peer":{"optional":true}});
    for (field, flag, shared) in [
        ("devDependencies", "dev", "devOptional"),
        ("optionalDependencies", "optional", "optional"),
        ("peerDependencies", "peer", "peer"),
    ] {
        let root = json!({"name":"root","workspaces":["owner"],(field):{"peer":"1"}});
        fs::write(path.join("package.json"), root.to_string()).unwrap();
        let retained = if flag == "peer" { flag } else { "" };
        for (old, live, expected) in [
            (&empty, &required, retained),
            (&empty, &optional, shared),
            (&optional, &required, retained),
            (&required, &empty, flag),
        ] {
            let lock = json!({
                "lockfileVersion":3,"packages":{
                    "":root,"owner":old,
                    "node_modules/owner":{"link":true,"resolved":"owner"},
                    "node_modules/peer":{
                        "version":"1.2.3",(flag):true,
                        "resolved":"https://registry.npmjs.org/peer/-/peer-1.2.3.tgz",
                        "integrity":"sha512-fixture"
                    }
                }
            });
            fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
            fs::write(dir.join("package.json"), live.to_string()).unwrap();
            let tree = arb.frozen_tree().unwrap();
            let hidden = tree.hidden_lockfile().unwrap();
            let provider = &hidden["packages"]["node_modules/peer"];
            assert_eq!(provider["version"], "1.2.3");
            for key in ["dev", "optional", "devOptional", "peer", "extraneous"] {
                assert_eq!(
                    provider[key] == true,
                    key == expected,
                    "{field} {live} {key}"
                );
            }
            assert_eq!(tree.loaded_lock_snapshot().unwrap().packages["owner"], *old);
        }
    }
}

// npm/cli 7acc3775 lib/commands/ci.js and lib/utils/validate-lockfile.js.
// npm 11.21.3 ci --offline --package-lock-only keeps a compatible pin
// when the project starts requiring a previously optional peer.
#[test]
fn frozen_required_peer_reuses_only_a_compatible_registry_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let path = tmp.path().join("package-lock.json");
    let manifest = tmp.path().join("package.json");
    let slot = "node_modules/peer";
    for shared in [false, true] {
        let mut root = json!({
            "name":"root","peerDependencies":{"peer":"1"},
            "peerDependenciesMeta":{"peer":{"optional":true}}
        });
        let mut packages = json!({
            (slot):{
                "version":"1.2.3",
                "resolved":"https://registry.npmjs.org/peer/-/peer-1.2.3.tgz",
                "integrity":"sha512-fixture"
            }
        });
        if shared {
            root["dependencies"] = json!({"host":"1"});
            packages["node_modules/host"] = json!({
                "version":"1.2.3","dependencies":{"peer":"1"},
                "resolved":"https://registry.npmjs.org/host/-/host-1.2.3.tgz",
                "integrity":"sha512-fixture"
            });
        } else {
            packages[slot]["peer"] = true.into();
            packages[slot]["optional"] = true.into();
        }
        packages[""] = root.clone();
        let lock = json!({"lockfileVersion":3,"packages":packages});
        fs::write(&path, lock.to_string()).unwrap();
        for (spec, explicit) in [("1", false), ("1", true), ("^1.2.0", false), ("2", false)] {
            let mut live = root.clone();
            live["peerDependencies"]["peer"] = spec.into();
            if explicit {
                live["peerDependenciesMeta"]["peer"]["optional"] = false.into();
            } else {
                live.as_object_mut()
                    .unwrap()
                    .shift_remove("peerDependenciesMeta");
            }
            fs::write(&manifest, live.to_string()).unwrap();
            if spec == "2" {
                assert_eq!(arb.frozen_tree().unwrap_err().code, "EUSAGE");
                continue;
            }
            let tree = arb.frozen_tree().unwrap();
            let edge = &tree.root().unwrap().edges_out["peer"];
            assert!(edge.peer() && !edge.optional() && tree.edge_valid(edge));
            let hidden = tree.hidden_lockfile().unwrap();
            let pin = &hidden["packages"][slot];
            assert_eq!(pin["version"], "1.2.3");
            assert_eq!(pin["peer"] == true, !shared);
            assert!(pin.get("optional").is_none());
            assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode (#9249).
// Checked against npm 11.21.3 with an offline manifest provider. A
// compatible direct peer and the plugin share the existing nested util.
#[test]
fn direct_peers_consume_the_existing_nested_pin_without_a_fetch() {
    use modpkg_arborist::Shrinkwrap;

    for (optional, range) in [(false, "1 || 2"), (true, "1 || 2"), (true, "2")] {
        for field in ["dependencies", "optionalDependencies"] {
            let root = json!({
                "name":"root","dependencies":{"b":"1","plugin":"1"},
                "peerDependencies":{"util":range},
                "peerDependenciesMeta":{"util":{"optional":optional}}
            });
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    "node_modules/b/node_modules/util":{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            let slot = "node_modules/util";
            let provider = tree.inventory.get(slot).unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(provider.edges_in.len(), 3);
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
            let flags = tree.calc_dep_flags(Default::default())[slot];
            assert_eq!(flags.optional, optional && field == "optionalDependencies");
            assert!(!flags.peer && !flags.dev && !flags.extraneous);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js. npm 11.21.3
// reports ERESOLVE before a fetch only when the optional peer has a
// conflicting installed pin. Force and an absent pin both keep b's copy.
#[test]
fn optional_peer_conflict_precedes_pruning_the_root_provider() {
    use modpkg_arborist::Shrinkwrap;

    for (installed, force, direct, plugin) in [
        (true, false, "1", "2"),
        (true, true, "1", "2"),
        (false, false, "1", "2"),
        (true, false, "2", "1"),
        (true, true, "2", "1"),
        (false, false, "2", "1"),
    ] {
        let root = json!({
            "name":"root","dependencies":{"b":"1","plugin":"1"},
            "peerDependencies":{"util":direct},
            "peerDependenciesMeta":{"util":{"optional":true}}
        });
        let nested = "node_modules/b/node_modules/util";
        let mut packages = json!({
            "":root,
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":plugin},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            (nested):{"version":"2.0.0"}
        });
        if installed {
            packages["node_modules/util"] = json!({"version":"1.0.0"});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        let arb = Arborist::new(".").with_force_peer_deps(force);
        let result = arb.build_ideal_tree_at(root, Some(&current), &[], |edge| {
            panic!("unexpected request for {}@{}", edge.name, edge.spec)
        });
        if installed && !force {
            assert_eq!(result.unwrap_err().code, "ERESOLVE");
        } else {
            let tree = result.unwrap();
            assert!(tree.inventory.get("node_modules/util").is_none());
            assert_eq!(tree.inventory.get(nested).unwrap().version(), "2.0.0");
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode. npm 11.21.3 processes direct
// plugin conflicts before pruning a peer-only pin, with or without a
// project peer edge. A compatible old provider needs no promotion.
#[test]
fn peer_only_root_pin_is_checked_against_every_direct_plugin() {
    use modpkg_arborist::Shrinkwrap;

    for (first, second, force, promoted) in [
        ("1", false, false, false),
        ("2", false, false, true),
        ("1 || 2", true, false, true),
        ("2", true, false, true),
        ("1", true, false, false),
        ("1", true, true, false),
    ] {
        let plugin = |spec: &str| {
            json!({
                "version":"1.0.0","peerDependencies":{"util":spec},
                "peerDependenciesMeta":{"util":{"optional":true}}
            })
        };
        let mut root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
        let nested = "node_modules/b/node_modules/util";
        let slot = "node_modules/util";
        let mut packages = json!({
            "node_modules/b":{"version":"1.0.0","optionalDependencies":{"util":"2"}},
            "node_modules/plugin":plugin(first),
            (slot):{"version":"1.0.0"},
            (nested):{"version":"2.0.0"}
        });
        if second {
            root["dependencies"]["second"] = json!("1");
            packages["node_modules/second"] = plugin("2");
        }
        packages[""] = root.clone();
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        let arb = Arborist::new(".").with_force_peer_deps(force);
        let result = arb.build_ideal_tree_at(root, Some(&current), &[], |edge| {
            panic!("unexpected request for {}@{}", edge.name, edge.spec)
        });
        if first == "1" && second && !force {
            assert_eq!(result.unwrap_err().code, "ERESOLVE");
            continue;
        }
        let tree = result.unwrap();
        let target = if promoted { slot } else { nested };
        assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
        assert_eq!(tree.inventory.get(target).unwrap().version(), "2.0.0");
        let flags = tree.calc_dep_flags(Default::default())[target];
        assert!(flags.optional && !flags.peer && !flags.extraneous);
    }
}

// npm/cli 7acc3775 #findHoistableNode + calc-dep-flags.js. The
// promoting plugin supplies an optional peer path. npm 11.21.3 retains
// the other owner's ordinary path when determining the overlap.
#[test]
fn root_peer_promotions_follow_the_remaining_owner_kind() {
    use modpkg_arborist::Shrinkwrap;

    for kind in [
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        for field in ["dependencies", "optionalDependencies"] {
            let root = json!({
                "name":"root","dependencies":{"plugin":"1","second":"1"},(kind):{"b":"1"}
            });
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"1 || 2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/second":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    "node_modules/b/node_modules/util":{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            let slot = "node_modules/util";
            assert_eq!(tree.inventory.get(slot).unwrap().version(), "2.0.0");
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
            let flags = tree.calc_dep_flags(Default::default())[slot];
            let optional = kind == "optionalDependencies" || field == "optionalDependencies";
            assert_eq!(flags.optional, optional);
            assert_eq!(flags.dev_optional, kind == "devDependencies" && !optional);
            assert_eq!(flags.peer, kind == "peerDependencies");
            assert!(!flags.dev && !flags.extraneous);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode. npm 11.21.3 keeps a hoisted
// child and its existing self-cycle through promotion without fetching.
#[test]
fn peer_only_promotion_retains_a_stable_hoisted_child() {
    use modpkg_arborist::Shrinkwrap;

    for field in ["dependencies", "optionalDependencies"] {
        for child in ["dependencies", "peerDependencies"] {
            let root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
            let nested = "node_modules/b/node_modules/util";
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    (nested):{"version":"2.0.0",(child):{"ch":"1"}},
                    "node_modules/ch":{"version":"1.0.0","dependencies":{"ch":"1"}}
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            let util = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(util.version(), "2.0.0");
            assert!(tree.inventory.get(nested).is_none());
            assert_eq!(util.edges_out["ch"].from, util.location);
            let dep = "node_modules/ch";
            assert_eq!(util.edges_out["ch"].to.as_deref(), Some(dep));
            let flags = tree.calc_dep_flags(Default::default())[dep];
            assert_eq!(flags.optional, field == "optionalDependencies");
            assert_eq!(flags.peer, child == "peerDependencies");
            assert!(!flags.dev && !flags.extraneous);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode. npm 11.21.3 takes the first
// satisfying child in breadth-first order, leaving the other pin private.
#[test]
fn peer_only_promotion_preserves_an_independent_private_version() {
    use modpkg_arborist::Shrinkwrap;

    for reverse in [false, true] {
        for range in ["2", ">=2"] {
            let root = json!({"name":"root","dependencies":{"b":"1","c":"1","plugin":"1"}});
            let mut packages = json!({
                "":root,
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":range},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"}
            });
            let mut branches = [("b", "2"), ("c", "3")];
            if reverse {
                branches.reverse();
            }
            for (owner, version) in branches {
                packages[format!("node_modules/{owner}")] = json!({
                    "version":"1.0.0","dependencies":{"util":version}
                });
                packages[format!("node_modules/{owner}/node_modules/util")] =
                    json!({"version":format!("{version}.0.0")});
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            let third = reverse && range == ">=2";
            let slot = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(slot.version(), if third { "3.0.0" } else { "2.0.0" });
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 2);
            for (owner, version) in branches {
                let node = tree
                    .inventory
                    .get(&format!("node_modules/{owner}"))
                    .unwrap();
                let edge = &node.edges_out["util"];
                assert!(tree.edge_valid(edge));
                let hoisted = edge.to.as_deref() == Some(slot.location.as_str());
                assert_eq!(hoisted, slot.version().starts_with(version));
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode, npm/cli#9249. On npm 11.21.3
// an optional peer may constrain the slot directly or repeat its alias.
// Neither form needs a manifest request for an already locked provider.
#[test]
fn optional_peer_only_alias_can_reuse_the_owners_registry_pin() {
    check_alias_pin(false);
}

fn check_alias_pin(direct: bool) {
    use modpkg_arborist::Shrinkwrap;

    // A stale alias with no other owners cannot impose its previous
    // registry identity on the one independently requested pin.
    for (name, old) in [
        ("util", "util"),
        ("provider", "provider"),
        ("@org/provider", "@org/provider"),
        ("util", "removed-old"),
        ("provider", "removed-old"),
        ("@org/provider", "removed-old"),
    ] {
        for field in ["dependencies", "optionalDependencies"] {
            for spec in [String::from("2"), format!("npm:{name}@2")] {
                let slot = "node_modules/util";
                let nested = "node_modules/b/node_modules/util";
                let plugin = "node_modules/plugin";
                let mut packages = json!({
                    "":{"name":"root","dependencies":{"b":"1"}},
                    "node_modules/b":{
                        "version":"1.0.0",(field):{"util":format!("npm:{name}@2")}
                    },
                    (slot):{"name":old,"version":"1.0.0"},
                    (nested):{"name":name,"version":"2.0.0"}
                });
                let from = if direct { "" } else { plugin };
                if !direct {
                    packages[""]["dependencies"]["plugin"] = json!("1");
                    packages[plugin] = json!({"version":"1.0.0"});
                }
                packages[from]["peerDependencies"] = json!({"util":spec});
                packages[from]["peerDependenciesMeta"] = json!({"util":{"optional":true}});
                let root = packages[""].clone();
                let data = json!({"lockfileVersion":3,"packages":packages});
                let lock = Shrinkwrap::from_json(data).unwrap();
                let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
                let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                    panic!("unexpected request for {}@{}", edge.name, edge.spec)
                })
                .unwrap();
                let util = tree.inventory.get(slot).unwrap();
                assert_eq!(util.package_name(), name);
                assert_eq!(tree.registry_package_names(util), [name]);
                assert_eq!(util.version(), "2.0.0");
                assert!(tree.inventory.get(nested).is_none());
                let requester = tree.inventory.get(from).unwrap();
                assert!(tree.edge_valid(&requester.edges_out["util"]));
                let flags = tree.calc_dep_flags(Default::default())[slot];
                assert_eq!(flags.optional, field == "optionalDependencies");
                assert!(!flags.peer && !flags.extraneous);
            }
        }
    }
}

// npm/cli 7acc3775 place-dep.js pruneDedupable. With overlapping
// ranges npm 11.21.3 keeps a newer private copy unless preferDedupe.
#[test]
fn promoted_peer_deduplication_obeys_version_and_preference() {
    use modpkg_arborist::Shrinkwrap;

    for reverse in [false, true] {
        for prefer in [false, true] {
            let root = json!({"name":"root","dependencies":{"b":"1","c":"1","plugin":"1"}});
            let mut packages = json!({
                "":root,
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":">=2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"}
            });
            let mut branches = [("b", "2.0.0"), ("c", "3.0.0")];
            if reverse {
                branches.reverse();
            }
            for (owner, version) in branches {
                packages[format!("node_modules/{owner}")] = json!({
                    "version":"1.0.0","dependencies":{"util":"2 || 3"}
                });
                packages[format!("node_modules/{owner}/node_modules/util")] =
                    json!({"version":version});
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let arb = Arborist::new(".").with_prefer_dedupe(prefer);
            let tree = arb
                .build_ideal_tree_at(root, Some(&current), &[], |edge| {
                    panic!("unexpected request for {}@{}", edge.name, edge.spec)
                })
                .unwrap();
            let provider = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(provider.version(), branches[0].1);
            let shared = reverse || prefer;
            assert_eq!(provider.edges_in.len(), if shared { 3 } else { 2 });
            let nested = "node_modules/c/node_modules/util";
            assert_eq!(tree.inventory.get(nested).is_none(), shared);
        }
    }
}

// npm/cli 7acc3775 skipExistingShortcut (#9249). In npm 11.21.3
// updating "other" fetches other@1 and reuses the existing util@2.
#[test]
fn unrelated_update_keeps_the_optional_peer_promotion() {
    use modpkg_arborist::Shrinkwrap;

    for field in ["dependencies", "optionalDependencies"] {
        let root = json!({"name":"root","dependencies":{"b":"1","plugin":"1","other":"1"}});
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":root,
                "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                "node_modules/other":{"version":"1.0.0"},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"},
                "node_modules/b/node_modules/util":{"version":"2.0.0"}
            }
        }))
        .unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        // npm/cli 7acc3775 #8726. save=false skips optional peer
        // repairs only without an explicit tree mutation.
        for save in [false, true] {
            let arb = Arborist::new(".").with_named_update(true).with_save(save);
            let unchanged = arb
                .build_ideal_tree_at(root.clone(), Some(&current), &[], |_| {
                    panic!("unexpected registry lookup")
                })
                .unwrap();
            let nested = "node_modules/b/node_modules/util";
            assert_eq!(unchanged.inventory.get(nested).is_some(), !save);
            let mut requests = Vec::new();
            let tree = arb
                .build_ideal_tree_at(root.clone(), Some(&current), &["other".into()], |edge| {
                    requests.push(format!("{}@{}", edge.name, edge.spec));
                    Ok(json!({"name":"other","version":"1.1.0"}))
                })
                .unwrap();
            assert_eq!(requests, ["other@1"]);
            let other = tree.inventory.get("node_modules/other").unwrap();
            assert_eq!(other.version(), "1.1.0");
            let util = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(util.version(), "2.0.0");
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js pruneDedupable.
// npm 11.21.3 picks the first matching branch, then considers every
// remaining private version independently. No registry lookup is made.
#[test]
fn optional_peer_promotion_deduplicates_all_eligible_branches() {
    check_eligible_branches(None, None);
    check_eligible_branches(Some("@org/real"), None);
    check_eligible_branches(Some("@org/real"), Some("removed-old"));
}

fn check_eligible_branches(alias: Option<&str>, old: Option<&str>) {
    use modpkg_arborist::Shrinkwrap;

    let request = |spec: &str| match alias {
        Some(name) => format!("npm:{name}@{spec}"),
        None => spec.to_owned(),
    };
    let provider = |version: &str| {
        let mut package = json!({"version":version});
        if let Some(name) = alias {
            package["name"] = json!(name);
        }
        package
    };

    let root = json!({"name":"root","dependencies":{"b":"1","c":"1","d":"1","plugin":"1"}});
    for (spec, prefer, version, count) in [
        (">=2", false, "3.0.0", 2),
        (">=2", true, "3.0.0", 1),
        ("2", false, "2.0.0", 3),
        ("2", true, "2.0.0", 1),
    ] {
        let mut packages = json!({
            "":root,
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":request(spec)},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/util":provider("1.0.0")
        });
        if let Some(name) = old {
            packages["node_modules/util"]["name"] = json!(name);
        }
        for (owner, pin) in [("c", "3.0.0"), ("b", "2.0.0"), ("d", "4.0.0")] {
            packages[format!("node_modules/{owner}")] = json!({
                "version":"1.0.0","dependencies":{"util":request("2 || 3 || 4")}
            });
            packages[format!("node_modules/{owner}/node_modules/util")] = provider(pin);
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        let tree = Arborist::new(".")
            .with_prefer_dedupe(prefer)
            .build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
        let provider = tree.inventory.get("node_modules/util").unwrap();
        assert_eq!(provider.version(), version);
        assert_eq!(provider.package_name(), alias.unwrap_or("util"));
        assert_eq!(provider.edges_in.len(), 5 - count);
        assert_eq!(tree.inventory.query("name", Some("util")).count(), count);
        let private = tree.inventory.get("node_modules/d/node_modules/util");
        assert_eq!(private.is_some(), !prefer);
    }
}

// npm/cli 7acc3775 #findHoistableNode. The root optional peer requests
// the slot, while the ordinary owner supplies its alias identity.
#[test]
fn direct_optional_peer_can_reuse_an_independent_alias_pin() {
    check_alias_pin(true);
}

// npm/cli 7acc3775 #findHoistableNode searches beyond direct children.
// npm 11.21.3 retains owner@2 at the root and reuses owner@1's util pin.
#[test]
fn optional_peer_promotion_walks_the_private_owners_ancestors() {
    use modpkg_arborist::Shrinkwrap;

    let fields = ["dependencies", "optionalDependencies"];
    let owner = "node_modules/b/node_modules/owner";
    for parent in [owner, "node_modules/b"] {
        for (branch, field) in fields.into_iter().flat_map(|a| fields.map(|b| (a, b))) {
            let root = json!({"name":"root","dependencies":{"b":"1","plugin":"1","owner":"2"}});
            let nested = format!("{parent}/node_modules/util");
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0",(branch):{"owner":"1"}},
                    "node_modules/owner":{"version":"2.0.0"},
                    (owner):{"version":"1.0.0",(field):{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    (nested.clone()):{"version":"2.0.0"}
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            let slot = "node_modules/util";
            assert_eq!(tree.inventory.get(slot).unwrap().version(), "2.0.0");
            assert!(tree.inventory.get(&nested).is_none());
            let request = &tree.inventory.get(owner).unwrap().edges_out["util"];
            assert_eq!(request.to.as_deref(), Some(slot));
            let flags = tree.calc_dep_flags(Default::default())[slot];
            assert_eq!(flags.optional, branch != fields[0] || field != fields[0]);
            assert!(!flags.peer && !flags.extraneous);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js pruneDedupable.
// Two plugins agree on the available releases. A previously valid peer
// can share the move when it accepts both private pins as well.
#[test]
fn optional_peers_can_share_a_search_across_several_pins() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({"name":"root","dependencies":{"b":"1","c":"1","plugin":"1","second":"1"}});
    for (spec, other, winner) in [
        (">=2", "2 || 3", "3.0.0"),
        (">=2", "1 || 2 || 3", "3.0.0"),
        ("2", "2", "2.0.0"),
        ("2", "1 || 2 || 3", "2.0.0"),
    ] {
        let mut packages = json!({"":root,"node_modules/util":{"version":"1.0.0"}});
        for (name, request) in [("second", other), ("plugin", spec)] {
            packages[format!("node_modules/{name}")] = json!({
                "version":"1.0.0","peerDependencies":{"util":request},
                "peerDependenciesMeta":{"util":{"optional":true}}
            });
        }
        for (owner, version) in [("c", "3.0.0"), ("b", "2.0.0")] {
            packages[format!("node_modules/{owner}")] = json!({
                "version":"1.0.0","dependencies":{"util":"2 || 3"}
            });
            packages[format!("node_modules/{owner}/node_modules/util")] =
                json!({"version":version});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        for prefer in [false, true] {
            let tree = Arborist::new(".")
                .with_prefer_dedupe(prefer)
                .build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                    panic!("unexpected request for {}@{}", edge.name, edge.spec)
                })
                .unwrap();
            let provider = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(provider.version(), winner);
            let shared = prefer || winner == "3.0.0";
            assert_eq!(provider.edges_in.len(), if shared { 4 } else { 3 });
            for plugin in ["node_modules/plugin", "node_modules/second"] {
                let node = tree.inventory.get(plugin).unwrap();
                assert!(tree.edge_valid(&node.edges_out["util"]));
            }
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode. The root's
// narrower optional peer takes priority over the plugin's broader range.
#[test]
fn direct_optional_peer_selects_before_a_more_permissive_plugin() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({
        "name":"root","dependencies":{"b":"1","c":"1","plugin":"1"},
        "peerDependencies":{"util":"2"},"peerDependenciesMeta":{"util":{"optional":true}}
    });
    for spec in [">=2", "1 || 2", "1 || 2 || 3"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":root,
                "node_modules/c":{"version":"1.0.0","dependencies":{"util":"2 || 3"}},
                "node_modules/c/node_modules/util":{"version":"3.0.0"},
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2 || 3"}},
                "node_modules/b/node_modules/util":{"version":"2.0.0"},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":spec},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for prefer in [false, true] {
            let tree = Arborist::new(".")
                .with_prefer_dedupe(prefer)
                .build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                    panic!("unexpected request for {}@{}", edge.name, edge.spec)
                })
                .unwrap();
            let provider = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(provider.edges_in.len(), if prefer { 4 } else { 3 });
            let private = "node_modules/c/node_modules/util";
            assert_eq!(tree.inventory.get(private).is_none(), prefer);
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js peer conflicts.
// The root wants 2. A plugin accepting 1 or 3 cannot use it, regardless
// of which private branch happens to be indexed first.
#[test]
fn direct_peer_conflicts_compare_the_only_matching_private_pin() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({
        "name":"root","dependencies":{"b":"1","c":"1","plugin":"1"},
        "peerDependencies":{"util":"2"},"peerDependenciesMeta":{"util":{"optional":true}}
    });
    for reverse in [false, true] {
        let mut packages = json!({
            "":root,
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"1 || 3"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/util":{"version":"1.0.0"}
        });
        let mut branches = [("b", "2.0.0"), ("c", "3.0.0")];
        if reverse {
            branches.reverse();
        }
        for (owner, version) in branches {
            packages[format!("node_modules/{owner}")] = json!({
                "version":"1.0.0","dependencies":{"util":"2 || 3"}
            });
            packages[format!("node_modules/{owner}/node_modules/util")] =
                json!({"version":version});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let current = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        for force in [false, true] {
            let arb = Arborist::new(".").with_force_peer_deps(force);
            let result = arb.build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            });
            if force {
                let tree = result.unwrap();
                assert!(tree.inventory.get("node_modules/util").is_none());
                assert_eq!(tree.inventory.query("name", Some("util")).count(), 2);
            } else {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
            }
        }
        assert_eq!(current.inventory.query("name", Some("util")).count(), 3);
    }
}

// npm/cli 7acc3775 #findHoistableNode and #pruneFailedOptional.
// npm 11.21.3 reuses the nested provider before resolving its missing
// child. Its failure propagates to the nearest optional boundary.
#[test]
fn optional_peer_promotion_queues_missing_children_at_the_new_slot() {
    use modpkg_arborist::Shrinkwrap;

    for (field, child) in [
        ("dependencies", "dependencies"),
        ("dependencies", "optionalDependencies"),
        ("dependencies", "peerDependencies"),
        ("optionalDependencies", "dependencies"),
        ("optionalDependencies", "optionalDependencies"),
        ("optionalDependencies", "peerDependencies"),
    ] {
        for available in [false, true] {
            let root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
            let nested = "node_modules/b/node_modules/util";
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":"2"},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    "node_modules/util":{"version":"1.0.0"},
                    (nested):{"version":"2.0.0",(child):{"ch":"1"}}
                }
            }))
            .unwrap();
            let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let slot = "node_modules/util";
            let result = Arborist::build_ideal_tree_with_lock(root, Some(&prior), |edge| {
                assert_eq!(edge.name, "ch");
                assert_eq!(edge.from, slot);
                if available {
                    Ok(json!({"name":"ch","version":"1.0.0"}))
                } else {
                    Err(modpkg_arborist::Error::new("ENOTCACHED", "offline"))
                }
            });
            let optional = field == "optionalDependencies";
            let optional_child = child == "optionalDependencies";
            if !available && !optional && !optional_child {
                assert_eq!(result.unwrap_err().code, "ENOTCACHED");
                continue;
            }
            let tree = result.unwrap();
            let provider = tree.inventory.get(slot).unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(provider.inert(), !available && !optional_child);
            assert!(tree.inventory.get(nested).is_none());
            let peer = child == "peerDependencies";
            let target = if available || peer {
                "node_modules/ch"
            } else {
                "node_modules/util/node_modules/ch"
            };
            assert_eq!(provider.edges_out["ch"].to.as_deref(), Some(target));
            assert_eq!(tree.inventory.get(target).unwrap().inert(), !available);
            let flags = tree.calc_dep_flags(Default::default());
            assert_eq!(flags[slot].optional, optional);
            assert_eq!(flags[target].optional, optional || optional_child);
            assert_eq!(flags[target].peer, peer);
        }
    }
}

// npm/cli 7acc3775 #8726 and #9249. npm 11.21.3 queues a removed
// direct plugin before pruning. An edit to package.json alone does
// not request that pass, and removing the provider's owner frees it.
#[test]
fn explicit_removals_repair_only_independently_anchored_peers() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({"name":"root","dependencies":{"b":"1","plugin":"1","other":"1"}});
    let nested = "node_modules/b/node_modules/util";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":root,
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/other":{"version":"1.0.0"},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            "node_modules/util":{"version":"1.0.0"},
            (nested):{"version":"2.0.0"}
        }
    }))
    .unwrap();
    let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for removed in ["plugin", "other", "b"] {
        for explicit in [false, true] {
            let mut live = root.clone();
            live["dependencies"]
                .as_object_mut()
                .unwrap()
                .shift_remove(removed);
            let mut arb = Arborist::new(".").with_save(false);
            if explicit {
                arb = arb.with_removal(removed);
            }
            let tree = arb
                .build_ideal_tree_at(live, Some(&prior), &[], |_| panic!("unexpected fetch"))
                .unwrap();
            let slot = "node_modules/util";
            let kept = removed != "b";
            assert_eq!(tree.inventory.get(slot).is_some(), kept && explicit);
            assert_eq!(tree.inventory.get(nested).is_some(), kept && !explicit);
            let deleted = format!("node_modules/{removed}");
            assert!(tree.inventory.get(&deleted).is_none());
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode, npm 11.21.3 update b. Check
// the updated owner's dependency before discarding the stale peer.
#[test]
fn updating_the_private_owner_rechecks_the_optional_peer() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
    for field in ["dependencies", "optionalDependencies"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{
                "":root,
                "node_modules/b":{"version":"1.0.0",(field):{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"},
                "node_modules/b/node_modules/util":{"version":"2.0.0"}
            }
        }))
        .unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let arb = Arborist::new(".").with_named_update(true);
        for (version, next) in [
            ("1.0.0", field),
            ("1.1.0", "dependencies"),
            ("1.1.0", "optionalDependencies"),
        ] {
            let mut requests = Vec::new();
            let tree = arb
                .build_ideal_tree_at(root.clone(), Some(&current), &["b".into()], |edge| {
                    requests.push(format!("{}@{}", edge.name, edge.spec));
                    Ok(json!({"name":"b","version":version,(next):{"util":"2"}}))
                })
                .unwrap();
            assert_eq!(requests, ["b@1"]);
            let util = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(util.version(), "2.0.0");
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
        }
        // A replacement that drops its request cannot anchor the pin.
        let tree = arb
            .build_ideal_tree_at(root.clone(), Some(&current), &["b".into()], |_| {
                Ok(json!({"name":"b","version":"1.1.0"}))
            })
            .unwrap();
        assert_eq!(tree.inventory.query("name", Some("util")).count(), 0);
    }
}

fn sibling_peer_package(edge: &modpkg_arborist::Edge, plugin: &str, optional: bool) -> Value {
    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
    if edge.name == "a" {
        pkg["dependencies"] = json!({(plugin):"1","j":"1"});
    } else if edge.name == plugin {
        pkg["peerDependencies"] = json!({"j":"2"});
        if optional {
            pkg["peerDependenciesMeta"] = json!({"j":{"optional":true}});
        }
    }
    pkg
}

// npm/cli 7acc3775 build-ideal-tree.js #loadPeerSet and place-dep.js.
// npm 11.21.3 puts j@1 inside a and j@2 beside the plugin regardless
// of whether the plugin sorts before or after its ordinary provider.
#[test]
fn a_leaf_provider_and_a_conflicting_peer_can_split() {
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    for plugin in ["b", "x"] {
        for (strict, force, legacy) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, false),
            (false, false, true),
        ] {
            let result = Arborist::new(".")
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force)
                .with_legacy_peer_deps(legacy)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    Ok(sibling_peer_package(edge, plugin, false))
                });
            if strict && !force {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let top = tree.inventory.get("node_modules/j").unwrap();
            let private = tree.inventory.get("node_modules/a/node_modules/j");
            assert_eq!(top.version(), if legacy { "1.0.0" } else { "2.0.0" });
            assert_eq!(
                private.map(modpkg_arborist::Node::version),
                (!legacy).then_some("1.0.0")
            );
            let node = tree
                .inventory
                .get(&format!("node_modules/{plugin}"))
                .unwrap();
            assert!(node.edges_out.values().all(|edge| tree.edge_valid(edge)));
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. The split preserves optionality
// independently for each request and queues unplaced ordinary children.
#[test]
fn split_peer_groups_keep_their_own_children_and_flags() {
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    for (optional, child) in [("j", ""), ("x", ""), ("", "j"), ("", "x")] {
        for strict in [false, true] {
            let result = Arborist::new(".")
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    if edge.name == "a" {
                        for name in ["j", "x"] {
                            let key = if name == optional {
                                "optionalDependencies"
                            } else {
                                "dependencies"
                            };
                            pkg[key][name] = json!("1");
                        }
                    } else if edge.name == "x" {
                        pkg["peerDependencies"] = json!({"j":"2"});
                    }
                    if edge.name == child && edge.spec == "1" {
                        pkg["dependencies"] = json!({"c":"1"});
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
            let nested = "node_modules/a/node_modules/j";
            assert_eq!(tree.inventory.get(top).unwrap().version(), "2.0.0");
            assert_eq!(tree.inventory.get(nested).unwrap().version(), "1.0.0");
            assert!(flags[top].peer);
            assert_eq!(flags[top].optional, optional == "x");
            assert_eq!(flags[nested].optional, optional == "j");
            if !child.is_empty() {
                let owner = if child == "x" {
                    "node_modules/x"
                } else {
                    nested
                };
                let edge = &tree.inventory.get(owner).unwrap().edges_out["c"];
                assert_eq!(edge.to.as_deref(), Some("node_modules/c"));
            }
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet and #fixDepFlags. A conflicting
// optional peer is extraneous on first install, absent on replay.
#[test]
fn a_displaced_optional_peer_is_only_requested_on_first_install() {
    use modpkg_arborist::Shrinkwrap;

    let root = json!({"name":"root","dependencies":{"a":"1"}});
    for plugin in ["b", "x"] {
        for strict in [false, true] {
            let arb = Arborist::new(".").with_strict_peer_deps(strict);
            let tree = arb
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    Ok(sibling_peer_package(edge, plugin, true))
                })
                .unwrap();
            let lock = tree.lockfile_v3().unwrap();
            let top = "node_modules/j";
            let nested = "node_modules/a/node_modules/j";
            assert_eq!(
                lock["packages"][top],
                json!({"version":"2.0.0","extraneous":true})
            );
            assert_eq!(lock["packages"][nested]["version"], "1.0.0");
            let flags = tree.calc_dep_flags(Default::default())[top];
            assert!(flags.optional && flags.peer && flags.extraneous);
            let hidden = tree.hidden_lockfile().unwrap();
            assert_eq!(hidden["packages"][top], lock["packages"][top]);
            for (optional, peer) in [(false, false), (true, false), (false, true)] {
                let options = modpkg_arborist::ReifyOptions {
                    omit: modpkg_arborist::Flags {
                        optional,
                        peer,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let inert = tree.inert(options).unwrap();
                assert_eq!(inert.contains(top), optional || peer);
                assert!(!inert.contains(nested));
            }
            let lock = Shrinkwrap::from_json(lock).unwrap();
            let prior = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let replay = arb
                .build_ideal_tree_at(root.clone(), Some(&prior), &[], |_| {
                    panic!("an absent optional peer must not trigger a lookup")
                })
                .unwrap();
            assert!(replay.inventory.get(top).is_none());
            assert_eq!(replay.inventory.get(nested).unwrap().version(), "1.0.0");
        }
    }
}

// npm/cli 7acc3775 #8726: npm 11.21.3 --no-save retains the invalid
// optional peer at the root even under --strict-peer-deps.
#[test]
fn no_save_hoists_the_optional_consumer_without_splitting_its_provider() {
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    for plugin in ["b", "x"] {
        for strict in [false, true] {
            let tree = Arborist::new(".")
                .with_save(false)
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    Ok(sibling_peer_package(edge, plugin, true))
                })
                .unwrap();
            let top = "node_modules/j";
            let node = tree
                .inventory
                .get(&format!("node_modules/{plugin}"))
                .unwrap();
            assert_eq!(node.edges_out["j"].to.as_deref(), Some(top));
            assert!(!tree.edge_valid(&node.edges_out["j"]));
            assert_eq!(tree.inventory.get(top).unwrap().version(), "1.0.0");
            assert_eq!(tree.inventory.query("name", Some("j")).count(), 1);
        }
    }
}

// npm/cli 7acc3775 #loadPeerSet. The displaced request is a real
// resolution failure, unlike an optional peer missing from the outset.
#[test]
fn an_unresolvable_displaced_optional_peer_reports_the_registry_error() {
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    for plugin in ["b", "x"] {
        let result = Arborist::build_ideal_tree(root.clone(), |edge| {
            if edge.name == "j" && edge.spec == "2" {
                return Err(modpkg_arborist::Error::new("ETARGET", "missing j@2"));
            }
            Ok(sibling_peer_package(edge, plugin, true))
        });
        assert_eq!(result.unwrap_err().code, "ETARGET");
    }
}

// npm/cli 7acc3775 #loadPeerSet and npm/arborist #325. Three consumers
// can share a peer. Required peers take precedence even when an optional
// peer sorts first, including under --no-save.
#[test]
fn a_shared_peer_can_displace_the_ordinary_sibling_for_an_entire_group() {
    let root = json!({"name":"root","dependencies":{"a":"1"}});
    for (required, save) in [
        ("", true),
        ("all", true),
        ("b", true),
        ("y", true),
        ("b", false),
        ("y", false),
    ] {
        for strict in [false, true] {
            let result = Arborist::new(".")
                .with_save(save)
                .with_strict_peer_deps(strict)
                .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                    if edge.name == "a" {
                        return Ok(json!({
                            "name":"a","version":"1.0.0",
                            "dependencies":{"b":"1","x":"1","y":"1","j":"1"}
                        }));
                    }
                    if edge.name == "j" {
                        return Ok(json!({"name":"j","version":format!("{}.0.0",edge.spec)}));
                    }
                    let optional = required != "all" && required != edge.name;
                    Ok(sibling_peer_package(edge, &edge.name, optional))
                });
            if strict && !required.is_empty() {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let top = tree.inventory.get("node_modules/j").unwrap();
            assert_eq!(top.version(), "2.0.0");
            assert_eq!(top.edges_in.len(), 3);
            assert_eq!(tree.inventory.query("name", Some("j")).count(), 2);
            let flags = tree.calc_dep_flags(Default::default())["node_modules/j"];
            assert!(flags.peer);
            assert_eq!(flags.optional, required.is_empty());
            assert_eq!(flags.extraneous, required.is_empty());
            for name in ["b", "x", "y"] {
                let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
                assert!(tree.edge_valid(&node.edges_out["j"]));
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and place-dep.js. npm 11.21.3
// shares a locked alias across compatible optional peers. A conflict
// precedes any fetch, and force leaves the winner private to its owner.
#[test]
fn optional_peers_must_agree_on_a_shared_alias_before_promotion() {
    check_shared_alias("@org/real", "npm:@org/real@2");
    check_shared_alias("removed-old", "npm:@org/real@2");
    // npm 11.21.3 reports the same ERESOLVE for the owner's locked
    // dist-tag. With force only the private provider survives.
    check_shared_alias("retired", "npm:@org/real@latest");
}

fn check_shared_alias(old: &str, request: &str) {
    use modpkg_arborist::Shrinkwrap;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    for direct in [true, false] {
        for (other, force) in [("2", false), ("1 || 2", false), ("1", false), ("1", true)] {
            let mut packages = json!({
                "":{"name":"root","dependencies":{"b":"1","second":"1"}},
                "node_modules/b":{
                    "version":"1.0.0","dependencies":{"util":request}
                },
                "node_modules/second":{
                    "version":"1.0.0","peerDependencies":{"util":other},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"name":old,"version":"1.0.0"},
                (nested):{"name":"@org/real","version":"2.0.0"}
            });
            if request.ends_with("@latest") {
                let url = "https://registry.npmjs.org/@org/real/-/real-2.0.0.tgz";
                packages[nested]["resolved"] = json!(url);
            }
            let first = if direct { "" } else { "node_modules/first" };
            if !direct {
                packages[""]["dependencies"]["first"] = json!("1");
                packages[first] = json!({"version":"1.0.0"});
            }
            packages[first]["peerDependencies"] = json!({"util":"npm:@org/real@2"});
            packages[first]["peerDependenciesMeta"] = json!({"util":{"optional":true}});
            let root = packages[""].clone();
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let arb = Arborist::new(".").with_force_peer_deps(force);
            let result = arb.build_ideal_tree_at(root, Some(&current), &[], |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            });
            if other == "1" && !force {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let location = if force { nested } else { slot };
            let provider = tree.inventory.get(location).unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(tree.registry_package_names(provider), ["@org/real"]);
            assert_eq!(tree.inventory.query("name", Some("util")).count(), 1);
            for loc in [first, "node_modules/second"] {
                let peer = &tree.inventory.get(loc).unwrap().edges_out["util"];
                assert!(tree.edge_valid(peer));
                assert_eq!(peer.to.as_deref(), (!force).then_some(slot));
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and #fixDepFlags. npm 11.21.3
// keeps a hoisted dependency of the stale provider only when the
// promoted provider or an independent root request still needs it.
#[test]
fn optional_peer_promotion_rechecks_the_stale_providers_hoisted_leaf() {
    use modpkg_arborist::Shrinkwrap;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let support = "node_modules/support";
    for name in ["util", "@org/real"] {
        for mask in 0..8 {
            let direct = mask & 1 != 0;
            let share = mask & 2 != 0;
            let pinned = mask & 4 != 0;
            let mut packages = json!({
                "":{"name":"root","dependencies":{"b":"1"}},
                "node_modules/b":{
                    "version":"1.0.0","dependencies":{"util":format!("npm:{name}@2")}
                },
                (slot):{"name":name,"version":"1.0.0","dependencies":{"support":"1"}},
                (nested):{"name":name,"version":"2.0.0"},
                (support):{"version":"1.0.0"}
            });
            let plugin = if direct { "" } else { "node_modules/plugin" };
            if !direct {
                packages[""]["dependencies"]["plugin"] = json!("1");
                packages[plugin] = json!({"version":"1.0.0"});
            }
            packages[plugin]["peerDependencies"] = json!({"util":"2"});
            packages[plugin]["peerDependenciesMeta"] = json!({"util":{"optional":true}});
            if share {
                packages[nested]["dependencies"] = json!({"support":"1"});
            }
            if pinned {
                packages[""]["dependencies"]["support"] = json!("1");
            }
            let root = packages[""].clone();
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            assert!(tree.inventory.get(nested).is_none());
            let provider = tree.inventory.get(slot).unwrap();
            assert_eq!(provider.version(), "2.0.0");
            assert_eq!(tree.registry_package_names(provider), [name]);
            assert_eq!(tree.inventory.get(support).is_some(), share || pinned);
            if let Some(leaf) = tree.inventory.get(support) {
                assert_eq!(
                    leaf.edges_in.len(),
                    usize::from(share) + usize::from(pinned)
                );
            }
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode then #fixDepFlags. On npm
// 11.21.3 a return edge inside an old dependency cannot by itself
// anchor the cycle after promotion. Another ordinary owner can.
#[test]
fn optional_peer_promotion_rechecks_shared_and_private_cycles() {
    use modpkg_arborist::Shrinkwrap;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let support = "node_modules/support";
    let private = "node_modules/support/node_modules/child";
    for child in ["node_modules/child", private] {
        for mask in 0..8 {
            let share = mask & 1 != 0;
            let retained = mask & 2 != 0;
            let cycle = mask & 4 != 0;
            let mut packages = json!({
                "":{"name":"root","dependencies":{"b":"1","plugin":"1"}},
                "node_modules/b":{
                    "version":"1.0.0","dependencies":{"util":"npm:@org/real@2"}
                },
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"npm:@org/real@2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                (slot):{"name":"@org/real","version":"1.0.0","dependencies":{"support":"1"}},
                (nested):{"name":"@org/real","version":"2.0.0"},
                (support):{"version":"1.0.0","dependencies":{"child":"1"}},
                (child):{"version":"1.0.0"}
            });
            if share {
                packages[nested]["dependencies"] = json!({"support":"1"});
            }
            if retained {
                packages[""]["dependencies"]["d"] = json!("1");
                packages["node_modules/d"] = json!({
                    "version":"1.0.0","dependencies":{"support":"1"}
                });
            }
            if cycle {
                packages[child]["dependencies"] = json!({"support":"1"});
            }
            let root = packages[""].clone();
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            assert!(tree.inventory.get(nested).is_none());
            assert_eq!(tree.inventory.get(slot).unwrap().version(), "2.0.0");
            for loc in [support, child] {
                assert_eq!(tree.inventory.get(loc).is_some(), share || retained);
            }
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #loadPeerSet. npm 11.21.3
// sees a conflict behind a required alias before placing the plugin.
// All three packages stay together beside the incompatible root pin.
#[test]
fn fresh_peer_alias_keeps_its_transitive_group_private() {
    check_alias_group(None);
}

// The same npm 11.21.3 run after adding a to an existing lock only
// fetches the new group, never the already resolved host@1.
#[test]
fn a_new_alias_group_respects_a_locked_ancestor() {
    let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"requires":true,"packages":{
            "":{"name":"root","dependencies":{"host":"1"}},
            "node_modules/host":{
                "version":"1.0.0","resolved":"https://registry.npmjs.org/host/-/host-1.0.0.tgz"
            }
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    check_alias_group(Some(&tree));
}

fn check_alias_group(lock: Option<&Tree>) {
    for target in ["bridge", "@org/b"] {
        check_alias_owner(lock, target, false, &format!("npm:{target}@1"));
    }
    // A plain tag has the same transitive group as the alias.
    check_alias_owner(lock, "bridge", false, "next");
}

// npm 11.21.3 loads the same new group when a sibling has a
// private pin of the same alias. That slot remains untouched.
#[test]
fn an_unrelated_private_alias_does_not_stop_peer_lookahead() {
    let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"requires":true,"packages":{
            "":{"name":"root","dependencies":{"other":"1","host":"1"}},
            "node_modules/other":{
                "version":"1.0.0","dependencies":{"bridge":"npm:@org/b@2"}
            },
            "node_modules/other/node_modules/bridge":{"name":"@org/b","version":"2.0.0"},
            "node_modules/host":{
                "version":"1.0.0","resolved":"https://registry.npmjs.org/host/-/host-1.0.0.tgz"
            }
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    check_alias_owner(Some(&tree), "@org/b", true, "npm:@org/b@1");
    // npm 11.21.3 also checks the peers of the release behind a tag.
    // The sibling's private 2.x cannot replace this lookup.
    check_alias_owner(Some(&tree), "@org/b", true, "npm:@org/b@next");
}

fn check_alias_owner(lock: Option<&Tree>, target: &str, sibling: bool, spec: &str) {
    let mut root = json!({"name":"root","dependencies":{"a":"1","host":"1"}});
    if sibling {
        root["dependencies"]["other"] = json!("1");
    }
    for (strict, force) in [(false, false), (true, false), (false, true)] {
        let arb = Arborist::new(".")
            .with_strict_peer_deps(strict)
            .with_force_peer_deps(force);
        let mut requests = Vec::new();
        let tree = arb
            .build_ideal_tree_at(root.clone(), lock, &[], |edge| {
                requests.push(format!("{}@{}", edge.name, edge.spec));
                let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
                match edge.name.as_str() {
                    "a" => pkg["dependencies"] = json!({"plugin":"1"}),
                    "plugin" => pkg["peerDependencies"] = json!({"bridge":spec}),
                    "bridge" => {
                        assert_eq!(edge.spec, spec);
                        pkg["name"] = json!(target);
                        if spec.ends_with("next") {
                            let file = target.rsplit('/').next().unwrap();
                            let host = "https://registry.npmjs.org";
                            let url = format!("{host}/{target}/-/{file}-1.0.0.tgz");
                            pkg["resolved"] = json!(url);
                        }
                        pkg["peerDependencies"] = json!({"host":"2"});
                    }
                    "host" => pkg["version"] = json!(format!("{}.0.0", edge.spec)),
                    other => panic!("unexpected request for {other}"),
                }
                Ok(pkg)
            })
            .unwrap();
        let expected = if lock.is_some() { 4 } else { 5 };
        assert_eq!(requests.len(), expected, "{requests:?}");
        let host = tree.inventory.get("node_modules/host").unwrap();
        assert_eq!(host.version(), "1.0.0");
        let parent = "node_modules/a/node_modules";
        let bridge = tree.inventory.get(&format!("{parent}/bridge")).unwrap();
        assert_eq!(bridge.package_name(), target);
        assert_eq!(tree.registry_package_names(bridge), [target]);
        let plugin = tree.inventory.get(&format!("{parent}/plugin")).unwrap();
        assert!(tree.edge_valid(&plugin.edges_out["bridge"]));
        assert!(tree.edge_valid(&bridge.edges_out["host"]));
        let private = tree.inventory.get(&format!("{parent}/host")).unwrap();
        assert_eq!(private.version(), "2.0.0");
        if sibling {
            let pin = "node_modules/other/node_modules/bridge";
            assert_eq!(tree.inventory.get(pin).unwrap().version(), "2.0.0");
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and Node.canDedupe. In npm
// 11.21.3 each locked tag accepts its existing tarball. A newer private
// release remains in place unless preferDedupe allows sharing the older pin.
#[test]
fn competing_locked_tags_recompute_omission_after_deduplication() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    let slot = "node_modules/util";
    let b = "node_modules/b/node_modules/util";
    let c = "node_modules/c/node_modules/util";
    for name in ["util", "@org/real"] {
        let request = |selector: &str| {
            if name == "util" {
                selector.to_owned()
            } else {
                format!("npm:{name}@{selector}")
            }
        };
        let pin = |version: &str| {
            let file = name.rsplit('/').next().unwrap();
            let url = format!("https://registry.npmjs.org/{name}/-/{file}-{version}.tgz");
            json!({"name":name,"version":version,"resolved":url})
        };
        for version in ["2", "3"] {
            let root = json!({
                "name":"root","dependencies":{"plugin":"1","c":"1"},"devDependencies":{"b":"1"}
            });
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"requires":true,"packages":{
                    "":root,
                    "node_modules/b":{"version":"1.0.0","dependencies":{"util":request("latest")}},
                    "node_modules/c":{"version":"1.0.0","dependencies":{"util":request("beta")}},
                    "node_modules/plugin":{
                        "version":"1.0.0","peerDependencies":{"util":request(version)},
                        "peerDependenciesMeta":{"util":{"optional":true}}
                    },
                    (slot):{"name":"retired","version":"1.0.0"},
                    (b):pin("2.0.0"),(c):pin("3.0.0")
                }
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            for prefer in [false, true] {
                let arb = Arborist::new(".").with_prefer_dedupe(prefer);
                let tree = arb
                    .build_ideal_tree_at(root.clone(), Some(&current), &[], |edge| {
                        panic!("unexpected fetch {edge:?}")
                    })
                    .unwrap();
                let provider = tree.inventory.get(slot).unwrap();
                assert_eq!(provider.package_name(), name);
                assert_eq!(provider.version(), format!("{version}.0.0"));
                let shared = prefer || version == "3";
                assert!(tree.inventory.get(b).is_none());
                assert_eq!(tree.inventory.get(c).is_none(), shared);
                let flags = tree.calc_dep_flags(Flags::default())[slot];
                assert_eq!(flags.dev_optional, !shared);
                assert!(!flags.dev && !flags.optional && !flags.peer);
            }
        }
    }
}

// npm/cli@7acc3775 build-ideal-tree.js #fetchManifest and #loadPeerSet.
// npm 11.21.3 loads each alias and host@2 once. Both consumers then get
// their own private group because the project directly requires host@1.
#[test]
fn independent_peer_groups_reuse_manifests_but_keep_distinct_placements() {
    let root = json!({"name":"root","dependencies":{"a":"1","b":"1","host":"1"}});
    let cases = [
        ("bridge", "next", "1.0.0"),
        ("@org/real", "next", "1.0.0"),
        ("@org/real", "beta", "2.0.0"),
        // Different raw requests can still pick the very same release.
        ("@org/real", "1", "1.0.0"),
    ];
    for (target, second, second_version) in cases {
        let first_spec = format!("npm:{target}@next");
        let second_spec = format!("npm:{target}@{second}");
        let mut requests = Vec::new();
        let tree = Arborist::build_ideal_tree(root.clone(), |edge| {
            requests.push(format!("{}@{}", edge.name, edge.spec));
            let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
            match edge.name.as_str() {
                "a" => pkg["dependencies"] = json!({"pa":"1"}),
                "b" => pkg["dependencies"] = json!({"pb":"1"}),
                "pa" => pkg["peerDependencies"] = json!({"bridge":first_spec}),
                "pb" => pkg["peerDependencies"] = json!({"bridge":second_spec}),
                "bridge" => {
                    let version = if edge.spec == first_spec {
                        "1.0.0"
                    } else {
                        assert_eq!(edge.spec, second_spec);
                        second_version
                    };
                    pkg["version"] = json!(version);
                    pkg["name"] = json!(target);
                    let file = target.rsplit('/').next().unwrap();
                    let base = "https://registry.npmjs.org";
                    let url = format!("{base}/{target}/-/{file}-{version}.tgz");
                    pkg["resolved"] = json!(url);
                    pkg["peerDependencies"] = json!({"host":"2"});
                }
                "host" => pkg["version"] = json!(format!("{}.0.0", edge.spec)),
                other => panic!("unexpected request for {other}"),
            }
            Ok(pkg)
        })
        .unwrap();
        let count = if second == "next" { 7 } else { 8 };
        assert_eq!(requests.len(), count, "{requests:?}");
        for (owner, version) in [("a", "1.0.0"), ("b", second_version)] {
            let parent = format!("node_modules/{owner}/node_modules");
            let bridge = tree.inventory.get(&format!("{parent}/bridge")).unwrap();
            let host = tree.inventory.get(&format!("{parent}/host")).unwrap();
            assert_eq!(bridge.package_name(), target);
            assert_eq!(bridge.version(), version);
            assert_eq!(host.version(), "2.0.0");
            assert_eq!(bridge.edges_out["host"].to.as_ref(), Some(&host.location));
        }
        let top = tree.inventory.get("node_modules/host").unwrap();
        assert_eq!(top.version(), "1.0.0");
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode (#9249).
// npm 11.21.3 reuses the private util and its optional peer when the
// project pins that peer independently, preserving its original flags.
#[test]
fn promoted_provider_keeps_independently_requested_optional_peers() {
    use modpkg_arborist::Shrinkwrap;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let child = "node_modules/ch";
    // Also cover the same peer pinned by a separate root dependency.
    for (owner, field) in [
        ("", ""),
        ("", "dependencies"),
        ("", "devDependencies"),
        ("", "optionalDependencies"),
        ("", "peerDependencies"),
        ("dependencies", "dependencies"),
        ("dependencies", "optionalDependencies"),
        ("dependencies", "peerDependencies"),
        ("devDependencies", "dependencies"),
        ("devDependencies", "optionalDependencies"),
        ("devDependencies", "peerDependencies"),
    ] {
        let mut packages = json!({
            "":{"name":"root","dependencies":{"b":"1","plugin":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            (slot):{"version":"1.0.0"},
            (nested):{
                "version":"2.0.0","peerDependencies":{"ch":"1"},
                "peerDependenciesMeta":{"ch":{"optional":true}}
            },
            (child):{"version":"1.0.0"}
        });
        if !owner.is_empty() {
            packages[""][owner]["other"] = json!("1");
            packages["node_modules/other"] = json!({"version":"1.0.0",(field):{"ch":"1"}});
        } else if !field.is_empty() {
            packages[""][field]["ch"] = json!("1");
        }
        let root = packages[""].clone();
        let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
            panic!("unexpected request for {}@{}", edge.name, edge.spec)
        })
        .unwrap();
        assert!(tree.inventory.get(nested).is_none());
        let winner = tree.inventory.get(slot).unwrap();
        assert_eq!(winner.version(), "2.0.0", "{field}");
        let peer = &winner.edges_out["ch"];
        if field.is_empty() {
            assert!(peer.to.is_none());
            assert!(tree.inventory.get(child).is_none());
            continue;
        }
        assert_eq!(peer.to.as_deref(), Some(child));
        assert!(tree.edge_valid(peer));
        let state = tree.calc_dep_flags(Default::default())[child];
        assert!(!state.extraneous && !state.dev);
        let dev = owner == "devDependencies" || field == "devDependencies";
        assert_eq!(state.dev_optional, dev && field != "optionalDependencies");
        assert_eq!(state.optional, field == "optionalDependencies");
        assert_eq!(state.peer, field == "peerDependencies");
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #findHoistableNode (#9249).
// npm 11.21.3 drops ch and its unshared child after promoting util,
// whether the child is hoisted or private to ch. A direct root
// dependency keeps the same child and its descendants in production.
#[test]
fn promotion_drops_the_unrequested_optional_peer_subtree() {
    use modpkg_arborist::Shrinkwrap;

    let slot = "node_modules/util";
    let nested = "node_modules/b/node_modules/util";
    let child = "node_modules/ch";
    let private = "node_modules/ch/node_modules/y";
    for (field, leaf, owner) in [
        ("dependencies", "node_modules/y", ""),
        ("optionalDependencies", "node_modules/y", ""),
        ("peerDependencies", "node_modules/y", ""),
        ("dependencies", private, ""),
        ("optionalDependencies", private, ""),
        ("dependencies", "node_modules/y", "y"),
        ("optionalDependencies", "node_modules/y", "y"),
        ("peerDependencies", "node_modules/y", "y"),
        ("dependencies", "node_modules/y", "consumer"),
        ("optionalDependencies", "node_modules/y", "consumer"),
        ("peerDependencies", "node_modules/y", "consumer"),
    ] {
        let mut root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
        let shared = !owner.is_empty();
        if shared {
            root["dependencies"][owner] = json!("1");
        }
        let mut data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":root,
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"util":"2"},
                "peerDependenciesMeta":{"util":{"optional":true}}
            },
            (slot):{"version":"1.0.0"},
            (nested):{
                "version":"2.0.0","peerDependencies":{"ch":"1"},
                "peerDependenciesMeta":{"ch":{"optional":true}}
            },
            (child):{"version":"1.0.0",(field):{"y":"1"}},
            (leaf):{"version":"1.0.0"}
        }});
        if owner == "consumer" {
            data["packages"]["node_modules/consumer"] =
                json!({"version":"1.0.0","dependencies":{"y":"1"}});
        }
        let grandchild = if leaf == "node_modules/y" {
            "node_modules/z"
        } else {
            "node_modules/ch/node_modules/y/node_modules/z"
        };
        if shared || field == "dependencies" {
            data["packages"][leaf]["dependencies"] = json!({"z":"1"});
            data["packages"][grandchild] = json!({"version":"1.0.0"});
        }
        let lock = Shrinkwrap::from_json(data).unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        assert_eq!(
            current.inventory.get(grandchild).is_some(),
            shared || field == "dependencies"
        );
        let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
            panic!("unexpected request for {}@{}", edge.name, edge.spec)
        })
        .unwrap();
        let winner = tree.inventory.get(slot).unwrap();
        assert_eq!(winner.version(), "2.0.0", "{field} / {leaf}");
        assert!(winner.edges_out["ch"].to.is_none());
        if shared {
            let flags = tree.calc_dep_flags(Default::default());
            for location in [leaf, grandchild] {
                assert_eq!(flags[location], modpkg_arborist::Flags::default());
            }
        } else {
            assert!(tree.inventory.get(leaf).is_none());
            assert!(tree.inventory.get(grandchild).is_none());
        }
        for location in [nested, child] {
            assert!(tree.inventory.get(location).is_none(), "{field} / {location}");
        }
    }
}

// npm/cli 7acc3775 #findHoistableNode and #fixDepFlags (#9249).
// npm 11.21.3 retains y and z with the independent path's flags after
// pruning ch. The optional or peer edge can sit on either side of an
// intermediate consumer, or directly on the project. A dev owner
// overlaps the stale optional path unless its own request is optional.
#[test]
fn promotion_preserves_shared_paths_through_a_pruned_consumer() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    let dev = "devDependencies";
    let optional = "optionalDependencies";
    let peer = "peerDependencies";
    let prod = "dependencies";
    for field in [prod, optional, peer] {
        for (direct, via) in [
            (optional, None),
            (optional, Some(prod)),
            (prod, Some(optional)),
            (peer, None),
            (peer, Some(prod)),
            (prod, Some(peer)),
            (dev, None),
            (dev, Some(prod)),
            (dev, Some(peer)),
            (dev, Some(optional)),
        ] {
            let owner = if via.is_some() { "consumer" } else { "y" };
            let mut root = json!({"name":"root","dependencies":{"b":"1","plugin":"1"}});
            root[direct][owner] = json!("1");
            let mut packages = json!({
                "":root,
                "node_modules/b":{"version":"1.0.0","dependencies":{"util":"2"}},
                "node_modules/plugin":{
                    "version":"1.0.0","peerDependencies":{"util":"2"},
                    "peerDependenciesMeta":{"util":{"optional":true}}
                },
                "node_modules/util":{"version":"1.0.0"},
                "node_modules/b/node_modules/util":{
                    "version":"2.0.0","peerDependencies":{"ch":"1"},
                    "peerDependenciesMeta":{"ch":{"optional":true}}
                },
                "node_modules/ch":{"version":"1.0.0",(field):{"y":"1"}},
                "node_modules/y":{"version":"1.0.0","dependencies":{"z":"1"}},
                "node_modules/z":{"version":"1.0.0"}
            });
            if let Some(kind) = via {
                let consumer = json!({"version":"1.0.0",(kind):{"y":"1"}});
                packages["node_modules/consumer"] = consumer;
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"requires":true,"packages":packages
            }))
            .unwrap();
            let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let tree = Arborist::build_ideal_tree_with_lock(root, Some(&current), |edge| {
                panic!("unexpected request for {}@{}", edge.name, edge.spec)
            })
            .unwrap();
            let winner = tree.inventory.get("node_modules/util").unwrap();
            assert_eq!(winner.version(), "2.0.0");
            assert!(tree.inventory.get("node_modules/ch").is_none());
            let flags = tree.calc_dep_flags(Flags::default());
            let expected = Flags {
                optional: direct == optional || via == Some(optional),
                peer: direct == peer || via == Some(peer),
                dev_optional: direct == dev && via != Some(optional),
                ..Flags::default()
            };
            let omit = Flags {
                dev: true,
                ..Flags::default()
            };
            for loc in ["node_modules/y", "node_modules/z"] {
                assert_eq!(flags[loc], expected, "{field} / {direct} / {via:?}");
                assert!(!tree.should_omit_at(loc, flags[loc], omit));
            }
        }
    }
}

// npm/cli 7acc3775 #fixDepFlags runs calcDepFlags before #idealTreePrune.
// npm 11.21.3 commits devOptional for both y and z after dropping ch.
// Without the stale path y and z remain dev-only.
#[test]
fn a_pruned_advisory_peer_contributes_to_the_dev_optional_overlap() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    let root = json!({"dependencies":{"plugin":"1"},"devDependencies":{"y":"1"}});
    let fields = ["dependencies", "optionalDependencies", "peerDependencies"];
    for field in fields.into_iter().chain([""]) {
        let mut data = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":root,
            "node_modules/plugin":{
                "version":"1.0.0","peerDependencies":{"ch":"1"},
                "peerDependenciesMeta":{"ch":{"optional":true}}
            },
            "node_modules/ch":{"version":"1.0.0"},
            "node_modules/y":{"version":"1.0.0","dependencies":{"z":"1"}},
            "node_modules/z":{"version":"1.0.0"}
        }});
        if !field.is_empty() {
            data["packages"]["node_modules/ch"][field] = json!({"y":"1"});
        }
        let lock = Shrinkwrap::from_json(data).unwrap();
        let current = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let manifest = root.clone();
        let mut tree = Arborist::build_ideal_tree_with_lock(manifest, Some(&current), |edge| {
            panic!("unexpected request for {}@{}", edge.name, edge.spec)
        })
        .unwrap();
        assert!(tree.inventory.get("node_modules/ch").is_none());
        let flags = tree.calc_dep_flags(Flags::default());
        let packages = &tree.lockfile().unwrap()["packages"];
        let dev = Flags {
            dev: true,
            ..Flags::default()
        };
        let both = Flags {
            optional: true,
            ..dev
        };
        for slot in ["node_modules/y", "node_modules/z"] {
            assert_eq!(flags[slot].dev_optional, !field.is_empty());
            assert_eq!(tree.should_omit_at(slot, flags[slot], dev), field.is_empty());
            assert!(tree.should_omit_at(slot, flags[slot], both));
            assert_eq!(packages[slot].get("devOptional").is_some(), !field.is_empty());
        }
        // Editing the project invalidates the overlap even if the same
        // slots survive. A fresh flag walk sees only the live dev path.
        let project = tree.inventory.delete("").unwrap();
        tree.inventory.add(project);
        assert!(tree.calc_dep_flags(Flags::default())["node_modules/y"].dev);
    }
}
