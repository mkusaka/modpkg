use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;

#[test]
fn errors_on_a_lockfile_version_newer_than_supported() {
    // workspaces/arborist/test/shrinkwrap.js
    let err = Shrinkwrap::from_json(
        json!({"name":"x","version":"1.0.0","lockfileVersion":5,"requires":true,"packages":{}}),
    )
    .unwrap_err();
    assert_eq!(err.code, "ELOCKFILEVERSION");
}

#[test]
fn alias_and_dev_flags_preserved_in_v3() {
    let root = json!({"name":"app","version":"1.0.0","devDependencies":{"alias":"npm:real@1"}});
    let tree=Arborist::build_ideal_tree(root.clone(),|_|Ok(json!({
        "name":"real","version":"1.0.0","license":{"type":"ISC"},"resolved":"https://registry.example/real",
        "_integrity":"sha512-fixture","devDependencies":{"ignore":"*"},"scripts":{"postinstall":"true"}
    }))).unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock,
        json!({"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
            "":root,"node_modules/alias":{"name":"real","version":"1.0.0","resolved":"https://registry.example/real",
            "integrity":"sha512-fixture","dev":true,"license":"ISC","hasInstallScript":true}
        }})
    );
    let reloaded =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock.clone()).unwrap(), None).unwrap();
    assert_eq!(reloaded.lockfile_v3().unwrap(), lock);
}

#[test]
fn refuses_patch_downgrade() {
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":4,"packages":{
        "":{"dependencies":{"a":"1"}},"node_modules/a":{"version":"1.0.0","patched":{"integrity":"sha512-fixture"}}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(tree.lockfile_v3().unwrap_err().code, "ELOCKFILEVERSION");
}

#[test]
fn legacy_requires_and_nested_dependencies_become_package_table() {
    let legacy = json!({"name":"root","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{"a":{"version":"1.0.0","requires":{"b":"2","c":"1"},"dependencies":{"b":{"version":"2.0.0"}}},
        "c":{"version":"1.0.0","optional":true}}
    });
    let root = json!({"name":"root","version":"1.0.0","dependencies":{"a":"1"}});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(legacy).unwrap(), Some(root)).unwrap();
    let lock = tree.lockfile().unwrap();
    assert_eq!(lock["lockfileVersion"], 3);
    assert!(lock.get("dependencies").is_none());
    assert_eq!(
        lock["packages"]["node_modules/a"]["dependencies"],
        json!({"b":"2"})
    );
    assert_eq!(
        lock["packages"]["node_modules/a"]["optionalDependencies"],
        json!({"c":"1"})
    );
    assert_eq!(
        lock["packages"]["node_modules/a/node_modules/b"]["version"],
        "2.0.0"
    );
}

#[test]
fn v2_is_superset_of_v1_and_v3() {
    let data = json!({"name":"app","lockfileVersion":2,"requires":true,"custom":{"persist":true},
        "packages":{"":{"name":"app","dependencies":{"a":"1"},"extra":5},"node_modules/a":{"version":"1.2.3","vendor":"abc","dependencies":{"b":"1"}},"node_modules/a/node_modules/b":{"version":"1.1.0"}}});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data.clone()).unwrap(), None).unwrap();
    let dual = tree.lockfile().unwrap();
    let modern = tree.lockfile_v3().unwrap();
    let legacy = tree.lockfile_with_version(Some(1)).unwrap();
    assert_eq!(legacy["lockfileVersion"], 1);
    assert_eq!(legacy["dependencies"], dual["dependencies"]);
    assert!(legacy.get("packages").is_none());
    assert_eq!(tree.lockfile_with_version(Some(3)).unwrap(), modern);
    assert!(tree.lockfile_with_version(Some(5)).is_err());
    assert_eq!(dual["lockfileVersion"], 2);
    assert_eq!(dual["packages"], modern["packages"]);
    assert_eq!(dual["packages"], data["packages"]);
    assert_eq!(dual["custom"], data["custom"]);
    assert!(modern.get("dependencies").is_none());
    assert_eq!(
        dual["dependencies"],
        json!({"a":{"version":"1.2.3","requires":{"b":"1"},"dependencies":{"b":{"version":"1.1.0"}}}})
    );
}

// npm/cli 7acc3775 shrinkwrap.js, "load the unindented file, and generate expected contents".
#[test]
fn nested_indentation_does_not_set_the_lockfile_indent() {
    let data = json!({"lockfileVersion":3,"packages":{"":{"name":"app"}}});
    let expected = Shrinkwrap::render(&data, b"{}").unwrap();
    for reference in [
        "{\n\"packages\": {\n    \"\": {}\n}\n}\n",
        "{\"packages\": {\n\t\"\": {}\n}}\n",
    ] {
        assert_eq!(
            Shrinkwrap::render(&data, reference.as_bytes()).unwrap(),
            expected
        );
    }
}

#[test]
fn render_preserves_bom_indentation_newlines_and_unchanged_bytes() {
    let reference = "\u{feff}{\r\n\t\"version\": \"1.0.0\",\r\n\t\"name\": \"app\"\r\n}";
    assert_eq!(
        Shrinkwrap::render(
            &json!({"name":"app","version":"1.0.0"}),
            reference.as_bytes()
        )
        .unwrap(),
        reference
    );
    let rendered=Shrinkwrap::render(&json!({"version":"1.0.1","name":"app","bin":{"app":"app.js"},"dev":true,"dependencies":{"other":"1"}}),reference.as_bytes()).unwrap();
    assert_eq!(
        rendered,
        "\u{feff}{\r\n\t\"name\": \"app\",\r\n\t\"version\": \"1.0.1\",\r\n\t\"dev\": true,\r\n\t\"dependencies\": {\r\n\t\t\"other\": \"1\"\r\n\t},\r\n\t\"bin\": {\r\n\t\t\"app\": \"app.js\"\r\n\t}\r\n}\r\n"
    );
}

#[test]
fn preserve_directory_name_on_unnamed_npm_project() {
    let original = json!({"name":"folder","lockfileVersion":3,"requires":true,"packages":{}});
    let tree = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(original.clone()).unwrap(),
        Some(json!({})),
    )
    .unwrap();
    assert_eq!(tree.lockfile().unwrap(), original);
    let root =
        json!({"name":"@example/my-cli","funding":"https://example.invalid","bin":"./index.js"});
    let tree = Arborist::build_ideal_tree(root, |_| panic!("no dependencies")).unwrap();
    let lock = tree.lockfile().unwrap();
    assert_eq!(
        lock["packages"][""]["funding"],
        json!({"url":"https://example.invalid"})
    );
    assert_eq!(lock["packages"][""]["bin"], json!({"my-cli":"index.js"}));
}

#[test]
fn empty_legacy_lock_has_no_dependency_table() {
    let data = json!({"name":"app","version":"1.0.0","lockfileVersion":1,"requires":true});
    let tree =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data.clone()).unwrap(), None).unwrap();
    assert_eq!(tree.lockfile_with_version(Some(1)).unwrap(), data);
}

// npm/cli uses json-stringify-nice for package locations and bin keys.
// Reduced from the Axios and jQuery lockfiles.
#[test]
fn english_order_for_package_names_and_bin_keys() {
    let lock = json!({"packages":{
        "node_modules/string-argv":{},
        "node_modules/string_decoder":{},
        "node_modules/requirejs":{"bin":{"r.js":"bin/r.js","r_js":"bin/r.js","R.js":"bin/r.js"}},
        "node_modules/ab":{},
        "node_modules/Aa":{}
    }});
    let rendered = Shrinkwrap::render(&lock, b"{}").unwrap();
    let result: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    let names: Vec<_> = result["packages"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        names,
        [
            "node_modules/Aa",
            "node_modules/ab",
            "node_modules/requirejs",
            "node_modules/string_decoder",
            "node_modules/string-argv"
        ]
    );
    let bins: Vec<_> = result["packages"]["node_modules/requirejs"]["bin"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(bins, ["r_js", "r.js", "R.js"]);
}

// Port of workspaces/arborist/test/shrinkwrap.js, "load a hidden lockfile".
#[test]
fn hidden_commit_discards_root_and_legacy_dependencies() {
    let lock=Shrinkwrap::from_json(json!({
        "name":"hidden-lockfile","lockfileVersion":2,"requires":true,
        "packages":{"":{"dependencies":{"abbrev":"^1.1.1"}},"node_modules/abbrev":{"version":"1.1.1"}},
        "dependencies":{"abbrev":{"version":"1.1.1"}}
    })).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let data = tree.hidden_lockfile().unwrap();
    assert_eq!(data["lockfileVersion"], 3);
    assert!(data["packages"].get("").is_none());
    assert!(data.get("dependencies").is_none());
    assert_eq!(data["packages"]["node_modules/abbrev"]["version"], "1.1.1");
}

// Port of "hidden lockfile understands symlinks". A dangling link with no
// lock entry is irrelevant. An existing target must match the cached tree.
#[cfg(unix)]
#[test]
fn hidden_lockfile_understands_symlinks() {
    use std::{
        fs,
        os::unix::fs::symlink,
        time::{Duration, SystemTime},
    };
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let modules = path.join("node_modules");
    let target = path.join("abbrev");
    let hidden = modules.join(".package-lock.json");
    fs::create_dir(&modules).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(
        path.join("package.json"),
        r#"{"dependencies":{"abbrev":"file:abbrev"}}"#,
    )
    .unwrap();
    fs::write(
        target.join("package.json"),
        r#"{"name":"abbrev","version":"1.1.1"}"#,
    )
    .unwrap();
    symlink("../abbrev", modules.join("abbrev")).unwrap();
    symlink("../missing", modules.join("missing")).unwrap();
    fs::write(
        &hidden,
        json!({"lockfileVersion":2,"requires":true,"packages":{
            "abbrev":{"version":"1.1.1"},
            "node_modules/abbrev":{"resolved":"abbrev","link":true}
        }})
        .to_string(),
    )
    .unwrap();
    let future = SystemTime::now() + Duration::from_secs(10);
    let stamp = || {
        fs::File::open(&hidden)
            .unwrap()
            .set_modified(future)
            .unwrap();
    };
    stamp();
    let arb = Arborist::new(path);
    let load = || Shrinkwrap::load_hidden(path, &arb.load_actual().unwrap());
    load().unwrap();
    // One dangling link is absent from the lock. An unrelated extra key
    // must still invalidate the cache even when the two counts coincide.
    let bytes = fs::read(&hidden).unwrap();
    let mut extra: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    extra["packages"]["node_modules/extra"] = json!({"version":"1.0.0"});
    fs::write(&hidden, extra.to_string()).unwrap();
    stamp();
    let err = load().unwrap_err();
    assert_eq!(err.message, "missing from node_modules: node_modules/extra");
    fs::write(&hidden, bytes).unwrap();
    stamp();
    fs::File::open(&target)
        .unwrap()
        .set_modified(future + Duration::from_secs(10))
        .unwrap();
    assert_eq!(load().unwrap_err().message, "out of date, updated: abbrev");
    fs::create_dir(path.join("missing")).unwrap();
    fs::write(
        path.join("missing/package.json"),
        r#"{"name":"missing","version":"1.2.3"}"#,
    )
    .unwrap();
    fs::File::open(&hidden)
        .unwrap()
        .set_modified(future + Duration::from_secs(20))
        .unwrap();
    assert_eq!(load().unwrap_err().code, "ESTALE");
}

// Same ordering as json-stringify-nice's localeCompare('en') on Node.
#[test]
fn unicode_workspace_location_order() {
    let mut packages = serde_json::Map::new();
    for name in [
        "étude",
        "étage",
        "Étude",
        "etch",
        "Æther",
        "zulu",
        "Öl",
        "東京",
        "α",
        "🙂",
        "éclair",
        "eclair",
        "Ångström",
    ] {
        packages.insert(format!("packages/{name}"), json!({"version":"1.0.0"}));
    }
    let rendered = Shrinkwrap::render(&json!({"packages":packages}), b"{}").unwrap();
    let result: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    let names: Vec<_> = result["packages"]
        .as_object()
        .unwrap()
        .keys()
        .map(|key| key.strip_prefix("packages/").unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "🙂",
            "Æther",
            "Ångström",
            "eclair",
            "éclair",
            "étage",
            "etch",
            "étude",
            "Étude",
            "Öl",
            "zulu",
            "α",
            "東京"
        ]
    );
}

#[test]
fn shrinkwrap_key_order() {
    let data = json!({"dependencies":{},"requires":true,"resolved":"source","version":"1.0.0","packages":{},"integrity":"sha512-example","name":"pkg","lockfileVersion":3});
    assert_eq!(
        Shrinkwrap::render(&data, b"{}").unwrap(),
        r#"{
  "name": "pkg",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "resolved": "source",
  "integrity": "sha512-example",
  "requires": true,
  "packages": {},
  "dependencies": {}
}
"#
    );
}

// Reduced from Azure/login. Only the header of this v3 lock has a version.
#[test]
fn preserve_header_version_without_inventing_manifest_version() {
    let lock=Shrinkwrap::from_json(json!({"name":"login","version":"3.0.0","lockfileVersion":3,"requires":true,"packages":{"":{"name":"login"}}})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock.clone(), None).unwrap();
    assert_eq!(tree.hidden_lockfile().unwrap()["version"], "3.0.0");
    assert!(tree.lockfile().unwrap()["packages"][""]
        .get("version")
        .is_none());
    let updated =
        Arborist::load_from_shrinkwrap(lock, Some(json!({"name":"login","version":"4.0.0"})))
            .unwrap();
    assert_eq!(updated.lockfile().unwrap()["version"], "4.0.0");
}

// npm/cli test/shrinkwrap.js, "save meta lockfile into node_modules directory".
#[test]
fn no_modules_created_for_empty_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"badsave","version":"1.0.0"});
    let lock = json!({"name":"badsave","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":pkg}});
    std::fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    std::fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let modules = root.join("node_modules");
    let arb = Arborist::new(root);
    for incremental in [false, true] {
        let install = || {
            if incremental {
                arb.reify_incremental(arb.frozen_tree().unwrap(), Default::default(), |_, _| {
                    panic!("unexpected extraction")
                })
                .unwrap();
            } else {
                arb.reify(|_, _| panic!("unexpected extraction")).unwrap();
            }
        };
        install();
        assert!(!modules.exists());
        std::fs::create_dir(&modules).unwrap();
        install();
        let hidden: serde_json::Value =
            serde_json::from_slice(&std::fs::read(modules.join(".package-lock.json")).unwrap())
                .unwrap();
        assert_eq!(
            hidden,
            json!({"name":"badsave","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{}})
        );
        std::fs::remove_dir_all(&modules).unwrap();
    }
}

#[test]
fn all_dev_omitted_on_clean_checkout_creates_no_modules() {
    use modpkg_arborist::{Flags, ReifyOptions};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"dev-only","devDependencies":{"dev":"1"}});
    let lock = json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/dev":{"version":"1.0.0","dev":true}}});
    std::fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    std::fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root);
    let opts = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    arb.reify_with_options(opts, |_, _| panic!("unexpected extraction"))
        .unwrap();
    assert!(!root.join("node_modules").exists());
}

// Adapt npm/cli workspaces/arborist/test/shrinkwrap.js to the Rust API,
// which takes an output version when serializing rather than when loading.
#[test]
fn lock_version_defaults_and_explicit_conversions() {
    for input in 1..=3 {
        let mut data = json!({"name":"app","version":"1.0.0","lockfileVersion":input});
        if input > 1 {
            data["packages"] = json!({"":{"name":"app","version":"1.0.0"}});
        }
        let tree =
            Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data).unwrap(), None).unwrap();
        assert_eq!(
            tree.lockfile().unwrap()["lockfileVersion"],
            if input == 2 { 2 } else { 3 }
        );
        for output in 1..=3 {
            let lock = tree.lockfile_with_version(Some(output)).unwrap();
            assert_eq!(lock["lockfileVersion"], output);
            assert_eq!(lock["packages"].is_object(), output != 1);
        }
    }
}

#[test]
fn ignore_shrinkwrap_beside_package_lock() {
    let temp = tempfile::tempdir().unwrap();
    for (file, name) in [
        ("npm-shrinkwrap.json", "from-shrinkwrap"),
        ("package-lock.json", "from-package-lock"),
    ] {
        std::fs::write(
            temp.path().join(file),
            json!({"name":name,"lockfileVersion":3,"packages":{"":{"name":name}}}).to_string(),
        )
        .unwrap();
    }
    let lock = Shrinkwrap::load(temp.path()).unwrap();
    assert_eq!(lock.packages[""]["name"], "from-package-lock");
}

#[test]
fn inherit_integrity_with_or_without_resolved() {
    let url = "https://registry.npmjs.org/foo/foo-1.2.3.tgz";
    for (installed, locked) in [(true, true), (false, true), (false, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("node_modules/foo");
        std::fs::create_dir_all(&dir).unwrap();
        let mut pkg = json!({"name":"foo","version":"1.2.3"});
        if installed {
            pkg["_resolved"] = url.into();
        }
        std::fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        std::fs::write(
            root.join("package.json"),
            r#"{"dependencies":{"foo":"1.2.3"}}"#,
        )
        .unwrap();
        let mut meta = json!({"version":"1.2.3","integrity":"sha512-happyhappyjoyjoy"});
        if locked {
            meta["resolved"] = url.into();
        }
        std::fs::write(
            root.join("package-lock.json"),
            json!({"lockfileVersion":3,"packages":{"":{},"node_modules/foo":meta}}).to_string(),
        )
        .unwrap();
        let tree = Arborist::new(root).load_actual().unwrap();
        let loaded = &tree.inventory.get("node_modules/foo").unwrap().package;
        assert_eq!(loaded["integrity"], meta["integrity"]);
        assert_eq!(loaded["resolved"], meta["resolved"]);
    }
}

#[test]
fn hidden_cache_age_and_inventory() {
    use std::fs;
    use std::time::{Duration, SystemTime};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    let dir = modules.join("abbrev");
    let hidden = modules.join(".package-lock.json");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"1.1.1"}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"abbrev","version":"1.1.1"}"#,
    )
    .unwrap();
    fs::write(
        &hidden,
        r#"{"lockfileVersion":3,"packages":{"node_modules/abbrev":{"version":"1.1.1"}}}"#,
    )
    .unwrap();
    let arb = Arborist::new(root);
    let read = |offset| {
        let now = SystemTime::now();
        let stamp = if offset {
            now + Duration::from_secs(60)
        } else {
            now - Duration::from_secs(60)
        };
        fs::OpenOptions::new()
            .write(true)
            .open(&hidden)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        Shrinkwrap::load_hidden(root, &arb.load_actual().unwrap())
    };
    assert!(read(true).is_ok());
    assert_eq!(read(false).unwrap_err().code, "ESTALE");
    fs::create_dir(modules.join("xyz")).unwrap();
    assert_eq!(read(true).unwrap_err().code, "ESTALE");
    fs::remove_dir_all(dir).unwrap();
    fs::remove_dir(modules.join("xyz")).unwrap();
    assert_eq!(read(true).unwrap_err().code, "ESTALE");
}

// test/shrinkwrap.js:175. Only the queried branches of install-types
// are needed. Keep the nested entry with no version exactly as recorded.
#[test]
fn legacy_lookup_from_disk_keeps_scoped_metadata() {
    let root = tempfile::tempdir().unwrap();
    let manifest = json!({
        "name": "a",
        "version": "1.2.3",
        "dependencies": {
            "abbrev": "^1.1.1",
            "full-git-url": "git+https://github.com/isaacs/abbrev-js.git",
            "ghshort": "github:isaacs/abbrev-js",
            "old": "npm:abbrev@^1.0.3",
            "pinned": "npm:abbrev@^1.1.1",
            "reg": "npm:abbrev@^1.1.1",
            "remote": "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
            "symlink": "file:./abbrev-link-target",
            "tarball": "file:abbrev-1.1.1.tgz",
            "bundler": "1.2.3"
        }
    });
    let input = json!({
        "name": "a",
        "version": "1.2.3",
        "lockfileVersion": 1,
        "requires": true,
        "dependencies": {
            "abbrev": {
                "version": "1.1.1",
                "resolved": "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
                "integrity": "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==",
                "dependencies": {
                    "@scope/name": {
                        "requires": {
                            "@otherscope/othername": "1.2.3",
                            "a-thing-which-is-not-here": "2.4.5"
                        },
                        "dependencies": {
                            "@otherscope/othername": {
                                "resolved": "fake resolved value",
                                "integrity": "the integrity is not valid, clearly"
                            }
                        }
                    }
                }
            },
            "old": {
                "version": "npm:abbrev@1.0.3"
            }
        }
    });
    std::fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
    std::fs::write(root.path().join("package-lock.json"), input.to_string()).unwrap();
    let lock = Shrinkwrap::load(root.path()).unwrap();
    assert_eq!(lock.packages[""], manifest);
    assert_eq!(
        lock.packages["node_modules/abbrev"],
        json!({
            "version": "1.1.1",
            "resolved": "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
            "integrity": "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==",
        })
    );
    let nested = "node_modules/abbrev/node_modules/@scope/name/node_modules/@otherscope/othername";
    assert_eq!(
        lock.packages[nested],
        json!({"resolved":"fake resolved value","integrity":"the integrity is not valid, clearly"})
    );
    for absent in [
        "package/not/found",
        "node_modules/old/node_modules/notfound",
    ] {
        assert!(!lock.packages.contains_key(absent));
    }
}

// npm leaves canonically equivalent keys in input order. Each object in
// an array still uses npm's scalar-before-object and preferred-key rules.
#[test]
fn render_orders_nested_arrays_without_mutating_the_input() {
    let raw = json!({
        "packages": {"": {"items": [
            {"z": 2, "dependencies": {"z": "2", "a": "1"}, "name": "app"},
            {"name": "app", "z": 2, "dependencies": {"a": "1", "z": "2"}},
            {"z": 1, "é": 2, "e\u{301}": 3},
            {"e\u{301}": 3, "é": 2, "z": 1},
            [], {}, null, true, -2, "line\n\t\""
        ]}},
        "lockfileVersion": 3
    });
    let original = serde_json::to_vec(&raw).unwrap();
    let ordered = json!({
        "lockfileVersion": 3,
        "packages": {"": {"items": [
            {"name": "app", "z": 2, "dependencies": {"a": "1", "z": "2"}},
            {"name": "app", "z": 2, "dependencies": {"a": "1", "z": "2"}},
            {"é": 2, "e\u{301}": 3, "z": 1},
            {"e\u{301}": 3, "é": 2, "z": 1},
            [], {}, null, true, -2, "line\n\t\""
        ]}}
    });
    let reference = "\u{feff}{\r\n\t\"lockfileVersion\": 3\r\n}\r\n";
    let rendered = Shrinkwrap::render(&raw, reference.as_bytes()).unwrap();
    let expected = format!("\u{feff}{ordered:#}\n")
        .replace("  ", "\t")
        .replace('\n', "\r\n");
    assert_eq!(rendered, expected);
    assert_eq!(serde_json::to_vec(&raw).unwrap(), original);
    assert_eq!(
        Shrinkwrap::render(&ordered, reference.as_bytes()).unwrap(),
        rendered
    );
}

#[test]
fn npm_enumerates_array_indices_before_preferred_and_scalar_keys() {
    let data = json!({
        "name": "pkg", "2": {}, "10": false, "0": 1, "01": "leading", "-0": 0,
        "dependencies": {
            "10": "ten", "2": "two", "1": "one", "01": "leading",
            "4294967295": "max", "4294967294": "last", "-1": "neg", "+1": "plus", "0": "zero"
        }
    });
    // npm 12.2.3 json-stringify-nice with Shrinkwrap.keyOrder.
    let expected = json!({
        "0": 1, "2": {}, "10": false, "name": "pkg", "-0": 0, "01": "leading",
        "dependencies": {
            "0": "zero", "1": "one", "2": "two", "10": "ten", "4294967294": "last",
            "-1": "neg", "+1": "plus", "01": "leading", "4294967295": "max"
        }
    });
    assert_eq!(
        Shrinkwrap::render(&data, b"{}").unwrap(),
        format!("{expected:#}\n")
    );
}

// npm/cli 7acc3775 lib/shrinkwrap.js #buildLegacyLockfile. npm 11.21.3
// install retains a loaded header after deleting the manifest version,
// without copying that version into the fresh root package entry.
#[test]
fn removed_version_keeps_the_header_independent_of_the_previous_root() {
    use modpkg_arborist::shrinkwrap::LockfileEditor;

    let tmp = tempfile::tempdir().unwrap();
    let data = json!({
        "name":"old","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":{"name":"old","version":"1.0.0"}}
    });
    std::fs::write(tmp.path().join("package-lock.json"), data.to_string()).unwrap();
    let editor = LockfileEditor::load(tmp.path()).unwrap();
    for version in [None, Some(""), Some("2.0.0")] {
        let mut root = json!({"name":"new"});
        if let Some(version) = version {
            root["version"] = version.into();
        }
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, Some(root)).unwrap();
        let live = version.filter(|v| !v.is_empty());
        for output in [
            tree.lockfile_v3().unwrap(),
            tree.hidden_lockfile().unwrap(),
            editor.commit_actual(&tree).unwrap(),
        ] {
            assert_eq!(output["name"], "new");
            assert_eq!(output["version"], live.unwrap_or("1.0.0"));
            if let Some(entry) = output["packages"].get("") {
                assert_eq!(entry["name"], "new");
                assert_eq!(entry["version"].as_str(), live);
            }
        }
    }
}
