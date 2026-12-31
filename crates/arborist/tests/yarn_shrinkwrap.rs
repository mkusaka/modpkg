//! Yarn companion lock cases from npm/cli workspaces/arborist/test/shrinkwrap.js.
//! Compare v3 package tables and yarn.lock against the upstream snapshots.
use modpkg_arborist::{yarn_lock::YarnLock, Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, path::Path};

const INTEGRITY: &str = "sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==";
const REGISTRY: &str = include_str!("fixtures/yarn/registry.txt");

fn fixture() -> YarnLock {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("yarn.lock"),
        include_str!("fixtures/yarn/yarn-stuff.txt"),
    )
    .unwrap();
    Shrinkwrap::load_yarn(dir.path()).unwrap()
}

#[test]
fn load_yarn() {
    assert!(!fixture().is_empty());
}

#[test]
fn save_yarn() {
    let yarn = fixture();
    let dir = tempfile::tempdir().unwrap();
    Shrinkwrap::save_yarn(dir.path(), &yarn).unwrap();
    let reloaded = Shrinkwrap::load_yarn(dir.path()).unwrap();
    assert_eq!(yarn.to_string(), reloaded.to_string());
    assert_eq!(yarn.get("abbrev@^1.1.1"), reloaded.get("abbrev@^1.1.1"));
}

#[test]
fn ignore_parse_errors() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Shrinkwrap::load_yarn(dir.path()).is_none());
    fs::write(
        dir.path().join("yarn.lock"),
        "this is not a yarn lock file!",
    )
    .unwrap();
    assert!(Shrinkwrap::load_yarn(dir.path()).unwrap().is_empty());
}

#[test]
fn check_yarn_lock() {
    let yarn = YarnLock::parse(REGISTRY).unwrap();
    let url = "https://registry.npmjs.org/mkdirp/-/mkdirp-1.0.2.tgz";
    let other = "https://otherreg.registry.npm/othrreg/-/othrreg-1.0.2.tgz";
    for (raw, request, resolved) in [
        ("mkdirp@^1.0.2", "mkdirp@1.0.2", url),
        (
            "mcdork@^1.0.0",
            "mcdork@1.0.2",
            "https://registry.npmjs.org/mcdork/-/mcdork-1.0.2.tgz",
        ),
        (
            "otherreg@^1.0.0",
            "otherreg@https://otherreg.registry.npm/othrreg/-/othrreg-1.0.2.tgz",
            other,
        ),
        ("regalias@xyz", "regalias@npm:mkdirp@1.0.2", url),
    ] {
        let result = Shrinkwrap::check_yarn_lock(Some(&yarn), false, raw);
        assert_eq!(result.raw, request);
        assert_eq!(result.resolved.as_deref(), Some(resolved));
        assert_eq!(result.integrity.as_deref(), Some(INTEGRITY));
    }
    for (lock, npm, raw) in [
        (Some(&yarn), false, "notfound@^1.0.0"),
        (Some(&yarn), false, "brokenempty@^1.2.3"),
        (Some(&yarn), false, "mkdirp"),
        (Some(&yarn), true, "regalias@xyz"),
        (None, false, "regalias@xyz"),
    ] {
        let result = Shrinkwrap::check_yarn_lock(lock, npm, raw);
        assert_eq!(result.raw, raw);
        assert_eq!(result.resolved, None);
        assert_eq!(result.integrity, None);
    }
}

#[test]
fn version_hint_respects_npm_precedence_and_registry_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let pkg = json!({"name":"root","dependencies":{"mkdirp":"^1.0.2"}});
    fs::write(dir.path().join("yarn.lock"), REGISTRY).unwrap();
    let tree = arb
        .build_ideal_tree_at(pkg.clone(), None, &[], |edge| {
            assert_eq!(edge.spec, "1.0.2");
            Ok(json!({"name":"mkdirp","version":"1.0.2","integrity":INTEGRITY}))
        })
        .unwrap();
    assert_eq!(tree.root().unwrap().edges_out["mkdirp"].spec, "^1.0.2");
    let error = arb
        .build_ideal_tree_at(pkg.clone(), None, &[], |_| {
            Ok(json!({"name":"mkdirp","version":"1.0.2","integrity":"sha512-AAAA"}))
        })
        .unwrap_err();
    assert_eq!(error.code, "EINTEGRITY");
    fs::write(dir.path().join("package-lock.json"), "{}").unwrap();
    arb.build_ideal_tree_at(pkg, None, &[], |edge| {
        assert_eq!(edge.spec, "^1.0.2");
        Ok(json!({"name":"mkdirp","version":"1.0.4"}))
    })
    .unwrap();
}

fn write(root: &Path, path: &str, data: Value) {
    let dir = root.join(path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), data.to_string()).unwrap();
}

fn check_actual(source: &str, expected: &str, lock: Value, mismatch: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("yarn.lock"), source).unwrap();
    let packages = &lock["packages"];
    write(root, "", packages[""].clone());
    let location = "node_modules/mkdirp";
    if packages[location]["link"] == true {
        write(root, "mkdirp", json!({"name":"mkdirp","version":"1.0.2"}));
        fs::create_dir(root.join("node_modules")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../mkdirp", root.join(location)).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(root.join("mkdirp"), root.join(location)).unwrap();
    } else {
        let version = &packages[location]["version"];
        let mut pkg = json!({"name":"mkdirp","version":version});
        if mismatch || version == "1.0.4" {
            let version = version.as_str().unwrap();
            pkg["_resolved"] =
                format!("https://registry.npmjs.org/mkdirp/-/mkdirp-{version}.tgz").into();
        }
        if mismatch {
            pkg["_integrity"] = "um, nope, not even close buddy".into();
        }
        write(root, location, pkg);
    }
    let tree = Arborist::new(root).load_actual().unwrap();
    assert_eq!(tree.lockfile_v3().unwrap(), lock);
    assert_eq!(YarnLock::from_tree(&tree).to_string(), expected);
}

#[test]
fn version_mismatch() {
    let source = r#"
# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1

mkdirp@^1.0.2:
  version "1.0.2"
  resolved "https://registry.yarnpkg.com/mkdirp/-/mkdirp-1.0.2.tgz#5ccd93437619ca7050b538573fc918327eba98fb"
  integrity sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==
"#;
    let expected = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


mkdirp@^1.0.2:
  version "1.0.4"
"#;
    let lock = json!({
        "lockfileVersion": 3,
        "name": "root",
        "packages": {
            "": {
                "dependencies": {
                    "mkdirp": "^1.0.2"
                },
                "name": "root",
                "version": "1.0.0"
            },
            "node_modules/mkdirp": {
                "version": "1.0.4"
            }
        },
        "requires": true,
        "version": "1.0.0"
    });
    check_actual(source, expected, lock, false);
}

#[test]
fn integrity_mismatch() {
    let source = r#"
# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1

mkdirp@^1.0.2:
  version "1.0.2"
  resolved "https://registry.yarnpkg.com/mkdirp/-/mkdirp-1.0.2.tgz#5ccd93437619ca7050b538573fc918327eba98fb"
  integrity "sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA=="
"#;
    let expected = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


mkdirp@^1.0.2:
  version "1.0.2"
  resolved "https://registry.npmjs.org/mkdirp/-/mkdirp-1.0.2.tgz"
  integrity sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==
"#;
    let lock = json!({
        "lockfileVersion": 3,
        "name": "root",
        "packages": {
            "": {
                "dependencies": {
                    "mkdirp": "^1.0.2"
                },
                "name": "root",
                "version": "1.0.0"
            },
            "node_modules/mkdirp": {
                "integrity": "sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==",
                "resolved": "https://registry.npmjs.org/mkdirp/-/mkdirp-1.0.2.tgz",
                "version": "1.0.2"
            }
        },
        "requires": true,
        "version": "1.0.0"
    });
    check_actual(source, expected, lock, true);
}

#[test]
fn no_resolved() {
    let source = r#"
# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1

mkdirp@^1.0.2:
  version "1.0.2"
  integrity "sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA=="
"#;
    let expected = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


mkdirp@^1.0.2:
  version "1.0.2"
  integrity sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==
"#;
    let lock = json!({
        "lockfileVersion": 3,
        "name": "root",
        "packages": {
            "": {
                "dependencies": {
                    "mkdirp": "^1.0.2"
                },
                "name": "root",
                "version": "1.0.0"
            },
            "node_modules/mkdirp": {
                "integrity": "sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==",
                "version": "1.0.2"
            }
        },
        "requires": true,
        "version": "1.0.0"
    });
    check_actual(source, expected, lock, false);
}

#[test]
fn file_resolved() {
    let source = r#"
# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1

mkdirp@file:mkdirp:
  version "1.0.2"
  integrity "sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA=="
"#;
    let expected = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


"mkdirp@file:mkdirp":
  version "1.0.2"
  resolved "file:mkdirp"
  integrity sha512-N2REVrJ/X/jGPfit2d7zea2J1pf7EAR5chIUcfHffAZ7gmlam5U65sAm76+o4ntQbSRdTjYf7qZz3chuHlwXEA==
"#;
    let lock = json!({
        "lockfileVersion": 3,
        "name": "root",
        "packages": {
            "": {
                "dependencies": {
                    "mkdirp": "file:mkdirp"
                },
                "name": "root",
                "version": "1.0.0"
            },
            "mkdirp": {
                "version": "1.0.2"
            },
            "node_modules/mkdirp": {
                "link": true,
                "resolved": "mkdirp"
            }
        },
        "requires": true,
        "version": "1.0.0"
    });
    check_actual(source, expected, lock, false);
}

#[test]
fn no_integrity() {
    let source = r#"
# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1

mkdirp@^1.0.2:
  version "1.0.2"
  resolved "https://registry.yarnpkg.com/mkdirp/-/mkdirp-1.0.2.tgz#5ccd93437619ca7050b538573fc918327eba98fb"
"#;
    let expected = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


mkdirp@^1.0.2:
  version "1.0.2"
  resolved "https://registry.npmjs.org/mkdirp/-/mkdirp-1.0.2.tgz"
"#;
    let lock = json!({
        "lockfileVersion": 3,
        "name": "root",
        "packages": {
            "": {
                "dependencies": {
                    "mkdirp": "^1.0.2"
                },
                "name": "root",
                "version": "1.0.0"
            },
            "node_modules/mkdirp": {
                "resolved": "https://registry.npmjs.org/mkdirp/-/mkdirp-1.0.2.tgz",
                "version": "1.0.2"
            }
        },
        "requires": true,
        "version": "1.0.0"
    });
    check_actual(source, expected, lock, false);
}

#[test]
fn no_entries() {
    let source = r#"
# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1
"#;
    let expected = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


mkdirp@^1.0.2:
  version "1.0.4"
"#;
    let lock = json!({
        "lockfileVersion": 3,
        "name": "root",
        "packages": {
            "": {
                "dependencies": {
                    "mkdirp": "^1.0.2"
                },
                "name": "root",
                "version": "1.0.0"
            },
            "node_modules/mkdirp": {
                "version": "1.0.4"
            }
        },
        "requires": true,
        "version": "1.0.0"
    });
    check_actual(source, expected, lock, false);
}

#[test]
fn get_meta() {
    let mut yarn = YarnLock::parse(
        r#"foo@1.x, foo@1.2.x:
  version "1.2.3"
  integrity sha512-freebeerisworththeprice
  resolved "https://example.com/foo.tgz"
  optionalDependencies:
    bar "2.x"

foo@2.x:
  version "2.3.4"
  resolved "https://example.com/foo-2.tgz"

bar@2.x:
  version "2.3.4"
  resolved "file:bar-2.3.4.tgz"
"#,
    )
    .unwrap();
    let integrity = "sha512-integrity is allegiance to your truest self";
    let path = tempfile::tempdir().unwrap();
    let base = path.path().canonicalize().unwrap();
    let file = format!("file:{}", base.join("bar-2.3.4.tgz").display());
    yarn.get_mut("bar@2.x")
        .unwrap()
        .fields
        .insert("integrity".into(), integrity.into());
    let run = |lock: &YarnLock, foo_version: &str, data: Value| {
        let mut bar = json!({"version":"2.3.4"});
        bar.as_object_mut()
            .unwrap()
            .extend(data.as_object().unwrap().clone());
        let sw = Shrinkwrap::from_json(json!({
            "lockfileVersion":2,
            "packages":{
                "":{"name":"root","version":"4.5.6","dependencies":{"foo":"1.x"},
                    "devDependencies":{"bar":"2.x"}},
                "node_modules/foo":{"version":foo_version,"optionalDependencies":{"bar":"2.x"}},
                "node_modules/bar":bar
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(sw, None).unwrap();
        lock.decorate(&base, &mut tree);
        let foo_node = tree.inventory.get("node_modules/foo").unwrap();
        if foo_version == "1.2.3" {
            assert_eq!(
                foo_node.package["integrity"],
                "sha512-freebeerisworththeprice"
            );
            assert_eq!(foo_node.package["resolved"], "https://example.com/foo.tgz");
        } else {
            assert!(foo_node.package["integrity"].is_null());
            assert!(foo_node.package["resolved"].is_null());
        }
        tree.inventory
            .get("node_modules/bar")
            .unwrap()
            .package
            .clone()
    };
    for input in [
        json!({}),
        json!({"integrity":integrity}),
        json!({"resolved":file}),
    ] {
        let bar = run(&yarn, "1.2.3", input);
        assert_eq!(bar["integrity"], integrity);
        assert_eq!(bar["resolved"], file);
    }
    let bar = run(&yarn, "1.2.3", json!({"version":"2.4.5"}));
    assert!(bar["integrity"].is_null());
    assert!(bar["resolved"].is_null());
    let other = "sha512-a fundamental lack of commitment to ideals";
    let bar = run(&yarn, "1.2.3", json!({"integrity":other}));
    assert_eq!(bar["integrity"], other);
    assert!(bar["resolved"].is_null());
    let url = "https://x.com/b.tgz";
    let bar = run(&yarn, "1.2.3", json!({"resolved":url}));
    assert_eq!(bar["resolved"], url);
    assert!(bar["integrity"].is_null());
    let entry = yarn.get_mut("bar@2.x").unwrap();
    entry.fields.remove("resolved");
    entry.fields.remove("integrity");
    let bar = run(&yarn, "1.2.3", json!({"integrity":"new integrity"}));
    assert_eq!(bar["integrity"], "new integrity");
    assert!(bar["resolved"].is_null());
    let bar = run(&yarn, "2.3.4", json!({"resolved":"new resolved"}));
    assert_eq!(bar["resolved"], "new resolved");
    assert!(bar["integrity"].is_null());
}

// npm/cli@7acc3775 lib/shrinkwrap.js addEdge, verified with npm 11.21.3
// loadActual and forceActual. A public pin can be partial. A hidden cache
// hit bypasses the public and Yarn locks altogether.
#[test]
fn displayed_yarn_pins_complement_public_metadata_without_changing_install_inputs() {
    let url = "https://registry.npmjs.org/lib/-/lib-1.0.0.tgz";
    let other = "https://example.org/public.tgz";
    for (mode, expected) in [
        ("none", Some(url)),
        ("shrink", Some(url)),
        ("empty", Some(url)),
        ("matching", Some(url)),
        ("conflicting", None),
        ("resolved", Some(other)),
        ("invalid", Some(url)),
        ("version", None),
        ("range", None),
        ("hidden", Some(url)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let slot = "node_modules/lib";
        let child = root.join(slot);
        fs::create_dir_all(&child).unwrap();
        let project = json!({"name":"root","dependencies":{"lib":"^1"}});
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        let version = if mode == "range" { "2.0.0" } else { "1.0.0" };
        let pkg = json!({"name":"lib","version":version});
        fs::write(child.join("package.json"), pkg.to_string()).unwrap();
        let pin = if mode == "version" { "1.1.0" } else { version };
        let yarn = format!(
            r#""lib@^1":
  version "{pin}"
  resolved "https://registry.yarnpkg.com/lib/-/lib-1.0.0.tgz"
  integrity sha512-YWJj
"#
        );
        fs::write(root.join("yarn.lock"), yarn).unwrap();
        let mut meta = json!({"version":version});
        match mode {
            "matching" => meta["integrity"] = json!("sha512-YWJj"),
            "conflicting" => meta["integrity"] = json!("sha512-d3Jvbmc="),
            "resolved" => meta["resolved"] = json!(other),
            _ => {}
        }
        let mut lock = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":project,"node_modules/lib":meta
        }});
        match mode {
            "none" | "version" | "range" => {}
            "hidden" => {
                lock["packages"].as_object_mut().unwrap().shift_remove("");
                let path = root.join("node_modules/.package-lock.json");
                fs::write(&path, lock.to_string()).unwrap();
                let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
                fs::File::options()
                    .write(true)
                    .open(path)
                    .unwrap()
                    .set_modified(later)
                    .unwrap();
            }
            "invalid" => fs::write(root.join("package-lock.json"), "{").unwrap(),
            "shrink" => fs::write(root.join("npm-shrinkwrap.json"), lock.to_string()).unwrap(),
            _ => fs::write(root.join("package-lock.json"), lock.to_string()).unwrap(),
        }
        let arb = Arborist::new(root);
        let query = arb.load_actual_for_query().unwrap();
        let provider = query.inventory.get(slot).unwrap();
        assert_eq!(provider.package["resolved"].as_str(), expected, "{mode}");
        let manifest = provider.inspection_manifest(root, false).unwrap();
        assert!(manifest.get("integrity").is_none());
        assert!(manifest.get("resolved").is_none());
        let (ls, _) = arb.load_actual_with_cache_status().unwrap();
        let listed = &ls.inventory.get(slot).unwrap().package;
        let cached = if mode == "hidden" { None } else { expected };
        assert_eq!(listed["resolved"].as_str(), cached, "{mode}");
        if mode == "matching" || mode == "shrink" {
            let install = arb.load_actual().unwrap();
            let installed = &install.inventory.get(slot).unwrap().package;
            assert!(installed["resolved"].is_null());
        }
    }
}

// npm/cli@7acc3775 lib/shrinkwrap.js addEdge compares entry.resolved
// before translating a Yarn registry URL into an npm registry URL.
#[test]
fn yarn_digests_require_the_recorded_host_on_a_public_pin() {
    let npm = "https://registry.npmjs.org/lib/-/lib-1.0.0.tgz";
    let yarn = "https://registry.yarnpkg.com/lib/-/lib-1.0.0.tgz";
    for (spec, url, matches) in [
        ("^1", npm, false),
        ("^1", yarn, true),
        ("^1", "https://example.org/public.tgz", false),
        (yarn, yarn, true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let slot = "node_modules/lib";
        let child = root.join(slot);
        fs::create_dir_all(&child).unwrap();
        let project = json!({"name":"root","dependencies":{"lib":spec}});
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        let pkg = json!({"name":"lib","version":"1.0.0"});
        fs::write(child.join("package.json"), pkg.to_string()).unwrap();
        let lock = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":project,"node_modules/lib":{"version":"1.0.0","resolved":url}
        }});
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let entry = format!(
            r#""lib@{spec}":
  version "1.0.0"
  resolved "{yarn}"
  integrity sha512-YWJj
"#
        );
        fs::write(root.join("yarn.lock"), entry).unwrap();
        let (tree, _) = Arborist::new(root).load_actual_with_cache_status().unwrap();
        let installed = &tree.inventory.get(slot).unwrap().package;
        assert_eq!(installed["resolved"], url);
        assert_eq!(installed["integrity"] == "sha512-YWJj", matches, "{spec}");
    }
}

#[cfg(unix)]
#[test]
fn yarn_cannot_replace_the_resolution_of_a_local_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/lib";
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::create_dir(root.join("dir")).unwrap();
    std::os::unix::fs::symlink("../dir", root.join(slot)).unwrap();
    let project = json!({"name":"root","dependencies":{"lib":"file:dir"}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let pkg = json!({"name":"lib","version":"1.0.0"});
    fs::write(root.join("dir/package.json"), pkg.to_string()).unwrap();
    let entry = r#""lib@file:dir":
  version "1.0.0"
  resolved "https://registry.yarnpkg.com/lib/-/lib-1.0.0.tgz"
  integrity sha512-YWJj
"#;
    fs::write(root.join("yarn.lock"), entry).unwrap();
    let arb = Arborist::new(root);
    let (display, _) = arb.load_actual_with_cache_status().unwrap();
    for tree in [display, arb.load_actual_for_query().unwrap()] {
        assert!(tree.edge_valid(&tree.root().unwrap().edges_out["lib"]));
        let link = tree.inventory.get(slot).unwrap();
        assert_eq!(link.target.as_deref(), Some("dir"));
        assert!(link.package["integrity"].is_null());
        assert_ne!(
            link.package["resolved"],
            "https://registry.npmjs.org/lib/-/lib-1.0.0.tgz"
        );
    }
}
