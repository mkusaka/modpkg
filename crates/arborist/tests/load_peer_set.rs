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

// npm 12.2.3 install includes the nested optional provider for this conflict.
// Its lock metadata marks the provider extraneous; npm ci omits it on replay.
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
    assert!(ideal.inventory.get(nested).is_some());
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
    lock["packages"]
        ["node_modules/git-raw-commits/node_modules/@conventional-changelog/git-client"]
        .as_object_mut()
        .unwrap()
        .shift_remove("peerDependenciesMeta");
    assert_eq!(build(&lock, unavailable).unwrap_err().code, "EFETCH");
}

// A holder declares its provider as an npm alias. The plugin's bare semver
// peer still resolves by install name at that holder, as in npm 12.2.3.
#[test]
fn required_peer_looks_through_a_pending_exact_sibling_alias() {
    let root = json!({"name":"root","version":"1.0.0","dependencies":{"holder":"1","shared":"npm:dual@1.0.0"}});
    let tree = Arborist::build_ideal_tree(root, |edge| {
        Ok(match (edge.name.as_str(), edge.spec.as_str()) {
            ("holder", _) => json!({"name":"holder","version":"1.0.0","dependencies":{"plugin":"1","shared":"npm:dual@2.0.0"}}),
            ("plugin", _) => json!({"name":"plugin","version":"1.0.0","peerDependencies":{"shared":"2.0.0"}}),
            ("shared", "npm:dual@1.0.0") => json!({"name":"dual","version":"1.0.0"}),
            ("shared", "npm:dual@2.0.0") => json!({"name":"dual","version":"2.0.0"}),
            _ => return Err(modpkg_arborist::Error::new("E404", &edge.name)),
        })
    }).unwrap();
    let plugin = tree
        .inventory
        .get("node_modules/holder/node_modules/plugin")
        .unwrap();
    let shared = tree
        .inventory
        .get("node_modules/holder/node_modules/shared")
        .unwrap();
    assert_eq!(
        plugin.edges_out["shared"].to.as_deref(),
        Some(shared.location.as_str())
    );
    assert_eq!(
        (shared.package_name(), shared.version.as_deref()),
        ("dual", Some("2.0.0"))
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/shared")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
}

// Two peers request the same slot and the same version, but their parents
// bind that slot to distinct registry packages. Virtual peer manifests may
// not escape the branch that explicitly requested their identity.
#[test]
fn exact_sibling_aliases_remain_bound_to_the_requesting_branch() {
    let root = json!({"name":"root","version":"1.0.0","dependencies":{
        "shared":"npm:dual@2.0.0","holder-a":"1","holder-b":"1"}});
    let tree = Arborist::build_ideal_tree(root, |edge| {
        Ok(match (edge.name.as_str(), edge.spec.as_str()) {
            ("holder-a", _) => json!({"name":"holder-a","version":"1.0.0","dependencies":{"plugin-a":"1","shared":"npm:first@1.0.0"}}),
            ("holder-b", _) => json!({"name":"holder-b","version":"1.0.0","dependencies":{"plugin-b":"1","shared":"npm:second@1.0.0"}}),
            ("plugin-a" | "plugin-b", _) => json!({"name":edge.name,"version":"1.0.0","peerDependencies":{"shared":"1.0.0"}}),
            ("shared", "npm:dual@2.0.0") => json!({"name":"dual","version":"2.0.0"}),
            ("shared", "npm:first@1.0.0") => json!({"name":"first","version":"1.0.0"}),
            ("shared", "npm:second@1.0.0") => json!({"name":"second","version":"1.0.0"}),
            _ => return Err(modpkg_arborist::Error::new("E404", &edge.name)),
        })
    }).unwrap();
    for (suffix, identity) in [("a", "first"), ("b", "second")] {
        let parent = format!("node_modules/holder-{suffix}/node_modules");
        let plugin = tree
            .inventory
            .get(&format!("{parent}/plugin-{suffix}"))
            .unwrap();
        let shared = tree.inventory.get(&format!("{parent}/shared")).unwrap();
        assert_eq!(
            plugin.edges_out["shared"].to.as_deref(),
            Some(shared.location.as_str())
        );
        assert_eq!(shared.package_name(), identity);
    }
}

// Both virtual peer lookaheads and the eventual ordinary edge consult the
// same scoped registry request. A moving dist-tag must not select a different
// manifest between lookahead and installation.
#[test]
fn range_and_tag_aliases_reuse_the_scoped_manifest_chosen_for_peers() {
    for declared in ["npm:dual@^1", "npm:dual@latest"] {
        let root = json!({"name":"root","version":"1.0.0","dependencies":{
            "shared":"npm:dual@2.0.0","holder":"1"}});
        let mut owner_fetches = 0;
        let tree = Arborist::build_ideal_tree(root, |edge| {
            Ok(match (edge.name.as_str(), edge.spec.as_str()) {
                ("holder", _) => json!({"name":"holder","version":"1.0.0","dependencies":{
                    "plugin-a":"1","plugin-b":"1","shared":declared}}),
                ("plugin-a" | "plugin-b", _) => json!({"name":edge.name,"version":"1.0.0","peerDependencies":{"shared":"^1"}}),
                // The registry always supplies a tarball resolution. Even this
                // conflicting ancestor therefore passes a raw dist-tag check.
                ("shared","npm:dual@2.0.0") => json!({"name":"dual","version":"2.0.0","resolved":"https://registry.npmjs.org/dual/-/dual-2.0.0.tgz"}),
                ("shared", spec) if spec == declared => {
                    assert_eq!(edge.from, "node_modules/holder");
                    owner_fetches += 1;
                    json!({"name":"dual","version":"1.0.0","resolved":"https://registry.npmjs.org/dual/-/dual-1.0.0.tgz"})
                },
                _ => return Err(modpkg_arborist::Error::new("E404", &edge.name)),
            })
        }).unwrap();
        assert_eq!(owner_fetches, 1, "{declared}");
        let provider = tree
            .inventory
            .get("node_modules/holder/node_modules/shared")
            .unwrap();
        assert_eq!(provider.version.as_deref(), Some("1.0.0"));
        for plugin in ["plugin-a", "plugin-b"] {
            let name = format!("node_modules/holder/node_modules/{plugin}");
            assert_eq!(
                tree.inventory.get(&name).unwrap().edges_out["shared"]
                    .to
                    .as_deref(),
                Some(provider.location.as_str())
            );
        }
    }
}
