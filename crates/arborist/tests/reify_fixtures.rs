//! npm/cli workspaces/arborist/test/arborist/reify.js. Reduced fixtures use
//! local manifests at the pacote boundary; no registry or scripts are needed.
use modpkg_arborist::{Arborist, Error, Flags, Node, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn project(root: Value, packages: Value) -> (tempfile::TempDir, Arborist) {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"requires":true,"packages":packages});
    lock["packages"][""] = root;
    for (loc, meta) in lock["packages"].as_object_mut().unwrap() {
        if !loc.is_empty() {
            meta["integrity"] = "sha512-fixture".into();
            meta["resolved"] = format!("https://registry.example/{loc}.tgz").into();
        }
    }
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    (dir, arb)
}

fn unpack(node: &Node, dest: &Path) -> Result<(), Error> {
    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
    Ok(())
}

#[test]
fn omit_reports_no_diff_on_second_run() {
    let (_dir, arb) = project(
        json!({
            "name":"@isaacs/testing-dev-optional-flags","version":"1.0.0",
            "devDependencies":{"abbrev":"^1.1.1","once":"^1.4.0"},
            "optionalDependencies":{"own-or":"^1.0.0","wrappy":"^1.0.2"}
        }),
        json!({
            "node_modules/abbrev":{"version":"1.1.1","dev":true},
            "node_modules/once":{"version":"1.4.0","dev":true,"dependencies":{"wrappy":"1"}},
            "node_modules/own-or":{"version":"1.0.0","optional":true},
            "node_modules/wrappy":{"version":"1.0.2","devOptional":true}
        }),
    );
    let once = arb.path.join("node_modules/once");
    for (dev, reuse) in [
        (true, false),
        (true, true),
        (false, false),
        (false, true),
        (true, false),
    ] {
        let options = ReifyOptions {
            omit: Flags {
                dev,
                ..Default::default()
            },
            ..Default::default()
        };
        let (installed, unchanged) = arb
            .reify_incremental(arb.frozen_tree().unwrap(), options, |node, dest| {
                assert!(!reuse, "unnecessary extraction for {}", node.location);
                unpack(node, dest)
            })
            .unwrap();
        assert_eq!(unchanged, reuse);
        assert_eq!(once.exists(), !dev);
        assert_eq!(installed.inventory.get("node_modules/once").is_some(), !dev);
        let hidden: Value = serde_json::from_slice(
            &fs::read(arb.path.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            hidden["packages"]["node_modules/wrappy"]["devOptional"],
            true
        );
        assert_eq!(hidden["packages"].get("node_modules/once").is_some(), !dev);
    }
}

#[test]
fn optional_development_dependency_stays_in_public_lock() {
    let (_dir, arb) = project(
        json!({"devDependencies":{"watcher":"1"}}),
        json!({
            "node_modules/watcher":{"version":"1.0.0","dev":true,"optionalDependencies":{"fsevents":"*"}},
            "node_modules/fsevents":{"version":"1.1.0","dev":true,"optional":true}
        }),
    );
    let options = ReifyOptions {
        omit: Flags {
            optional: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let installed = arb.reify_with_options(options, unpack).unwrap();
    assert!(installed.inventory.get("node_modules/fsevents").is_none());
    assert!(!arb.path.join("node_modules/fsevents").exists());
    let lock = arb.load_virtual().unwrap().lockfile_v3().unwrap();
    let entry = &lock["packages"]["node_modules/fsevents"];
    assert_eq!(entry["dev"], true);
    assert_eq!(entry["optional"], true);
}

#[test]
fn platform_specification() {
    for optional in [true, false] {
        let field = if optional {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        let (_dir, arb) = project(
            json!({"name":"platform-test","version":"1.0.0",(field):{"platform-specifying-test-package":"1.0.0"}}),
            json!({
                "node_modules/platform-specifying-test-package":{"version":"1.0.0","os":["not-your-os"],"cpu":["not-your-cpu"],"libc":["not-your-libc"],"optional":optional}
            }),
        );
        let result = arb.reify(|_, _| panic!("unsupported package must not be extracted"));
        if optional {
            assert_eq!(result.unwrap().inventory.iter().count(), 1);
            assert!(!arb
                .path
                .join("node_modules/platform-specifying-test-package")
                .exists());
        } else {
            assert_eq!(result.unwrap_err().code, "EBADPLATFORM");
        }
    }
}

#[test]
fn prod_dep_tgz_missing() {
    let (_dir, arb) = project(
        json!({"name":"@isaacs/testing-prod-dep-tgz-missing","dependencies":{"@isaacs/testing-missing-tgz":"*"}}),
        json!({
            "node_modules/@isaacs/testing-missing-tgz":{"version":"1.0.0"}
        }),
    );
    let failure = arb
        .reify(|_, _| Err(Error::new("E404", "missing tarball")))
        .unwrap_err();
    assert_eq!(failure.code, "E404");
    assert!(!arb
        .path
        .join("node_modules/@isaacs/testing-missing-tgz")
        .exists());
}

#[test]
fn omitted_package_replaced_with_regular_file_requires_cleanup() {
    let (_dir, arb) = project(
        json!({"dependencies":{"prod":"1"},"devDependencies":{"once":"1"}}),
        json!({
            "node_modules/once":{"version":"1.4.0","dev":true},
            "node_modules/prod":{"version":"1.0.0"}
        }),
    );
    let options = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    arb.reify_with_options(options, unpack).unwrap();
    let omitted = arb.path.join("node_modules/once");
    fs::write(&omitted, "not a package").unwrap();
    let (_, reused) = arb
        .reify_incremental(arb.frozen_tree().unwrap(), options, unpack)
        .unwrap();
    assert!(!reused);
    assert!(!omitted.exists());
}

#[test]
fn malformed_manifest_is_not_overwritten() {
    let (_dir, arb) = project(json!({"name":"malformed-json"}), json!({}));
    let content="{\n  \"name\": \"malformed-json\",\n  \"devDependencies\": {\n    \"abbrev\": \"^1.0.0\",\n  }\n}\n";
    let path = arb.path.join("package.json");
    fs::write(&path, content).unwrap();
    assert_eq!(
        arb.reify(|_, _| panic!("invalid input")).unwrap_err().code,
        "EJSONPARSE"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), content);
}

#[test]
fn root_bundler_installs_its_declared_archive() {
    let (_dir, arb) = project(
        json!({
            "name":"root","version":"1.2.3","dependencies":{"child":"file:child-1.2.3.tgz"},
            "bundleDependencies":["child"]
        }),
        json!({}),
    );
    fs::write(arb.path.join("child-1.2.3.tgz"), "fixture").unwrap();
    fs::write(
        arb.path.join("package-lock.json"),
        json!({
            "name":"root","version":"1.2.3","requires":true,"lockfileVersion":1,
            "dependencies":{"child":{"version":"file:child-1.2.3.tgz","integrity":"sha512-fixture"}}
        })
        .to_string(),
    )
    .unwrap();
    let tree = arb.reify(unpack).unwrap();
    let child = tree.inventory.get("node_modules/child").unwrap();
    assert!(!tree.is_archive_member(child));
    let manifest: Value = serde_json::from_slice(
        &fs::read(arb.path.join("node_modules/child/package.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["name"], "child");
    assert_eq!(manifest["version"], "1.2.3");
}

// npm/cli reify.js 428 and 455 use the same optional dependencies. When
// reached through a development dependency both leaves are also development
// dependencies. When installed directly, wrappy has a second path via once.
fn omissions(dev: bool, optional: bool, nested: bool) {
    use modpkg_arborist::EdgeType;
    const FLAGS: &str = "@isaacs/testing-dev-optional-flags";
    let optional_deps = json!({"own-or":"^1.0.0","wrappy":"^1.0.2"});
    let base = json!({
        "name":FLAGS, "version":"1.0.0",
        "dependencies":optional_deps, "optionalDependencies":optional_deps,
        "devDependencies":{"abbrev":"^1.1.1","once":"^1.4.0"}
    });
    let (root, packages, expected) = if nested {
        (
            json!({"name":"@isaacs/testing-dev-optional-flags-2","version":"1.0.0","devDependencies":{(FLAGS):"*"}}),
            json!({
                "node_modules/@isaacs/testing-dev-optional-flags":{"version":"1.0.0","dev":true,"optionalDependencies":optional_deps},
                "node_modules/own-or":{"version":"1.0.0","optional":true,"dev":true},
                "node_modules/wrappy":{"version":"1.0.2","optional":true,"dev":true}
            }),
            if dev { vec![] } else { vec![FLAGS] },
        )
    } else {
        (
            base,
            json!({
                "node_modules/abbrev":{"version":"1.1.1","dev":true},
                "node_modules/once":{"version":"1.4.0","dev":true,"dependencies":{"wrappy":"1"}},
                "node_modules/own-or":{"version":"1.0.0","optional":true},
                "node_modules/wrappy":{"version":"1.0.2","devOptional":true}
            }),
            match (dev, optional) {
                (true, true) => vec![],
                (true, false) => vec!["own-or", "wrappy"],
                (false, true) => vec!["abbrev", "once", "wrappy"],
                _ => unreachable!(),
            },
        )
    };
    let (_dir, arb) = project(root.clone(), packages.clone());
    let tree = arb
        .reify_with_options(
            ReifyOptions {
                omit: Flags {
                    dev,
                    optional,
                    ..Default::default()
                },
                ..Default::default()
            },
            unpack,
        )
        .unwrap();
    let actual = tree.inventory.get("").unwrap();
    assert_eq!(actual.name, root["name"]);
    assert_eq!(tree.inventory.iter().len(), expected.len() + 1);
    let hidden = fs::read(arb.path.join("node_modules/.package-lock.json"))
        .ok()
        .map(|data| serde_json::from_slice::<Value>(&data).unwrap());
    for (loc, meta) in packages.as_object().unwrap() {
        let name = loc.strip_prefix("node_modules/").unwrap();
        let present = expected.contains(&name);
        assert_eq!(arb.path.join(loc).join("package.json").exists(), present);
        assert_eq!(tree.inventory.get(loc).is_some(), present);
        if let Some(edge) = actual.edges_out.get(name) {
            assert_eq!(edge.to.as_deref(), present.then_some(loc.as_str()));
            assert_eq!(
                edge.kind,
                if matches!(name, "own-or" | "wrappy") {
                    EdgeType::Optional
                } else {
                    EdgeType::Dev
                }
            );
        }
        if present {
            let entry = &hidden.as_ref().unwrap()["packages"][loc];
            for field in ["version", "dev", "optional", "devOptional"] {
                assert_eq!(entry[field], meta[field], "{loc}: {field}");
            }
        }
    }
    if let Some(once) = tree.inventory.get("node_modules/once") {
        assert_eq!(
            once.edges_out["wrappy"].to.as_deref(),
            Some("node_modules/wrappy")
        );
        assert_eq!(
            tree.inventory
                .get("node_modules/wrappy")
                .unwrap()
                .edges_in
                .len(),
            2
        );
    }
    if let Some(flags) = tree
        .inventory
        .get("node_modules/@isaacs/testing-dev-optional-flags")
    {
        for name in ["own-or", "wrappy"] {
            assert!(flags.edges_out[name].optional());
            assert_eq!(flags.edges_out[name].to, None);
        }
    }
}

#[test]
fn omit_dev_flags() {
    omissions(true, false, false);
}
#[test]
fn omit_dev_and_optional_flags() {
    omissions(true, true, false);
}
#[test]
fn omit_optional_flags() {
    omissions(false, true, false);
}
#[test]
fn omit_dev_nested_flags() {
    omissions(true, false, true);
}
#[test]
fn omit_optional_nested_flags() {
    omissions(false, true, true);
}
