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

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// #checkEngineAndPlatform, optional-set.js and diff.js diffNode.
fn shared_cycle(section: &str, broken_first: bool, platform: bool) -> Tree {
    let mut packages = json!({
        "": {
            "name":"root",
            (section):{"left":"*"},
            "optionalDependencies":{"broken":"*"}
        }
    });
    let mut names = ["left", "broken", "private", "shared", "tail"];
    if broken_first {
        names.reverse();
    }
    for name in names {
        let mut pkg = json!({
            "name":name, "version":"1.0.0", "integrity":"sha512-fixture",
            "resolved":format!("https://registry.example/{name}/-/{name}-1.0.0.tgz")
        });
        match name {
            "left" | "tail" => pkg["dependencies"] = json!({"shared":"*"}),
            "shared" => pkg["dependencies"] = json!({"tail":"*"}),
            "broken" => {
                pkg["dependencies"] = json!({"shared":"*","private":"*"});
                if platform {
                    pkg["os"] = json!(["unsupported-test-os"]);
                } else {
                    pkg["engines"] = json!({"node":"4.0.0"});
                }
            }
            _ => {}
        }
        packages[format!("node_modules/{name}")] = pkg;
    }
    let data = json!({"lockfileVersion":3,"packages":packages});
    let lock = modpkg_arborist::Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn optional_failure_and_omission_follow_separate_phases() {
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        for broken_first in [false, true] {
            for platform in [false, true] {
                let tree = shared_cycle(section, broken_first, platform);
                for mask in 0..8 {
                    let omit = Flags {
                        dev: mask & 1 != 0,
                        optional: mask & 2 != 0,
                        peer: mask & 4 != 0,
                        ..Default::default()
                    };
                    let inert = tree.inert(options(omit)).unwrap();
                    let mut expected = vec!["node_modules/broken", "node_modules/private"];
                    if section == "devDependencies" && omit.dev
                        || section == "peerDependencies" && omit.peer
                    {
                        expected.push("node_modules/left");
                    }
                    if section == "devDependencies" && omit.dev && omit.optional {
                        expected.extend(["node_modules/shared", "node_modules/tail"]);
                    }
                    let mut actual: Vec<_> = inert.iter().map(String::as_str).collect();
                    actual.sort_unstable();
                    expected.sort_unstable();
                    let case = (section, broken_first, platform, mask);
                    assert_eq!(actual, expected, "{case:?}");
                }
            }
        }
    }
}

#[test]
fn omitted_dev_consumer_still_protects_cycle_during_platform_check() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let tree = shared_cycle("devDependencies", false, true);
    let pkg = &tree.root().unwrap().package;
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock = tree.lockfile_v3().unwrap().to_string();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    let opts = options(Flags {
        dev: true,
        ..Default::default()
    });
    let installed = Arborist::new(root)
        .reify_tree(tree, opts, |node, path| {
            fs::write(path.join("package.json"), node.package.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    let hidden: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for name in ["left", "broken", "private", "shared", "tail"] {
        let loc = format!("node_modules/{name}");
        let kept = matches!(name, "shared" | "tail");
        assert_eq!(installed.inventory.get(&loc).is_some(), kept);
        assert_eq!(root.join(&loc).join("package.json").is_file(), kept);
        if kept {
            assert_eq!(hidden["packages"][&loc]["devOptional"], true);
        } else {
            assert!(hidden["packages"].get(&loc).is_none());
        }
    }
    let saved = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(saved, lock);
}

// npm/cli 7acc3775 test/arborist/build-ideal-tree.js "ignore mismatched
// engine for optional dependencies", extended to a local target whose
// outgoing link is private or shared with the root.
#[test]
fn optional_engine_failure_marks_both_link_and_target_inert() {
    use modpkg_arborist::Shrinkwrap;
    for shared in [false, true] {
        let mut packages = json!({
            "":{"name":"project","optionalDependencies":{"lib":"file:lib"}},
            "lib":{
                "name":"lib","version":"1.0.0","engines":{"node":"4.0.0"},
                "dependencies":{"leaf":"file:../leaf"}
            },
            "leaf":{"name":"leaf","version":"1.0.0"},
            "node_modules/lib":{"link":true,"resolved":"lib"},
            "node_modules/leaf":{"link":true,"resolved":"leaf"}
        });
        if shared {
            packages[""]["dependencies"] = json!({"leaf":"file:leaf"});
        }
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for force in [false, true] {
            let mut opts = options(Flags::default());
            opts.dependency_engines.as_mut().unwrap().force = force;
            let inert = tree.inert(opts).unwrap();
            assert!(inert.contains("lib"));
            assert!(inert.contains("node_modules/lib"));
            assert_eq!(inert.contains("node_modules/leaf"), !shared);
            assert!(!inert.contains("leaf"));
            assert_eq!(inert.len(), if shared { 2 } else { 3 });
        }
    }
}

// npm/cli 7acc3775 test/shrinkwrap.js "skip inert nodes in commit".
// Public lock generation precedes omit processing and reification.
#[test]
fn versionless_optional_failure_excludes_link_and_target_before_omit() {
    use modpkg_arborist::Shrinkwrap;
    for condition in [
        json!({"os":["unsupported-test-os"]}),
        json!({"engines":{"node":"4.0.0"}}),
        json!({}),
    ] {
        for versioned in [false, true] {
            let mut lib = condition.clone();
            lib["name"] = json!("lib");
            lib["dependencies"] = json!({"leaf":"file:../leaf"});
            if versioned {
                lib["version"] = json!("1.0.0");
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{
                    "":{
                        "name":"project","dependencies":{"leaf":"file:leaf"},
                        "optionalDependencies":{"lib":"file:lib"}
                    },
                    "lib":lib,
                    "node_modules/lib":{"link":true,"resolved":"lib"},
                    "leaf":{"name":"leaf","version":"1.0.0"},
                    "node_modules/leaf":{"link":true,"resolved":"leaf"}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            for optional in [false, true] {
                let omit = Flags {
                    optional,
                    ..Flags::default()
                };
                let failed = tree.versionless_optional_failures(options(omit)).unwrap();
                if versioned || condition == json!({}) {
                    assert!(failed.is_empty());
                } else {
                    assert_eq!(failed.len(), 2);
                    assert!(failed.contains("lib"));
                    assert!(failed.contains("node_modules/lib"));
                }
            }
        }
    }
}

// npm/cli 7acc3775 lib/arborist/build-ideal-tree.js #checkEngineAndPlatform
// and test/arborist/build-ideal-tree.js omit cases, with a local target.
#[test]
fn engine_checks_run_on_local_targets_even_when_the_link_is_omitted() {
    use modpkg_arborist::Shrinkwrap;
    static WARNINGS: AtomicUsize = AtomicUsize::new(0);
    for field in ["devDependencies", "peerDependencies"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"project",(field):{"lib":"file:lib"}},
                "lib":{"name":"lib","version":"1.0.0","engines":{"node":"<0.0.1"}},
                "node_modules/lib":{"link":true,"resolved":"lib"}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for omit in [false, true] {
            let mut opts = options(Flags {
                dev: omit && field == "devDependencies",
                peer: omit && field == "peerDependencies",
                ..Default::default()
            });
            assert_eq!(tree.inert(opts).unwrap_err().code, "EBADENGINE");
            let policy = opts.dependency_engines.as_mut().unwrap();
            policy.strict = false;
            policy.warn = Some(|err| {
                assert_eq!(err.code, "EBADENGINE");
                WARNINGS.fetch_add(1, Ordering::Relaxed);
            });
            let inert = tree.inert(opts).unwrap();
            assert_eq!(inert.contains("node_modules/lib"), omit);
            assert!(!inert.contains("lib"));
            let expected = if omit { 1 } else { 2 };
            assert_eq!(WARNINGS.swap(0, Ordering::Relaxed), expected);
            opts.dependency_engines.as_mut().unwrap().force = true;
            assert_eq!(tree.inert(opts).unwrap(), inert);
            assert_eq!(WARNINGS.load(Ordering::Relaxed), 0);
        }
    }
}

// npm/cli 7acc3775 lib/arborist/build-ideal-tree.js #checkEngineAndPlatform
// passes force into checkEngine before deciding whether to warn or fail.
#[test]
fn force_skips_only_the_node_version_in_strict_engine_checks() {
    for (engine, required) in [("node", false), ("npm", true)] {
        for optional in [false, true] {
            let field = if optional {
                "optionalDependencies"
            } else {
                "dependencies"
            };
            let project = json!({"name":"project",(field):{"pkg":"1"}});
            let tree = Arborist::build_ideal_tree(project, |edge| {
                Ok(json!({
                    "name":edge.name,"version":"1.0.0","engines":{(engine):"<0.0.1"}
                }))
            })
            .unwrap();
            for force in [false, true] {
                let mut opts = options(Flags::default());
                opts.dependency_engines.as_mut().unwrap().force = force;
                let result = tree.inert(opts);
                if optional {
                    assert!(result.unwrap().contains("node_modules/pkg"));
                } else if required || !force {
                    assert_eq!(result.unwrap_err().code, "EBADENGINE");
                } else {
                    assert!(result.unwrap().is_empty());
                }
            }
        }
    }
}
