//! Engine and platform cases in npm/cli test/arborist/build-ideal-tree.js.
//! The install planner evaluates the completed graph before extraction.
use modpkg_arborist::{arborist::EnginePolicy, Arborist, Flags, ReifyOptions, Tree};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn tree(section: &str, pkg: &str, platform: bool) -> Tree {
    let root = json!({"name":"engine-platform-test","version":"1.0.0",(section):{(pkg):"1.0.0"}});
    Arborist::build_ideal_tree(root, |edge| {
        let mut manifest = json!({"name":edge.name,"version":"1.0.0"});
        if platform {
            manifest["os"] = json!(["unsupported-test-os"]);
        } else {
            manifest["engines"] = json!({"node":"4.0.0"});
        }
        Ok(manifest)
    })
    .unwrap()
}

fn options(omit: Flags) -> ReifyOptions<'static> {
    ReifyOptions {
        omit,
        dependency_engines: Some(EnginePolicy {
            strict: true,
            force: false,
            npm_version: "12.2.3",
            node_version: || Some("12.18.4"),
            warn: None,
        }),
        ..Default::default()
    }
}

#[test]
fn strict_engine_and_non_strict_warning() {
    static WARNINGS: AtomicUsize = AtomicUsize::new(0);
    let tree = tree("dependencies", "engine-specifying-test-package", false);
    let mut opts = options(Flags::default());
    assert_eq!(tree.inert(opts).unwrap_err().code, "EBADENGINE");
    let policy = opts.dependency_engines.as_mut().unwrap();
    policy.strict = false;
    policy.warn = Some(|error| {
        assert_eq!(error.code, "EBADENGINE");
        WARNINGS.fetch_add(1, Ordering::Relaxed);
    });
    assert!(tree.inert(opts).unwrap().is_empty());
    assert_eq!(WARNINGS.load(Ordering::Relaxed), 1);
    let policy = opts.dependency_engines.as_mut().unwrap();
    policy.force = true;
    policy.strict = true;
    assert!(tree.inert(opts).unwrap().is_empty());
}

#[test]
fn platform_mismatch() {
    let tree = tree("dependencies", "platform-specifying-test-package", true);
    let opts = options(Flags::default());
    assert_eq!(tree.inert(opts).unwrap_err().code, "EBADPLATFORM");
}

#[test]
fn incompatible_optional_stays_in_ideal_tree() {
    for (pkg, platform) in [
        ("engine-specifying-test-package", false),
        ("platform-specifying-test-package", true),
    ] {
        let tree = tree("optionalDependencies", pkg, platform);
        let path = format!("node_modules/{pkg}");
        for force in [false, true] {
            let mut opts = options(Flags::default());
            opts.dependency_engines.as_mut().unwrap().force = force;
            assert!(tree.inert(opts).unwrap().contains(&path));
            assert_eq!(
                tree.inventory.get(&path).unwrap().version.as_deref(),
                Some("1.0.0")
            );
            assert_eq!(
                tree.lockfile().unwrap()["packages"][&path]["optional"],
                true
            );
        }
    }
}

#[test]
fn omit_skips_engine_checks() {
    for (field, pkg, omit) in [
        (
            "devDependencies",
            "strict-engine-dev",
            Flags {
                dev: true,
                ..Default::default()
            },
        ),
        (
            "optionalDependencies",
            "strict-engine-optional",
            Flags {
                optional: true,
                ..Default::default()
            },
        ),
        (
            "peerDependencies",
            "strict-engine-peer",
            Flags {
                peer: true,
                ..Default::default()
            },
        ),
    ] {
        let tree = tree(field, pkg, false);
        if !omit.optional {
            assert_eq!(
                tree.inert(options(Flags::default())).unwrap_err().code,
                "EBADENGINE"
            );
        }
        assert!(tree
            .inert(options(omit))
            .unwrap()
            .contains(&format!("node_modules/{pkg}")));
    }
}
