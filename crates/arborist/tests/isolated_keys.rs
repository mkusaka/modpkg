//! Store keys and links compared with npm 12.2.3 createIsolatedTree().
use modpkg_arborist::{Arborist, Flags, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn load(packages: Value) -> Tree {
    let lock =
        Shrinkwrap::from_json(json!({"lockfileVersion":3,"requires":true,"packages":packages}))
            .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn reg(name: &str, deps: Value) -> Value {
    json!({"name":name,"version":"1.0.0","dependencies":deps,"resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")})
}

#[test]
fn cycles_aliases_local_and_workspace_proxies() {
    let tree = load(json!({
        "":{"name":"proj","version":"1.0.0","dependencies":{"a":"1","alias":"npm:c@1","foo":"file:foo"},"workspaces":["ws/*"]},
        "node_modules/a":reg("a",json!({"b":"1","ws":"1"})),
        "node_modules/b":reg("b",json!({"a":"1"})),
        "node_modules/alias":reg("c",json!({})),
        "node_modules/ws":{"link":true,"resolved":"ws/ws"},
        "ws/ws":{"name":"ws","version":"1.0.0","dependencies":{"b":"1"}},
        "node_modules/foo":{"link":true,"resolved":"foo"},
        "foo":{"name":"foo","version":"1.0.0","dependencies":{"b":"1"}}
    }));
    let original = tree.lockfile_v3().unwrap();
    let plan = tree
        .isolated_tree(Flags::default(), &Default::default())
        .unwrap();
    let a = "node_modules/.store/a@1.0.0-BlI2bZIWFGDxZ2FMRX0QCQ/node_modules";
    let b = "node_modules/.store/b@1.0.0-GZABvhTSutpIHlZ3T5t_mA/node_modules";
    let c = "node_modules/.store/c@1.0.0-8YFyQTIB5XxLu5yMMKWeig/node_modules";
    assert_eq!(plan.packages.len(), 3);
    assert_eq!(plan.links.len(), 8);
    assert_eq!(plan.links["node_modules/a"], format!("{a}/a"));
    assert_eq!(plan.links["node_modules/alias"], format!("{c}/c"));
    assert_eq!(plan.links["node_modules/foo"], "foo");
    assert_eq!(plan.links[&format!("{a}/ws")], "ws/ws");
    assert_eq!(plan.links[&format!("{b}/a")], format!("{a}/a"));
    for parent in [a, "foo/node_modules", "ws/ws/node_modules"] {
        assert_eq!(plan.links[&format!("{parent}/b")], format!("{b}/b"));
    }
    assert!(!plan.links.contains_key("node_modules/ws"));
    assert_eq!(plan.packages[&format!("{c}/c")], "node_modules/alias");
    assert_eq!(tree.lockfile_v3().unwrap(), original);
}

#[test]
fn patch_integrity_scoped_paths_and_duplicate_aliases() {
    let mut pkg = json!({"name":"@scope/x","version":"1.2.3","resolved":"https://registry.npmjs.org/@scope/x/-/x-1.2.3.tgz"});
    for expected in ["AE-aA78xztAWlRNwGogzuw", "tvq-rS_KdHtKvMinyP7azg+patch"] {
        let tree = load(json!({
            "":{"dependencies":{"alias":"npm:@scope/x@1","@scope/x":"1"}},
            "node_modules/alias":pkg,
            "node_modules/@scope/x":pkg,
        }));
        let plan = tree
            .isolated_tree(Flags::default(), &Default::default())
            .unwrap();
        assert_eq!(plan.packages.len(), 1);
        for loc in ["node_modules/alias", "node_modules/@scope/x"] {
            assert_eq!(
                plan.links[loc],
                format!("node_modules/.store/@scope/x@1.2.3-{expected}/node_modules/@scope/x")
            );
        }
        pkg["patched"] = json!({"integrity":"sha512-example","path":"example.patch"});
    }
}

#[test]
fn implicit_workspace_links_and_shared_dev_dependency_are_omitted() {
    let tree = load(json!({
        "":{"workspaces":["ws/*"],"devDependencies":{"ws":"*","lib":"1"}},
        "node_modules/ws":{"link":true,"resolved":"ws/ws"},
        "ws/ws":{"name":"ws","version":"1.0.0","dependencies":{"lib":"1"}},
        "node_modules/lib":reg("lib",json!({})),
    }));
    let plan = tree
        .isolated_tree(
            Flags {
                dev: true,
                ..Default::default()
            },
            &Default::default(),
        )
        .unwrap();
    assert_eq!(plan.packages.len(), 1);
    assert_eq!(plan.links.len(), 1);
    assert!(plan.links.contains_key("ws/ws/node_modules/lib"));
}

#[test]
fn reject_unsafe_manifest_and_version_paths() {
    for (name, version) in [
        ("../x", "1.0.0"),
        ("foo", "../../bar"),
        ("@scope/../x", "1"),
        ("safe", "a\\b"),
    ] {
        let tree = load(
            json!({"":{"dependencies":{"foo":"*"}},"node_modules/foo":{"name":name,"version":version}}),
        );
        assert_eq!(
            tree.isolated_tree(Flags::default(), &Default::default())
                .unwrap_err()
                .code,
            "EINVALIDLOCATION"
        );
    }
}

#[test]
fn missing_resolution_hashes_as_null() {
    let tree = load(
        json!({"":{"dependencies":{"missing":"1"}},"node_modules/missing":{"version":"1.0.0"}}),
    );
    let plan = tree
        .isolated_tree(Flags::default(), &Default::default())
        .unwrap();
    assert_eq!(
        plan.links["node_modules/missing"],
        "node_modules/.store/missing@1.0.0-fJvrq6q28lDRO62Oeb1nLg/node_modules/missing"
    );
}

// isolated-mode.js:1401. A shared descendant belongs to whichever dependency
// reaches it first, even though the completed branch records are sorted.
#[test]
fn manifest_and_lock_order_match_npm_traversal() {
    let base = "http://127.0.0.1:36533";
    for (deps, key) in [
        (
            json!({"foo":"2.0.0","cat":"2.0.0"}),
            "_t6OYynYgfi_8fQ7iE6u0Q",
        ),
        (
            json!({"cat":"2.0.0","foo":"2.0.0"}),
            "i4hK1MiTa3_QMG_Wj7wS1g",
        ),
    ] {
        let tree = load(json!({
            "":{"dependencies":{"bar":"*"}},
            "node_modules/bar":{"version":"1.0.0","resolved":format!("{base}/bar/1.0.0.tar"),"dependencies":deps},
            "node_modules/bar/node_modules/foo":{"version":"2.0.0","resolved":format!("{base}/foo/2.0.0.tar"),"peerDependencies":{"cat":"*"}},
            "node_modules/bar/node_modules/cat":{"version":"2.0.0","resolved":format!("{base}/cat/2.0.0.tar")}
        }));
        let plan = tree
            .isolated_tree(Default::default(), &Default::default())
            .unwrap();
        assert_eq!(
            plan.links["node_modules/bar"],
            format!("node_modules/.store/bar@1.0.0-{key}/node_modules/bar")
        );
    }
}

#[test]
fn project_bundle_and_registry_consumer_get_separate_copies() {
    let tree = load(json!({
        "":{"dependencies":{"which":"1","isexe":"^1"},"bundleDependencies":["isexe"]},
        "node_modules/which":reg("which",json!({"isexe":"^1"})),
        "node_modules/isexe":reg("isexe",json!({}))
    }));
    let plan = tree
        .isolated_tree(Default::default(), &Default::default())
        .unwrap();
    assert_eq!(plan.packages.len(), 3);
    assert_eq!(plan.packages["node_modules/isexe"], "node_modules/isexe");
    assert!(!plan.links.contains_key("node_modules/isexe"));
    assert_eq!(
        plan.packages
            .values()
            .filter(|&v| v == "node_modules/isexe")
            .count(),
        2
    );
}

#[test]
fn meta_only_peer_resolves_existing_provider() {
    let tree = load(json!({
        "":{"dependencies":{"dep":"1","provider":"1"}},
        "node_modules/dep":{"version":"1.0.0","peerDependenciesMeta":{"provider":{"optional":true},"absent":{"optional":true}}},
        "node_modules/provider":reg("provider",json!({}))
    }));
    let plan = tree
        .isolated_tree(Default::default(), &Default::default())
        .unwrap();
    let folder = plan.links["node_modules/dep"].strip_suffix("/dep").unwrap();
    assert_eq!(
        plan.links[&format!("{folder}/provider")],
        plan.links["node_modules/provider"]
    );
    assert!(!plan.links.contains_key(&format!("{folder}/absent")));
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/isolated-reifier.js
// #assignCommonProperties resolves truthy optional peers without an edge.
#[test]
fn metadata_only_peer_uses_the_same_truthiness_as_an_explicit_peer() {
    for (flag, linked) in [
        (json!(true), true),
        (json!("false"), true),
        (json!(1), true),
        (json!([]), true),
        (json!({}), true),
        (json!(null), false),
        (json!(false), false),
        (json!(0), false),
        (json!(""), false),
    ] {
        let tree = load(json!({
            "": {"dependencies":{"dep":"1","provider":"1"}},
            "node_modules/dep": {
                "version":"1.0.0",
                "peerDependenciesMeta":{"provider":{"optional":flag},"absent":{"optional":true}}
            },
            "node_modules/provider": reg("provider",json!({}))
        }));
        let plan = tree
            .isolated_tree(Default::default(), &Default::default())
            .unwrap();
        let folder = plan.links["node_modules/dep"].strip_suffix("/dep").unwrap();
        let provider = &plan.links["node_modules/provider"];
        let actual = plan.links.get(&format!("{folder}/provider"));
        assert_eq!(actual, linked.then_some(provider), "{flag}");
        assert!(!plan.links.contains_key(&format!("{folder}/absent")));
    }
}

#[test]
fn archive_children_follow_the_store_parent_without_own_store_key() {
    let tree = load(json!({
        "":{"name":"foo","version":"1.2.3","dependencies":{"which":"1.0.0"}},
        "node_modules/which":{"version":"1.0.0","resolved":"http://127.0.0.1:36533/which/1.0.0.tar","dependencies":{"isexe":"^1.0.0"},"bundleDependencies":["isexe"]},
        "node_modules/which/node_modules/isexe":{"version":"1.0.0","inBundle":true},
    }));
    let plan = tree
        .isolated_tree(Default::default(), &Default::default())
        .unwrap();
    let parent = "node_modules/.store/which@1.0.0-A6ymcpq4-vhQWBbsgafGsw/node_modules/which";
    assert_eq!(plan.links.len(), 1);
    assert_eq!(plan.packages.len(), 1);
    assert_eq!(plan.links["node_modules/which"], parent);
}

// npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties and
// #processDeps. Only required local edges get a workspace consumer link.
#[test]
fn optional_workspace_providers_do_not_create_consumer_links() {
    for (declarations, required, peer) in [
        (json!({"dependencies":{"kit":"*"}}), true, false),
        (json!({"peerDependencies":{"kit":"*"}}), true, true),
        (json!({"optionalDependencies":{"kit":"*"}}), false, false),
        (
            json!({
                "peerDependencies":{"kit":"*"},
                "peerDependenciesMeta":{"kit":{"optional":true}}
            }),
            false,
            true,
        ),
    ] {
        let mut app = json!({"name":"app","version":"1.0.0"});
        app.as_object_mut()
            .unwrap()
            .extend(declarations.as_object().unwrap().clone());
        let tree = load(json!({
            "":{"name":"root","version":"1.0.0","workspaces":["ws/*"]},
            "node_modules/app":{"link":true,"resolved":"ws/app"},
            "node_modules/kit":{"link":true,"resolved":"ws/kit"},
            "ws/app":app,
            "ws/kit":{"name":"kit","version":"1.0.0"}
        }));
        for mask in 0..8 {
            let omit = Flags {
                dev: mask & 1 != 0,
                optional: mask & 2 != 0,
                peer: mask & 4 != 0,
                ..Default::default()
            };
            let plan = tree.isolated_tree(omit, &Default::default()).unwrap();
            assert_eq!(plan.workspaces.len(), 2);
            assert!(plan.packages.is_empty());
            let link = plan.links.get("ws/app/node_modules/kit");
            assert_eq!(
                link.map(String::as_str),
                (required && !(peer && omit.peer)).then_some("ws/kit"),
                "{declarations} mask={mask}"
            );
        }
    }
}

// The same workspace is reachable as an optional external proxy directly
// and a required local proxy via another dependency. npm hashes both.
#[test]
fn optional_and_required_workspace_paths_have_distinct_proxy_identities() {
    let mut consumer = reg("consumer", json!({"via":"1"}));
    consumer["optionalDependencies"] = json!({"kit":"*"});
    let tree = load(json!({
        "":{"name":"proj","version":"1.0.0","dependencies":{"consumer":"1"},"workspaces":["ws/*"]},
        "node_modules/consumer":consumer,
        "node_modules/via":reg("via", json!({"kit":"*"})),
        "node_modules/kit":{"link":true,"resolved":"ws/kit"},
        "ws/kit":{"name":"kit","version":"1.0.0"}
    }));
    let plan = tree
        .isolated_tree(Flags::default(), &Default::default())
        .unwrap();
    let consumer = "node_modules/.store/consumer@1.0.0-YzcKQpgmu-Ksn0CDMdv9oA/node_modules";
    let via = "node_modules/.store/via@1.0.0-4ti-sV9sOglLQ1jR-ZHBSg/node_modules";
    assert_eq!(
        plan.links["node_modules/consumer"],
        format!("{consumer}/consumer")
    );
    assert_eq!(plan.links[&format!("{consumer}/via")], format!("{via}/via"));
    assert_eq!(plan.links[&format!("{via}/kit")], "ws/kit");
    assert!(!plan.links.contains_key(&format!("{consumer}/kit")));
}

// npm/cli 7acc3775 isolated-reifier.js builds proxies before filtering the
// store. Omission removes via, but its edge to kit still affects consumer.
#[test]
fn omitted_transitive_workspace_cycle_preserves_the_consumer_key() {
    for (optional_peer, key) in [
        (false, "5UGBCe34oMSo79mhzq8VwA"),
        (true, "gfq9Gbp8TWpczje17_yoIQ"),
    ] {
        let mut consumer = reg("consumer", json!({}));
        consumer["optionalDependencies"] = json!({"via":"1"});
        let mut via = reg("via", json!({}));
        via["peerDependencies"] = json!({"kit":"*"});
        if optional_peer {
            via["peerDependenciesMeta"] = json!({"kit":{"optional":true}});
        }
        let tree = load(json!({
            "":{"name":"proj","version":"1.0.0","dependencies":{"consumer":"1"},"workspaces":["ws/*"]},
            "node_modules/consumer":consumer,
            "node_modules/via":via,
            "node_modules/kit":{"link":true,"resolved":"ws/kit"},
            "ws/kit":{"name":"kit","version":"1.0.0","dependencies":{"consumer":"1"}}
        }));
        let folder = format!("node_modules/.store/consumer@1.0.0-{key}/node_modules");
        let target = format!("{folder}/consumer");
        let full = tree
            .isolated_tree(Flags::default(), &Default::default())
            .unwrap();
        assert_eq!(full.links["node_modules/consumer"], target);
        assert!(full.links.contains_key(&format!("{folder}/via")));
        let omit = Flags {
            optional: true,
            ..Default::default()
        };
        let inert = ["node_modules/via".to_owned()].into_iter().collect();
        for excluded in [Default::default(), inert] {
            let plan = tree.isolated_tree(omit, &excluded).unwrap();
            assert_eq!(plan.packages.len(), 1);
            assert_eq!(plan.packages[&target], "node_modules/consumer");
            assert_eq!(plan.links.len(), 2);
            assert_eq!(plan.links["node_modules/consumer"], target);
            assert_eq!(plan.links["ws/kit/node_modules/consumer"], target);
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties uses
// edgeNames before filtering undeclared workspace links at the root.
#[test]
fn legacy_peer_replay_respects_omitted_root_workspace_links() {
    use modpkg_arborist::{InstallStrategy, ReifyOptions};
    use std::fs;

    for optional in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut project = json!({
            "name":"proj","version":"1.0.0","workspaces":["ws/*"],
            "dependencies":{"app":"*"},"peerDependencies":{"kit":"*"}
        });
        let mut app = json!({"version":"1.0.0","peerDependencies":{"kit":"*"}});
        if optional {
            let meta = json!({"kit":{"optional":true}});
            project["peerDependenciesMeta"] = meta.clone();
            app["peerDependenciesMeta"] = meta;
        }
        let lock = json!({
            "name":"proj","version":"1.0.0","lockfileVersion":3,"requires":true,
            "packages":{
                "":project,
                "node_modules/app":{"link":true,"resolved":"ws/app"},
                "node_modules/kit":{"link":true,"resolved":"ws/kit"},
                "ws/app":app,
                "ws/kit":{"version":"1.0.0"}
            }
        });
        let public = serde_json::to_vec(&lock).unwrap();
        let path = root.join("package-lock.json");
        fs::write(&path, &public).unwrap();
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        for name in ["app", "kit"] {
            let dir = root.join("ws").join(name);
            fs::create_dir_all(&dir).unwrap();
            let mut manifest = lock["packages"][format!("ws/{name}")].clone();
            manifest["name"] = name.into();
            fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        }

        let kit = root.join("ws/kit").canonicalize().unwrap();
        let cases = [(true, true), (true, false), (false, false), (false, true)];
        for (legacy, omitted) in cases {
            let options = ReifyOptions {
                ignore_scripts: true,
                omit: Flags {
                    peer: omitted,
                    optional: omitted,
                    ..Default::default()
                },
                ..Default::default()
            };
            Arborist::new(root)
                .with_install_strategy(InstallStrategy::Linked)
                .with_legacy_peer_deps(legacy)
                .reify_with_options(options, |_, _| panic!("unexpected extraction"))
                .unwrap();
            assert_eq!(fs::read(&path).unwrap(), public);
            let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
            let hidden: Value = serde_json::from_slice(&bytes).unwrap();
            for (slot, wanted) in [
                ("node_modules/kit", !omitted),
                ("ws/app/node_modules/kit", legacy || (!optional && !omitted)),
            ] {
                let link = root.join(slot);
                let entry = hidden["packages"].get(slot);
                if wanted {
                    assert!(link.is_symlink(), "{slot} legacy={legacy}");
                    assert_eq!(link.canonicalize().unwrap(), kit);
                    assert_eq!(entry.unwrap(), &json!({"resolved":"ws/kit","link":true}));
                } else {
                    let kind = link.symlink_metadata().unwrap_err().kind();
                    assert_eq!(kind, std::io::ErrorKind::NotFound);
                    assert!(entry.is_none());
                }
            }
        }
        // ci clears the previous member link while retaining the module directory.
        assert!(root.join("ws/app/node_modules").is_dir());
    }
}

// npm/cli 7acc3775 isolated-reifier.js createIsolatedTree and #processDeps.
// Optional file: edges do not create private workspace links. A root link
// comes from the declaration under the package name, not an alias.
#[test]
fn optional_file_directory_links_use_the_declared_root_name() {
    for member in [false, true] {
        for alias in ["alias", "kit"] {
            for optional in [false, true] {
                let mut packages = json!({
                    "":{"name":"proj","version":"1.0.0","workspaces":["ws/*"]},
                    "node_modules/app":{"link":true,"resolved":"ws/app"},
                    "ws/app":{"name":"app","version":"1.0.0"},
                    "local":{"name":"kit","version":"1.0.0"}
                });
                let (owner, request, slot) = if member {
                    ("ws/app", "file:../../local", "ws/app/node_modules/kit")
                } else {
                    ("", "file:local", "node_modules/kit")
                };
                let field = if optional {
                    "optionalDependencies"
                } else {
                    "dependencies"
                };
                packages[owner][field][alias] = request.into();
                let link = format!("node_modules/{alias}");
                packages[link] = json!({"link":true,"resolved":"local"});
                let tree = load(packages);
                for omit_optional in [false, true] {
                    let omit = Flags {
                        optional: omit_optional,
                        ..Default::default()
                    };
                    let plan = tree.isolated_tree(omit, &Default::default()).unwrap();
                    assert!(plan.packages.is_empty());
                    if optional && (member || alias != "kit" || omit_optional) {
                        assert!(plan.links.is_empty());
                    } else {
                        assert_eq!(plan.links.len(), 1);
                        assert_eq!(plan.links[slot], "local");
                    }
                }
            }
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js retains local fsChildren in the
// hidden lock even when the optional workspace edge creates no link.
#[test]
fn optional_local_metadata_survives_linked_replay() {
    use modpkg_arborist::{InstallStrategy, ReifyOptions};
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({
        "name":"proj","version":"1.0.0","workspaces":["ws/*"],"dependencies":{"app":"*"}
    });
    let mut app = json!({"version":"1.0.0","optionalDependencies":{"kit":"file:../../local"}});
    let kit = json!({"name":"kit","version":"1.0.0"});
    let lock = json!({
        "name":"proj","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":project,
            "node_modules/app":{"link":true,"resolved":"ws/app"},
            "node_modules/kit":{"link":true,"resolved":"local"},
            "ws/app":app,
            "local":{"name":"kit","version":"1.0.0","optional":true}
        }
    });
    let public = serde_json::to_vec(&lock).unwrap();
    let path = root.join("package-lock.json");
    fs::write(&path, &public).unwrap();
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    app["name"] = "app".into();
    for (dir, manifest) in [("ws/app", &app), ("local", &kit)] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("package.json"), manifest.to_string()).unwrap();
    }
    for optional in [false, true] {
        let options = ReifyOptions {
            ignore_scripts: true,
            omit: Flags {
                optional,
                ..Default::default()
            },
            ..Default::default()
        };
        Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .reify_with_options(options, |_, _| panic!("unexpected extraction"))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), public);
        let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(hidden["packages"]["local"], kit);
        assert!(root.join("node_modules/app").is_symlink());
        for slot in ["node_modules/kit", "ws/app/node_modules/kit"] {
            let kind = root.join(slot).symlink_metadata().unwrap_err().kind();
            assert_eq!(kind, std::io::ErrorKind::NotFound);
            assert!(hidden["packages"].get(slot).is_none());
        }
    }
}

// npm/cli 7acc3775 createIsolatedTree and #saveLinkedHiddenLockfile.
// Logical aliases keep the package name. The hidden lock uses the physical
// target's name only when it differs from the folder, even for omitted dev.
#[test]
fn linked_local_aliases_serialize_physical_targets_without_dev_flags() {
    use modpkg_arborist::{InstallStrategy, ReifyOptions};
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut packages = json!({
        "":{"name":"proj","version":"1.0.0","workspaces":["ws/*"],"dependencies":{"app":"*"}},
        "node_modules/app":{"link":true,"resolved":"ws/app"},
        "ws/app":{"version":"1.0.0"}
    });
    let cases = [
        ("", "tool", "tool", false),
        ("", "test-kit", "test-source", true),
        ("ws/app", "lib", "lib-source", false),
        ("ws/app", "helper", "helper", true),
    ];
    for (owner, name, folder, dev) in cases {
        let alias = format!("alias-{name}");
        let base = if owner.is_empty() { "" } else { "../../" };
        let section = if dev {
            "devDependencies"
        } else {
            "dependencies"
        };
        packages[owner][section][&alias] = format!("file:{base}{folder}").into();
        let link = format!("node_modules/{alias}");
        packages[link] = json!({"resolved":folder,"link":true});
        let manifest = json!({"name":name,"version":"1.0.0"});
        let dir = root.join(folder);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        packages[folder] = manifest;
        if dev {
            packages[folder]["dev"] = true.into();
        }
    }
    let mut member = packages["ws/app"].clone();
    member["name"] = "app".into();
    fs::create_dir_all(root.join("ws/app")).unwrap();
    fs::write(root.join("ws/app/package.json"), member.to_string()).unwrap();
    fs::write(root.join("package.json"), packages[""].to_string()).unwrap();
    let lock = json!({
        "name":"proj","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":packages
    });
    let public = serde_json::to_vec(&lock).unwrap();
    let path = root.join("package-lock.json");
    fs::write(&path, &public).unwrap();
    for dev in [false, true] {
        let options = ReifyOptions {
            ignore_scripts: true,
            omit: Flags {
                dev,
                ..Default::default()
            },
            ..Default::default()
        };
        Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .reify_with_options(options, |_, _| panic!("unexpected extraction"))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), public);
        let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&bytes).unwrap();
        let entries = &hidden["packages"];
        for (owner, name, folder, dev_only) in cases {
            let mut expected = json!({"version":"1.0.0"});
            if name != folder {
                expected["name"] = name.into();
            }
            assert_eq!(entries[folder], expected, "{folder} omit_dev={dev}");
            let slot = format!("{owner}/node_modules/{name}");
            let slot = slot.trim_start_matches('/');
            assert!(entries.get(format!("node_modules/alias-{name}")).is_none());
            if dev && dev_only {
                assert!(entries.get(slot).is_none());
                assert!(!root.join(slot).is_symlink());
            } else {
                assert_eq!(entries[slot], json!({"resolved":folder,"link":true}));
                assert!(root.join(slot).is_symlink());
            }
        }
    }
}

// npm/cli 7acc3775 createIsolatedTree gives the local owner its own
// workspace proxy even though it is not listed in project.workspaces.
#[test]
fn linked_local_owner_uses_physical_metadata_for_its_aliased_child() {
    use modpkg_arborist::{InstallStrategy, ReifyOptions};
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let packages = json!({
        "":{"name":"proj","version":"1.0.0","workspaces":["ws/*"],"dependencies":{"app":"*"}},
        "node_modules/app":{"resolved":"ws/app","link":true},
        "ws/app":{"version":"1.0.0","dependencies":{"kit":"file:../../kit"}},
        "node_modules/kit":{"resolved":"kit","link":true},
        "kit":{"version":"1.0.0","dependencies":{"alias-child":"file:../child"}},
        "node_modules/alias-child":{"resolved":"child","link":true},
        "child":{"name":"child","version":"1.0.0"}
    });
    for (loc, name) in [
        ("", "proj"),
        ("ws/app", "app"),
        ("kit", "kit"),
        ("child", "child"),
    ] {
        let mut manifest = packages[loc].clone();
        manifest["name"] = name.into();
        let dir = root.join(loc);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let lock = json!({
        "name":"proj","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":packages
    });
    let path = root.join("package-lock.json");
    let public = serde_json::to_vec(&lock).unwrap();
    fs::write(&path, &public).unwrap();
    for omit in [false, true] {
        let options = ReifyOptions {
            ignore_scripts: true,
            omit: Flags {
                dev: omit,
                optional: omit,
                ..Default::default()
            },
            ..Default::default()
        };
        Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .reify_with_options(options, |_, _| panic!("unexpected extraction"))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), public);
        let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&bytes).unwrap();
        let entries = &hidden["packages"];
        assert_eq!(entries["child"], json!({"version":"1.0.0"}));
        assert_eq!(entries["kit"], packages["kit"]);
        let slot = "kit/node_modules/child";
        assert_eq!(entries[slot], json!({"resolved":"child","link":true}));
        assert!(root.join(slot).is_symlink());
        assert!(entries.get("node_modules/alias-child").is_none());
    }
}

// npm/cli 7acc3775 makeIdealGraph creates fsChildren before edge omission.
// An optional alias under a dev-only directory never becomes a physical link,
// but its target stays in the hidden lock even when the owner is omitted.
#[test]
fn linked_omitted_local_owner_keeps_nested_optional_target_metadata() {
    for prefix in ["file:", ""] {
        check_omitted_local_owner(prefix);
    }
}

fn check_omitted_local_owner(prefix: &str) {
    use modpkg_arborist::{InstallStrategy, ReifyOptions};
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let packages = json!({
        "":{"name":"proj","version":"1.0.0","workspaces":["ws/*"],"dependencies":{"app":"*"}},
        "node_modules/app":{"resolved":"ws/app","link":true},
        "ws/app":{"version":"1.0.0","bundleDependencies":["unused"],
                  "devDependencies":{"kit":format!("{prefix}../../kit")}},
        "node_modules/kit":{"resolved":"kit","link":true},
        "kit":{"version":"1.0.0","dev":true,
               "optionalDependencies":{"alias-addon":format!("{prefix}../addon")}},
        "node_modules/alias-addon":{"resolved":"addon","link":true},
        "addon":{"name":"addon","version":"1.0.0","dev":true,"optional":true,
                 "bundleDependencies":["foo"]}
    });
    for (loc, name) in [
        ("", "proj"),
        ("ws/app", "app"),
        ("kit", "kit"),
        ("addon", "addon"),
    ] {
        let mut manifest = packages[loc].clone();
        let fields = manifest.as_object_mut().unwrap();
        fields.remove("dev");
        fields.remove("optional");
        manifest["name"] = name.into();
        let dir = root.join(loc);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let lock = json!({
        "name":"proj","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":packages
    });
    let path = root.join("package-lock.json");
    let public = serde_json::to_vec(&lock).unwrap();
    fs::write(&path, &public).unwrap();
    for (dev, optional) in [(false, false), (true, false), (false, true), (true, true)] {
        let options = ReifyOptions {
            ignore_scripts: true,
            omit: Flags {
                dev,
                optional,
                ..Default::default()
            },
            ..Default::default()
        };
        Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .reify_with_options(options, |_, _| panic!("unexpected extraction"))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), public);
        let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&bytes).unwrap();
        let entries = &hidden["packages"];
        assert!(entries["ws/app"].get("bundleDependencies").is_none());
        assert_eq!(entries["addon"], json!({"version":"1.0.0"}));
        assert_eq!(entries["kit"]["version"], "1.0.0");
        assert!(entries["kit"].get("dev").is_none());
        let slot = "ws/app/node_modules/kit";
        assert_eq!(entries.get(slot).is_some(), !dev);
        assert_eq!(root.join(slot).is_symlink(), !dev);
        for alias in ["node_modules/alias-addon", "kit/node_modules/addon"] {
            assert!(entries.get(alias).is_none());
            assert!(!root.join(alias).is_symlink());
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties builds
// resolvedNames from each dependency's target. An alias already supplies
// the local dep, so the root's registry dep cannot claim the same slot.
#[test]
fn metadata_only_peers_respect_a_local_alias_target_name() {
    for kind in ["dependencies", "optionalDependencies"] {
        let tree = load(json!({
            "":{"workspaces":["ws/*"],"dependencies":{"dep":"1","extra":"1"}},
            "node_modules/app":{"link":true,"resolved":"ws/app"},
            "ws/app":{
                "name":"app","version":"1.0.0",(kind):{"alias":"file:../../lib/dep"},
                "peerDependenciesMeta":{"dep":{"optional":true},"extra":{"optional":true}}
            },
            "node_modules/alias":{"link":true,"resolved":"lib/dep"},
            "lib/dep":{"name":"dep","version":"2.0.0"},
            "node_modules/dep":reg("dep",json!({})),
            "node_modules/extra":reg("extra",json!({}))
        }));
        let plan = tree
            .isolated_tree(Flags::default(), &Default::default())
            .unwrap();
        let slot = "ws/app/node_modules/dep";
        let linked = plan.links.get(slot).map(String::as_str);
        assert_eq!(linked, (kind == "dependencies").then_some("lib/dep"));
        assert_eq!(
            plan.links["ws/app/node_modules/extra"],
            plan.links["node_modules/extra"]
        );
        assert!(!plan.links.contains_key("ws/app/node_modules/alias"));
        assert_ne!(plan.links["node_modules/dep"], "lib/dep");
    }
}

// npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties uses
// for-in for metadata-only peers. Array indices resolve by canonical name.
#[test]
fn metadata_only_array_peers_resolve_canonical_provider_names() {
    let tree = load(json!({
        "":{"dependencies":{"dep":"1","0":"1","1":"1","00":"1"}},
        "node_modules/dep":{
            "version":"1.0.0","peerDependenciesMeta":[{"optional":true},{"optional":false}]
        },
        "node_modules/0":reg("0",json!({})),
        "node_modules/1":reg("1",json!({})),
        "node_modules/00":reg("00",json!({}))
    }));
    let plan = tree
        .isolated_tree(Flags::default(), &Default::default())
        .unwrap();
    let folder = plan.links["node_modules/dep"].strip_suffix("/dep").unwrap();
    // Captured from npm 11.21.3 createIsolatedTree().
    assert_eq!(
        folder,
        "node_modules/.store/dep@1.0.0-wJD7X_zmfKZ7cfFgsVjchA/node_modules"
    );
    assert_eq!(
        plan.links[&format!("{folder}/0")],
        plan.links["node_modules/0"]
    );
    for name in ["1", "00"] {
        assert!(!plan.links.contains_key(&format!("{folder}/{name}")));
    }
}

// npm/cli 7acc3775 isolated-reifier.js getKey walks each proxy only
// once. Shared must be visited through 2 even when 10 appears first.
#[test]
fn metadata_only_peer_order_is_numeric_for_shared_store_dependencies() {
    let project = |first: &str, second: &str| {
        let tree = load(json!({
            "":{"dependencies":{"dep":"1","2":"1","10":"1"}},
            "node_modules/dep":{
                "version":"1.0.0",
                "peerDependenciesMeta":{(first):{"optional":true},(second):{"optional":true}}
            },
            "node_modules/2":reg("2",json!({"shared":"1"})),
            "node_modules/10":reg("10",json!({"shared":"1"})),
            "node_modules/shared":reg("shared",json!({}))
        }));
        tree.isolated_tree(Flags::default(), &Default::default())
            .unwrap()
    };
    let plan = project("2", "10");
    assert_eq!(plan.links, project("10", "2").links);
    let folder = plan.links["node_modules/dep"].strip_suffix("/dep").unwrap();
    // Captured from npm 11.21.3 createIsolatedTree().
    assert_eq!(
        folder,
        "node_modules/.store/dep@1.0.0-qW_lqrG_D1LdZJpB79jdMw/node_modules"
    );
    for name in ["2", "10"] {
        assert!(plan.links.contains_key(&format!("{folder}/{name}")));
    }
}

// npm/cli 7acc3775 load-virtual.js #loadNode, lib/node.js and
// isolated-reifier.js getKey. A path spelling cannot split the store
// for either the archive itself or a consumer that visits it.
#[test]
fn linked_store_keys_use_normalized_virtual_resolutions() {
    let base = std::path::absolute("project").unwrap();
    let project = |meta: Value| {
        let mut dep = meta;
        dep["version"] = json!("1.0.0");
        let tree = load(json!({
            "":{"dependencies":{"a":"1"}},
            "node_modules/a":reg("a",json!({"b":"1"})),
            "node_modules/b":dep
        }));
        let before = tree.lockfile_v3().unwrap();
        let plan = tree
            .isolated_tree_at(&base, Flags::default(), &Default::default())
            .unwrap();
        assert_eq!(tree.lockfile_v3().unwrap(), before);
        (plan.links, plan.packages)
    };
    let expected = project(json!({"resolved":"file:b.tgz"}));
    for raw in ["file:./b.tgz", "file:archives/../b.tgz", "./b.tgz"] {
        assert_eq!(project(json!({"resolved":raw})), expected, "{raw}");
    }
    let ssh = "git+ssh://git@github.com/a/b.git";
    let hosted = project(json!({"resolved":ssh}));
    assert_eq!(project(json!({"resolved":"github:a/b"})), hosted);
    assert_eq!(
        hosted.0["node_modules/a"],
        "node_modules/.store/a@1.0.0-hEpfCMR4fA8l83pUoeWa3A/node_modules/a"
    );
    let tar = "https://registry.npmjs.org/b/-/b-1.0.0.tgz";
    assert_eq!(
        project(json!({"_resolved":tar})),
        project(json!({"resolved":tar}))
    );
    assert_eq!(
        project(json!({"_resolved":"file:b.tgz","_where":"elsewhere"})),
        project(json!({}))
    );
}

// npm 11.21.3 isolated-reifier.js makeIdealGraph enumerates declared
// workspace names through Object.assign, including numeric array keys.
#[test]
fn numeric_workspace_links_follow_declared_keys_and_omit_flags() {
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let tree = load(json!({
            "":{"name":"root","workspaces":["ws/*"],(field):["1"]},
            "node_modules/0":{"link":true,"resolved":"ws/zero"},
            "ws/zero":{"name":"0","version":"1.0.0"},
            "node_modules/00":{"link":true,"resolved":"ws/other"},
            "ws/other":{"name":"00","version":"1.0.0"}
        }));
        for omitted in [false, true] {
            let omit = Flags {
                dev: omitted,
                optional: omitted,
                peer: omitted,
                ..Default::default()
            };
            let plan = tree.isolated_tree(omit, &Default::default()).unwrap();
            let linked = !omitted || field == "dependencies";
            assert_eq!(
                plan.links.get("node_modules/0").map(String::as_str),
                linked.then_some("ws/zero"),
                "{field}, omitted={omitted}"
            );
            assert!(!plan.links.contains_key("node_modules/00"));
        }
    }
}

// npm 11.21.3 createIsolatedTree, #assignCommonProperties. An alias
// pointing at a workspace does not declare its canonical name at root.
// A normal workspace consumer can still use its own link to that name.
#[test]
fn a_root_file_alias_does_not_restore_an_omitted_workspace() {
    for field in [
        None,
        Some("dependencies"),
        Some("devDependencies"),
        Some("optionalDependencies"),
        Some("peerDependencies"),
    ] {
        let mut root = json!({
            "workspaces":["members/*"],"dependencies":{"alias":"file:members/kit"}
        });
        if let Some(field) = field {
            root[field]["kit"] = json!("*");
        }
        let tree = load(json!({
            "":root,
            "node_modules/app":{"link":true,"resolved":"members/app"},
            "members/app":{"name":"app","version":"1.0.0","dependencies":{"kit":"*"}},
            "node_modules/kit":{"link":true,"resolved":"members/kit"},
            "node_modules/alias":{"link":true,"resolved":"members/kit"},
            "members/kit":{"name":"kit","version":"1.0.0"}
        }));
        for omitted in [false, true] {
            let omit = Flags {
                dev: omitted,
                optional: omitted,
                peer: omitted,
                ..Default::default()
            };
            let plan = tree.isolated_tree(omit, &Default::default()).unwrap();
            let declared = field.is_some_and(|kind| !omitted || kind == "dependencies");
            assert_eq!(
                plan.links.get("node_modules/kit").map(String::as_str),
                declared.then_some("members/kit"),
                "{field:?}, omitted={omitted}"
            );
            assert!(!plan.links.contains_key("node_modules/alias"));
            assert_eq!(plan.links["members/app/node_modules/kit"], "members/kit");
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js #processEdges vs getKey.
// npm 11.21.3 createIsolatedTree visits the local branch first for
// links, while the external branch owns the shared leaf in the key.
#[test]
fn linked_diff_visits_workspaces_before_external_and_optional_deps() {
    for deps in [json!({"right":"1","w":"1"}), json!({"w":"1","right":"1"})] {
        let mut entry = reg("entry", deps);
        entry["optionalDependencies"] = json!({"opt":"1"});
        let tree = load(json!({
            "":{
                "name":"r","version":"1.0.0",
                "dependencies":{"entry":"1"},"workspaces":["packages/*"]
            },
            "node_modules/entry":entry,
            "node_modules/opt":reg("opt",json!({})),
            "node_modules/right":reg("right",json!({"left":"1"})),
            "node_modules/w":{"link":true,"resolved":"packages/w"},
            "packages/w":{"name":"w","version":"1.0.0","dependencies":{"left":"1"}},
            "node_modules/left":reg("left",json!({}))
        }));
        let plan = tree
            .isolated_tree(Flags::default(), &Default::default())
            .unwrap();
        let entry = "node_modules/.store/entry@1.0.0-ameZ3baQqNb_vanThIxUIw/node_modules";
        let right = "node_modules/.store/right@1.0.0-QVXsv1P0RNAwqUl6_-v3Rg/node_modules";
        let order: Vec<_> = plan
            .ordered_links()
            .into_iter()
            .map(|(link, _)| link.to_owned())
            .collect();
        assert_eq!(
            order,
            [
                "packages/w/node_modules/left".to_owned(),
                format!("{entry}/w"),
                format!("{right}/left"),
                format!("{entry}/right"),
                format!("{entry}/opt"),
                "node_modules/entry".to_owned(),
            ]
        );
    }
}

// npm 11.21.3 isolated-reifier.js makeIdealGraph uses a stack. A
// later alias visits the shared store slot before an intervening sibling.
#[test]
fn linked_diff_ranks_a_shared_slot_by_its_first_stack_visit() {
    for deps in [
        json!({"alias":"npm:real@1","other":"1","real":"1"}),
        json!({"real":"1","other":"1","alias":"npm:real@1"}),
    ] {
        let real = reg("real", json!({"leaf":"1"}));
        let tree = load(json!({
            "":{"name":"r","version":"1.0.0","dependencies":deps},
            "node_modules/other":reg("other",json!({})),
            "node_modules/alias":real,
            "node_modules/real":real,
            "node_modules/leaf":reg("leaf",json!({}))
        }));
        let (plan, _) = tree
            .isolated_diff(
                std::path::Path::new(""),
                Default::default(),
                &Default::default(),
                false,
            )
            .unwrap();
        let order: Vec<_> = plan
            .packages
            .keys()
            .map(|path| path.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(order, ["real", "leaf", "other"]);
        assert_eq!(
            plan.links["node_modules/real"],
            plan.links["node_modules/alias"]
        );
    }
}

// npm 11.21.3 makeIdealGraph seeds the stack from fsChildren, including
// ordinary file links. The last child contributes store packages first.
#[test]
fn linked_diff_interleaves_local_and_workspace_targets_in_lock_order() {
    for local_first in [true, false] {
        let mut packages = json!({
            "":{
                "name":"r","version":"1.0.0","workspaces":["packages/*"],
                "dependencies":{"local":"file:local","entry":"1"}
            }
        });
        let local = json!({"name":"local","version":"1.0.0","dependencies":{"right":"1"}});
        let ws = json!({"name":"w","version":"1.0.0","dependencies":{"left":"1"}});
        if local_first {
            packages["local"] = local;
            packages["packages/w"] = ws;
        } else {
            packages["packages/w"] = ws;
            packages["local"] = local;
        }
        packages["node_modules/entry"] = reg("entry", json!({}));
        packages["node_modules/right"] = reg("right", json!({}));
        packages["node_modules/local"] = json!({"link":true,"resolved":"local"});
        packages["node_modules/w"] = json!({"link":true,"resolved":"packages/w"});
        packages["node_modules/left"] = reg("left", json!({}));
        let tree = load(packages);
        let (plan, _) = tree
            .isolated_diff(
                std::path::Path::new(""),
                Default::default(),
                &Default::default(),
                false,
            )
            .unwrap();
        let order: Vec<_> = plan.packages.values().map(String::as_str).collect();
        let left = "node_modules/left";
        let right = "node_modules/right";
        let entry = "node_modules/entry";
        if local_first {
            assert_eq!(order, [left, right, entry]);
        } else {
            assert_eq!(order, [right, left, entry]);
        }
    }
}

// npm 11.21.3 #processEdges visits one proxy per getKey. The child
// identities coincide, even though one parent calls it x and one y.
#[test]
fn linked_aliases_expand_the_shared_store_slot_only_once() {
    for (deps, keep, skip) in [
        (
            json!({"alias":"npm:real@1","other":"1","real":"1"}),
            "x",
            "y",
        ),
        (
            json!({"real":"1","other":"1","alias":"npm:real@1"}),
            "y",
            "x",
        ),
    ] {
        let tree = load(json!({
            "":{"name":"r","version":"1.0.0","dependencies":deps},
            "node_modules/other":reg("other",json!({})),
            "node_modules/alias":reg("real",json!({"x":"npm:leaf@1"})),
            "node_modules/real":reg("real",json!({"y":"npm:leaf@1"})),
            "node_modules/x":reg("leaf",json!({})),
            "node_modules/y":reg("leaf",json!({}))
        }));
        let plan = tree
            .isolated_tree(Flags::default(), &Default::default())
            .unwrap();
        let owner = "node_modules/.store/real@1.0.0-qET4nJy8camjc-y164CKtQ/node_modules";
        assert_eq!(plan.links["node_modules/real"], format!("{owner}/real"));
        assert_eq!(plan.links["node_modules/alias"], format!("{owner}/real"));
        assert_eq!(
            plan.links[&format!("{owner}/{keep}")],
            "node_modules/.store/leaf@1.0.0-1JP792VP3kzaDVTxkyOKzw/node_modules/leaf"
        );
        assert!(!plan.links.contains_key(&format!("{owner}/{skip}")));
    }
}

// npm 11.21.3 createIsolatedTree adds the optional local root link
// during workspace creation. Only the final fsChildren pass processes
// that target's outgoing links, after all ordinary root dependencies.
#[test]
fn optional_local_diff_defers_child_links_until_the_workspace_pass() {
    for optional in [false, true] {
        let mut packages = json!({
            "":{"name":"r","dependencies":{"entry":"1"}},
            "local":{"name":"local","version":"1.0.0","dependencies":{"right":"1"}},
            "node_modules/entry":reg("entry",json!({})),
            "node_modules/right":reg("right",json!({})),
            "node_modules/local":{"link":true,"resolved":"local"}
        });
        let field = if optional {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        packages[""][field]["local"] = json!("file:local");
        let tree = load(packages);
        let plan = tree
            .isolated_tree(Default::default(), &Default::default())
            .unwrap();
        assert_eq!(plan.links["node_modules/local"], "local");
        let order: Vec<_> = plan
            .ordered_links()
            .into_iter()
            .filter_map(|(link, target)| (target != "local").then_some(link))
            .collect();
        let entry = "node_modules/entry";
        let child = "local/node_modules/right";
        if optional {
            assert_eq!(order, [entry, child]);
        } else {
            assert_eq!(order, [child, entry]);
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties. npm
// 11.21.3 reify with --legacy-peer-deps uses for-in on the declaration
// even when Node._loadDeps would ignore the string in normal mode.
#[test]
fn isolated_legacy_peers_replay_numeric_names_from_strings() {
    for legacy in [false, true] {
        for peers in [json!("f"), json!({}), json!({"0":"1"})] {
            let packages = json!({
                "":{"name":"root","workspaces":["zero","consumer"],
                    "dependencies":{"0":"1","consumer":"1"}},
                "node_modules/0":{"link":true,"resolved":"zero"},
                "zero":{"name":"0","version":"1.0.0"},
                "node_modules/consumer":{"link":true,"resolved":"consumer"},
                "consumer":{"name":"consumer","version":"1.0.0","peerDependencies":peers}
            });
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = Arborist::new(".")
                .with_legacy_peer_deps(legacy)
                .load_inspection_tree(lock, None)
                .unwrap();
            let plan = tree
                .isolated_tree(Flags::default(), &Default::default())
                .unwrap();
            let linked = peers.get("0").is_some() || legacy && peers.is_string();
            assert_eq!(
                plan.links.get("consumer/node_modules/0").map(String::as_str),
                linked.then_some("zero"),
                "legacy={legacy}, peers={peers}"
            );
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties and
// #createBundledTree. npm 11.21.3 createIsolatedTree checks the resolved
// child's name even if a request with another spelling found that slot.
#[test]
fn linked_bundles_follow_the_resolved_install_name() {
    for request in ["a", "A"] {
        for bundled in ["a", "A"] {
            let tree = load(json!({
                "":{"name":"root","version":"1.0.0","dependencies":{(request):"1"},
                    "bundleDependencies":[bundled]},
                "node_modules/a":reg("a", json!({}))
            }));
            let plan = tree
                .isolated_tree(Flags::default(), &Default::default())
                .unwrap();
            let slot = "node_modules/a";
            assert_eq!(plan.packages.len(), 1);
            assert_eq!(plan.packages.contains_key(slot), bundled == "a");
            assert_eq!(plan.links.contains_key(slot), bundled == "A");
            if bundled == "A" {
                let store = "node_modules/.store/a@1.0.0-Lb9padLE6bthtMzxOdH8AQ/node_modules/a";
                assert_eq!(plan.links[slot], store);
                assert_eq!(plan.packages[store], slot);
            }
        }
    }
}

// npm/cli 7acc3775 isolated-reifier.js #createBundledTree. npm 11.21.3
// retains a bundled archive at its physical location even when the root
// dependency would otherwise lose its store link to --omit.
#[test]
fn linked_bundle_projection_obeys_explicit_failures_before_link_omissions() {
    let omit = Flags {
        dev: true,
        optional: true,
        ..Default::default()
    };
    let slot = "node_modules/a";
    for field in ["devDependencies", "optionalDependencies", "dependencies"] {
        let tree = load(json!({
            "":{"name":"root",(field):{"a":"1"},"bundleDependencies":["a"]},
            "node_modules/a":reg("a", json!({}))
        }));
        let plan = tree.isolated_tree(omit, &Default::default()).unwrap();
        assert_eq!(plan.packages[slot], slot);
        assert!(plan.links.is_empty());

        let inert = [slot.to_owned()].into_iter().collect();
        let failed = tree.isolated_tree(omit, &inert).unwrap();
        assert!(failed.packages.is_empty());
        assert!(failed.links.is_empty());
    }
}
