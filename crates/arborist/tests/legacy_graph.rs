//! Reduced npm/cli workspaces/arborist/test/arborist/load-virtual.js fixtures.
//! Archive digests are omitted where only the placement graph is relevant.
use modpkg_arborist::{Arborist, Flags, Shrinkwrap};
use serde_json::{json, Value};
use std::fs;

fn project(manifest: Option<Value>, lock: Value) -> (tempfile::TempDir, Arborist) {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    if let Some(pkg) = manifest {
        fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    }
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    (dir, arb)
}

#[test]
fn empty_root_with_and_without_manifest() {
    for manifest in [Some(json!({})), None] {
        let (_dir, arb) = project(manifest, json!({"lockfileVersion":1}));
        let tree = arb.load_virtual().unwrap();
        assert!(tree.root().unwrap().edges_out.is_empty());
        assert_eq!(tree.inventory.iter().count(), 1);
        assert_eq!(tree.hidden_lockfile().unwrap()["packages"], json!({}));
    }
}

#[test]
fn old_lock_hoists_wrappy() {
    let (_dir, arb) = project(
        Some(json!({"dependencies":{"once":"^1.4.0"}})),
        json!({
            "requires":true,"lockfileVersion":1,"dependencies":{
                "once":{"version":"1.4.0","requires":{"wrappy":"1"}},
                "wrappy":{"version":"1.0.2"}
            }
        }),
    );
    let tree = arb.load_virtual().unwrap();
    let once = tree.inventory.get("node_modules/once").unwrap();
    let wrappy = &once.edges_out["wrappy"];
    assert_eq!(wrappy.to.as_deref(), Some("node_modules/wrappy"));
    assert!(tree.edge_valid(wrappy));
}

#[test]
fn dev_optional_and_production_paths() {
    let (_dir, arb) = project(
        Some(json!({
            "name":"dev-deps","version":"1.0.0","dependencies":{"once":"^1.4.0"},
            "devDependencies":{"tcompare":"^4.0.1"},"optionalDependencies":{"inflight":"^1.0.6"}
        })),
        json!({"name":"dev-deps","version":"1.0.0","lockfileVersion":1,"requires":true,"dependencies":{
            "diff-frag":{"version":"1.0.1","dev":true},
            "inflight":{"version":"1.0.6","optional":true,"requires":{"once":"^1.3.0","wrappy":"1"}},
            "once":{"version":"1.4.0","requires":{"wrappy":"1"}},
            "tcompare":{"version":"4.0.1","dev":true,"requires":{"diff-frag":"^1.0.1"}},
            "wrappy":{"version":"1.0.2"}
        }}),
    );
    let lock = Shrinkwrap::load(&arb.path).unwrap();
    assert_eq!(
        lock.packages["node_modules/inflight"]["dependencies"],
        json!({"once":"^1.3.0","wrappy":"1"})
    );
    assert_eq!(
        lock.packages["node_modules/tcompare"]["dependencies"],
        json!({"diff-frag":"^1.0.1"})
    );
    let tree = arb.load_virtual().unwrap();
    let flags = tree.calc_dep_flags(Flags::default());
    for (name, dev, optional) in [
        ("tcompare", true, false),
        ("diff-frag", true, false),
        ("inflight", false, true),
        ("once", false, false),
        ("wrappy", false, false),
    ] {
        let location = format!("node_modules/{name}");
        let f = flags[location.as_str()];
        assert_eq!(
            (f.dev, f.optional, f.extraneous),
            (dev, optional, false),
            "{name}"
        );
    }
}

#[test]
fn do_not_bundle_the_entire_universe() {
    // tap-old-lockfile contains many transitively bundled modules. Only
    // immediate dependencies in tap's requires form bundleDependencies.
    let names = [
        "ink",
        "treport",
        "@types/react",
        "import-jsx",
        "minipass",
        "signal-exit",
        "tap-parser",
        "tap-yaml",
        "yaml",
    ];
    let mut tap = json!({"version":"14.10.5","requires":{"ordinary":"*"},"dependencies":{
        "ordinary":{"version":"1.0.0"},
        "transitive":{"version":"1.0.0","bundled":true}
    }});
    for name in names {
        tap["requires"][name] = json!("*");
        tap["dependencies"][name] = json!({"version":"1.0.0","bundled":true});
    }
    tap["dependencies"]["ink"]["requires"] = json!({"transitive":"*","child":"*"});
    tap["dependencies"]["ink"]["dependencies"] =
        json!({"child":{"version":"1.0.0","bundled":true}});
    let (_dir, arb) = project(
        Some(json!({"dependencies":{"tap":"*"}})),
        json!({"lockfileVersion":1,"dependencies":{"tap":tap}}),
    );
    let tree = arb.load_virtual().unwrap();
    let parent = tree.inventory.get("node_modules/tap").unwrap();
    let actual = parent.package["bundleDependencies"].as_array().unwrap();
    assert_eq!(actual.len(), names.len());
    for name in names {
        assert!(parent.bundles(name));
    }
    assert!(!parent.bundles("transitive"));
    assert!(!parent.bundles("ordinary"));
    let ink = tree
        .inventory
        .get("node_modules/tap/node_modules/ink")
        .unwrap();
    assert!(!ink.bundles("child"));
    assert!(tree.is_archive_member(ink));
}

#[test]
fn nested_bundle_uses_its_own_dependency_copy() {
    let parent = "node_modules/@isaacs/testing-bundledeps";
    let inner = format!("{parent}/node_modules/@isaacs/testing-bundledeps-b");
    let outer = "node_modules/@isaacs/testing-bundledeps-b";
    let a = format!("{parent}/node_modules/@isaacs/testing-bundledeps-a");
    let c = "node_modules/@isaacs/testing-bundledeps-c";
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":{
        "":{"dependencies":{"@isaacs/testing-bundledeps":"^1.0.0"}},
        (parent):{"version":"1.0.0","bundleDependencies":["@isaacs/testing-bundledeps-a"],"dependencies":{"@isaacs/testing-bundledeps-a":"*","@isaacs/testing-bundledeps-c":"*"}},
        (a.clone()):{"version":"1.0.0","inBundle":true,"dependencies":{"@isaacs/testing-bundledeps-b":"*"}},
        (inner.clone()):{"version":"1.0.0","inBundle":true},
        (outer):{"version":"1.0.0"},
        (c):{"version":"1.0.0","dependencies":{"@isaacs/testing-bundledeps-b":"*"}}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(
        tree.inventory.get(&a).unwrap().edges_out["@isaacs/testing-bundledeps-b"]
            .to
            .as_deref(),
        Some(inner.as_str())
    );
    assert_eq!(
        tree.inventory.get(c).unwrap().edges_out["@isaacs/testing-bundledeps-b"]
            .to
            .as_deref(),
        Some(outer)
    );
    assert_eq!(
        tree.bundled_locations(),
        std::collections::HashSet::from([a.as_str(), inner.as_str()])
    );
}
