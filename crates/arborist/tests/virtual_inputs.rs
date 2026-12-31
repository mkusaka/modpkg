//! Ports of workspaces/arborist/test/arborist/load-virtual.js.
use modpkg_arborist::{Arborist, Flags, Shrinkwrap};
use serde_json::json;
use std::fs;
use tempfile::tempdir;

#[test]
fn workspace_with_overrides() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let manifest =
        json!({"name":"workspace-with-overrides","workspaces":["ws"],"overrides":{"arg":"4.1.3"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let data = json!({"name":"workspace-with-overrides","lockfileVersion":3,"requires":true,"packages":{
    "":{"name":"workspace-with-overrides","workspaces":["ws"]},
    "node_modules/arg":{"version":"4.1.3","resolved":"https://registry.npmjs.org/arg/-/arg-4.1.3.tgz","integrity":"sha512-58S9QDqG0Xx27YwPSt9fJxivjYl432YCwfDMfZ+71RAqUrZef7LrKQZ3LHLOwCS4FLNBplP533Zx895SeOCHvA==","license":"MIT"},
    "node_modules/ws":{"resolved":"ws","link":true},
    "ws":{"version":"1.0.0","dependencies":{"arg":"4.1.2"}}
    }});
    fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
    // npm/cli@7acc3775 test/fixtures/workspaces-with-overrides/ws/package.json
    // exists in the pinned fixture. Without it, _setWorkspaces discovers
    // no member and the lock cannot give the absent workspace overrides.
    let arb = Arborist::new(root);
    let stale = arb.load_virtual().unwrap();
    let stale_root = stale.root().unwrap();
    assert!(stale_root.workspaces(root).is_none());
    assert!(stale_root.edges_out.is_empty());
    let request = &stale.inventory.get("ws").unwrap().edges_out["arg"];
    assert_eq!(request.spec, "4.1.2");
    assert!(!stale.edge_valid(request));
    let flags = stale.virtual_flags().unwrap();
    assert!(flags["ws"].extraneous);
    assert!(flags["node_modules/ws"].extraneous);

    fs::create_dir(root.join("ws")).unwrap();
    let member = json!({"name":"ws","version":"1.0.0","dependencies":{"arg":"4.1.2"}});
    fs::write(root.join("ws/package.json"), member.to_string()).unwrap();
    let tree = arb.load_virtual().unwrap();
    let edge = &tree.inventory.get("ws").unwrap().edges_out["arg"];
    assert_eq!(edge.spec, "4.1.3");
    assert_eq!(edge.raw_spec, "4.1.2");
    assert!(tree.edge_valid(edge));
    assert_eq!(
        tree.inventory
            .get("node_modules/ws")
            .unwrap()
            .target
            .as_deref(),
        Some("ws")
    );
    assert_eq!(tree.lockfile().unwrap(), data);
}

#[test]
fn supplied_root_flags() {
    let manifest = json!({"name":"@isaacs/test-package-with-shrinkwrap","version":"1.0.0","dependencies":{"abbrev":"^1.1.1"}});
    let abbrev = json!({"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz","integrity":"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q=="});
    let lock=Shrinkwrap::from_json(json!({"name":manifest["name"],"version":"1.0.0","lockfileVersion":2,"requires":true,"packages":{"":manifest,"node_modules/abbrev":abbrev},"dependencies":{"abbrev":abbrev}})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, Some(manifest)).unwrap();
    let root = Flags {
        dev: true,
        dev_optional: true,
        ..Flags::default()
    };
    let flags = tree.calc_dep_flags(root);
    assert_eq!(flags[""], root);
    assert!(flags["node_modules/abbrev"].dev);
}

#[test]
fn virtual_without_root_manifest() {
    // Nested scoped positions from the install-types-sw-only v1 fixture.
    let tmp = tempdir().unwrap();
    let data = json!({"name":"a","version":"1.2.3","lockfileVersion":1,"requires":true,
 "dependencies":{"abbrev":{"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
 "dependencies":{"@scope/name":{"requires":{"@otherscope/othername":"1.2.3","a-thing-which-is-not-here":"2.4.5"},"dependencies":{"@otherscope/othername":{"resolved":"fake resolved value","integrity":"the integrity is not valid, clearly"}}}}}}});
    fs::write(tmp.path().join("package-lock.json"), data.to_string()).unwrap();
    let tree = Arborist::new(tmp.path()).load_virtual().unwrap();
    let parent = tree
        .inventory
        .get("node_modules/abbrev/node_modules/@scope/name")
        .unwrap();
    let child = tree
        .inventory
        .get("node_modules/abbrev/node_modules/@scope/name/node_modules/@otherscope/othername")
        .unwrap();
    assert_eq!(
        parent.edges_out["@otherscope/othername"].to.as_ref(),
        Some(&child.location)
    );
    assert_eq!(child.package["resolved"], "fake resolved value");
    assert!(parent.edges_out["a-thing-which-is-not-here"].missing());
    assert!(!tmp.path().join("package.json").exists());
}

#[test]
fn supplied_filesystem_root() {
    let tmp = tempdir().unwrap();
    let manifest = json!({
        "name":"a","version":"1.2.3","dependencies":{
            "abbrev":"^1.1.1","full-git-url":"git+https://github.com/isaacs/abbrev-js.git",
            "ghshort":"github:isaacs/abbrev-js","old":"npm:abbrev@^1.0.3",
            "pinned":"npm:abbrev@^1.1.1","reg":"npm:abbrev@^1.1.1",
            "remote":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
            "symlink":"file:./abbrev-link-target","tarball":"file:abbrev-1.1.1.tgz",
            "bundler":"1.2.3"
        }
    });
    fs::write(tmp.path().join("package.json"), manifest.to_string()).unwrap();
    let mut root = Arborist::new(tmp.path()).load_actual().unwrap();
    let before = std::ptr::from_ref(&root);
    let arb = Arborist::new(std::path::absolute("/").unwrap());
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{}})).unwrap();
    let after = arb.load_virtual_into(&mut root, Some(lock)).unwrap();
    assert!(std::ptr::eq(before, after));
    assert_eq!(after.root().unwrap().package, manifest);
}

#[test]
fn supplied_lock_metadata() {
    let tmp = tempdir().unwrap();
    let manifest = json!({
        "name":"tap-and-flow","version":"1.0.0","dependencies":{
            "flow-parser":"0.x","flow-remove-types":"^2.112.0","ink":"^2.6.0","tap":"14"
        }
    });
    fs::write(tmp.path().join("package.json"), manifest.to_string()).unwrap();
    let arb = Arborist::new(tmp.path());
    let mut root = arb.load_actual().unwrap();
    // Keep the four direct pins from the tap-and-flow fixture.
    let data = json!({
        "name":"tap-and-flow","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{
            "flow-parser":{"version":"0.114.0"},"flow-remove-types":{"version":"2.114.0"},
            "ink":{"version":"2.6.0"},"tap":{"version":"14.10.5"}
        }
    });
    let path = tmp.path().join("package-lock.json");
    fs::write(&path, data.to_string()).unwrap();
    let lock = Shrinkwrap::load(tmp.path()).unwrap();
    fs::remove_file(path).unwrap();
    let before = std::ptr::from_ref(&root);
    let after = arb.load_virtual_into(&mut root, Some(lock)).unwrap();
    assert!(std::ptr::eq(before, after));
    assert_eq!(after.inventory.iter().len(), 5);
    assert_eq!(after.root().unwrap().package, manifest);
    let error = arb.load_virtual_for_install().unwrap_err();
    assert_eq!(error.code, "ENOLOCK");
    let mut fresh = arb.load_actual().unwrap();
    let empty = arb.load_virtual_into(&mut fresh, None).unwrap();
    assert_eq!(empty.inventory.iter().len(), 1);
    assert_eq!(empty.root().unwrap().package, manifest);
}

// npm/cli 7acc3775 test/arborist/load-virtual.js "load without a root
// package.json is fine". A single BOM is valid. Normalization failures
// fall back to the locked package before checking root edges.
#[test]
fn virtual_root_distinguishes_a_bom_from_an_unreadable_manifest() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"lock","dependencies":{"old":"1"}},
            "node_modules/p":{"version":"1.0.0","dev":true}
        }
    });
    let path = tmp.path().join("package.json");
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    let live = json!({"name":"live","dependencies":{"p":"1"}});
    fs::write(&path, format!("\u{feff}{live}")).unwrap();
    for tree in [arb.load_virtual(), arb.load_virtual_for_install()] {
        let tree = tree.unwrap();
        assert_eq!(tree.root().unwrap().package_name(), "live");
        assert!(tree.flags_suspect(true).unwrap());
        assert!(!tree.virtual_flags().unwrap()["node_modules/p"].dev);
    }
    for invalid in ["null", "true", r#""invalid""#, "\u{feff}\u{feff}{}"] {
        fs::write(&path, invalid).unwrap();
        let tree = arb.load_virtual().unwrap();
        assert_eq!(tree.root().unwrap().package_name(), "lock");
        assert!(!tree.flags_suspect(true).unwrap());
        assert!(tree.virtual_flags().unwrap()["node_modules/p"].dev);
    }
}

// npm/cli 7acc3775 test/arborist/load-virtual.js "load a tree with an
// empty root, pj, and a lockfile" and the corresponding "no pj" case.
#[test]
fn disk_virtual_root_uses_its_folder_without_changing_the_lock_snapshot() {
    let tmp = tempdir().unwrap();
    for folder in ["project", "@scope/project"] {
        let path = tmp.path().join(folder);
        fs::create_dir_all(&path).unwrap();
        let lock = json!({"lockfileVersion":3,"packages":{"":{}}});
        fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
        let arb = Arborist::new(&path);
        for (manifest, expected) in [
            (None, folder),
            (Some(json!({})), folder),
            (Some(json!({"name":""})), folder),
            (Some(json!({"name":"app"})), "app"),
        ] {
            if let Some(pkg) = &manifest {
                fs::write(path.join("package.json"), pkg.to_string()).unwrap();
            }
            let tree = arb.load_virtual().unwrap();
            let root = tree.root().unwrap();
            assert_eq!(root.name, folder);
            assert_eq!(root.package_name(), expected);
            assert_eq!(root.pkgid(), format!("{expected}@"));
            assert_eq!(tree.loaded_lock_snapshot().unwrap().packages[""], json!({}));
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks refreshes
// local link targets in loadVirtual. Strict install snapshots still use
// the locked graph until the live declarations have been validated.
#[test]
fn disk_virtual_tree_refreshes_linked_manifests_without_rewriting_pins() {
    for workspace in [false, true] {
        let tmp = tempdir().unwrap();
        let path = tmp.path();
        let dir = path.join("owner");
        fs::create_dir(&dir).unwrap();
        let root = if workspace {
            json!({"name":"root","workspaces":["owner"]})
        } else {
            json!({"name":"root","dependencies":{"owner":"file:owner"}})
        };
        let locked = json!({"name":"owner","version":"1.0.0","dependencies":{"old":"1"}});
        let live = json!({"name":"owner","version":"2.0.0","dependencies":{"fresh":"1"}});
        let lock = json!({
            "lockfileVersion":3,"packages":{
                "":root,
                "owner":locked,
                "node_modules/owner":{"link":true,"resolved":"owner"},
                "node_modules/fresh":{"version":"1.0.0"},
                "node_modules/old":{"version":"1.0.0"}
            }
        });
        fs::write(path.join("package.json"), root.to_string()).unwrap();
        fs::write(dir.join("package.json"), live.to_string()).unwrap();
        fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
        let arb = Arborist::new(path);
        let tree = arb.load_virtual().unwrap();
        let owner = tree.inventory.get("owner").unwrap();
        let link = tree.inventory.get("node_modules/owner").unwrap();
        assert_eq!(owner.version(), "2.0.0");
        assert_eq!(link.version(), "2.0.0");
        assert_eq!(link.package["version"], "1.0.0");
        assert!(tree.edge_valid(&owner.edges_out["fresh"]));
        assert!(!owner.edges_out.contains_key("old"));
        assert_eq!(
            tree.loaded_lock_snapshot().unwrap().packages["owner"],
            locked
        );

        let snapshot = arb.load_virtual_for_install().unwrap();
        let pinned = snapshot.inventory.get("owner").unwrap();
        assert_eq!(pinned.version(), "1.0.0");
        assert!(snapshot.edge_valid(&pinned.edges_out["old"]));
        assert!(!pinned.edges_out.contains_key("fresh"));
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #loadFromShrinkwrap.
// A truthy link record is deferred until all physical nodes are loaded.
// The installation reader separately rejects non-boolean link fields.
#[test]
fn virtual_link_markers_are_coerced_only_for_reading() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let path = tmp.path().join("package-lock.json");
    for (marker, linked) in [
        (json!(1), true),
        (json!("false"), true),
        (json!({}), true),
        (json!(0), false),
        (json!(null), false),
    ] {
        let lock = json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"dep":"*"}},
                "node_modules/dep":{
                    "name":"dep","version":"2.0.0","link":marker,"resolved":"target"
                },
                "target":{"name":"dep","version":"1.0.0"}
            }
        });
        fs::write(&path, lock.to_string()).unwrap();
        let snapshot = Shrinkwrap::from_json(lock).unwrap();
        for tree in [arb.load_virtual(), arb.load_inspection_tree(snapshot, None)] {
            let tree = tree.unwrap();
            let dep = tree.inventory.get("node_modules/dep").unwrap();
            assert_eq!(dep.target.as_deref(), linked.then_some("target"));
            assert_eq!(dep.version(), if linked { "1.0.0" } else { "2.0.0" });
        }
        let error = arb.load_virtual_for_install().unwrap_err();
        assert_eq!(error.code, "EINVALIDLOCK");
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #resolveLinks and
// lib/shrinkwrap.js #metaFromLock. V1 requires lacks dependency kinds,
// so the live root must authorize hydration before replaying the link.
#[test]
fn legacy_link_hydration_accepts_a_single_project_manifest_bom() {
    let tmp = tempdir().unwrap();
    let path = tmp.path();
    let arb = Arborist::new(path);
    fs::create_dir(path.join("lib")).unwrap();
    let root = json!({"name":"root","dependencies":{"lib":"file:lib"}});
    let lib = json!({"name":"lib","version":"1.0.0","optionalDependencies":{"dep":"1"}});
    let lock = json!({
        "lockfileVersion":1,"requires":true,
        "dependencies":{
            "lib":{"version":"file:lib","requires":{"dep":"1"}},
            "dep":{"version":"1.0.0"}
        }
    });
    let bytes = serde_json::to_vec(&lock).unwrap();
    fs::write(path.join("package-lock.json"), &bytes).unwrap();
    fs::write(path.join("lib/package.json"), lib.to_string()).unwrap();
    for prefix in ["", "\u{feff}"] {
        fs::write(path.join("package.json"), format!("{prefix}{root}")).unwrap();
        let (snapshot, _) = arb.load_install_snapshot(&bytes).unwrap();
        for tree in [arb.load_virtual_for_install().unwrap(), snapshot] {
            let lib = tree.inventory.get("lib").unwrap();
            assert_eq!(lib.version(), "1.0.0");
            let edge = &lib.edges_out["dep"];
            assert!(edge.optional() && tree.edge_valid(edge));
            assert_eq!(edge.to.as_deref(), Some("node_modules/dep"));
        }
    }
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #loadNode. The physical
// package parent may be loaded later. Folder inference and initial
// dependency selection still happen when this record is encountered.
#[test]
fn disk_virtual_nodes_infer_scoped_names_and_observe_parent_insertion_order() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let slot = "node_modules/outer/node_modules/@scope/plugin";
    for parent_first in [true, false] {
        let mut packages = json!({"":{"name":"root"}});
        if parent_first {
            packages["node_modules/outer"] = json!({"version":"1.0.0"});
        }
        packages[slot] = json!({
            "name":"","version":"1.0.0","dependencies":{"tool":"1"},
            "devDependencies":{"tool":"2"}
        });
        if !parent_first {
            packages["node_modules/outer"] = json!({"version":"1.0.0"});
        }
        packages["node_modules/tool"] = json!({"version":"2.0.0"});
        let data = json!({"lockfileVersion":3,"packages":packages});
        fs::write(tmp.path().join("package-lock.json"), data.to_string()).unwrap();
        let tree = arb.load_virtual().unwrap();
        let plugin = tree.inventory.get(slot).unwrap();
        assert_eq!(plugin.package_name(), "@scope/plugin");
        let edge = &plugin.edges_out["tool"];
        assert_eq!(edge.dev(), !parent_first);
        assert_eq!(tree.edge_valid(edge), !parent_first);
        let strict = arb.load_virtual_for_install().unwrap();
        let pinned = &strict.inventory.get(slot).unwrap().edges_out["tool"];
        assert!(pinned.prod());
        assert_eq!(pinned.spec, "1");
    }
}

// npm/cli 7acc3775 load-virtual.js returns early with root.meta.
// npm 11.21.3 applies the rule but only the disk path asserts it.
#[test]
fn supplied_metadata_defers_the_direct_override_assertion() {
    use modpkg_arborist::Node;

    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let mut root = arb.load_actual().unwrap();
    let pkg = json!({"name":"root","dependencies":{"foo":"1"},"overrides":{"foo":"2"}});
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,"node_modules/foo":{"version":"2.0.0"}
    }});
    fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    root.inventory.add(Node::new("", pkg).unwrap());
    let meta = Shrinkwrap::from_json(lock).unwrap();
    let tree = arb.load_virtual_into(&mut root, Some(meta)).unwrap();
    let node = tree.root().unwrap();
    let edge = &node.edges_out["foo"];
    assert_eq!(edge.spec, "2");
    assert_eq!(edge.raw_spec, "1");
    assert!(tree.edge_valid(edge));
    assert_eq!(node.assert_root_overrides().unwrap_err().code, "EOVERRIDE");
    let err = arb.load_virtual_into(&mut root, None).unwrap_err();
    assert_eq!(err.code, "EOVERRIDE");
    assert_eq!(arb.load_virtual().unwrap_err().code, "EOVERRIDE");
}

// npm/cli 7acc3775 from-path.js and dep-valid.js tarballValid. npm
// 11.21.3 resolves both ordinary and accepted requests relative to the
// containing archive. This virtual comparison reads no archive bytes.
#[test]
fn inspected_tarballs_use_the_requesting_archives_directory() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let root = json!({"name":"root","dependencies":{"host":"file:packs/host.tgz"}});
    let host = "node_modules/host";
    let direct = "file:dep.tgz";
    for alternate in [true, false] {
        for request in [direct, "./dep.tgz", "../dep.tgz"] {
            for resolved in ["file:packs/dep.tgz", "file:./packs/dep.tgz", direct] {
                let mut packages = json!({
                    "":root,
                    (host):{
                        "version":"1.0.0","resolved":"file:packs/host.tgz",
                        "dependencies":{"dep":request}
                    },
                    "node_modules/dep":{"version":"1.0.0","resolved":resolved}
                });
                if alternate {
                    packages[host]["dependencies"]["dep"] = json!("2");
                    packages[host]["acceptDependencies"] = json!({"dep":request});
                }
                let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
                let lock = Shrinkwrap::from_json(data).unwrap();
                let tree = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
                let edge = &tree.inventory.get(host).unwrap().edges_out["dep"];
                let valid = request.starts_with("../") == (resolved == direct);
                assert_eq!(tree.edge_valid(edge), valid, "{alternate} {request} {resolved}");
            }
        }
    }
}

// npm 11.21.3 loadVirtual, lib/from-path.js. A file override uses
// the project directory even when its consumer came from a tarball.
#[test]
fn virtual_archive_bases_follow_normalized_sources_and_root_overrides() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let host = "node_modules/host";
    for source in ["file:./packs/host.tgz", "./packs/host.tgz"] {
        for overridden in [true, false] {
            for resolved in ["./packs/dep.tgz", "file:dep.tgz"] {
                let mut packages = json!({
                    "":{"name":"root","dependencies":{"host":"file:packs/host.tgz"}},
                    (host):{
                        "version":"1.0.0","resolved":source,"dependencies":{"dep":"file:dep.tgz"}
                    },
                    "node_modules/dep":{"version":"1.0.0","resolved":resolved}
                });
                let mut root = packages[""].clone();
                if overridden {
                    packages[host]["dependencies"]["dep"] = json!("2");
                    root["overrides"] = json!({"dep":"file:dep.tgz"});
                }
                let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
                let lock = Shrinkwrap::from_json(data).unwrap();
                let tree = arb.load_inspection_tree(lock, Some(root)).unwrap();
                let edge = &tree.inventory.get(host).unwrap().edges_out["dep"];
                let valid = overridden == (resolved == "file:dep.tgz");
                assert_eq!(tree.edge_valid(edge), valid, "{source} {resolved}");
            }
        }
    }
}

// npm 11.21.3 loadVirtual and dep-valid.js. An unprefixed tarball
// filename is relative to the workspace's real directory. A hosted
// Git shorthand ending in .tgz is still a different kind of request.
#[test]
fn virtual_workspace_tarballs_use_the_members_real_path() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let dir = tmp.path().join("packs/a");
    fs::create_dir_all(&dir).unwrap();
    let root = json!({"name":"r","workspaces":["packs/*"]});
    let member = "packs/a";
    for alternate in [true, false] {
        for (request, expected) in [
            ("dep.tgz", "file:./packs/a/dep.tgz"),
            ("file:./sub/../dep.tgz", "file:./packs/a/dep.tgz"),
            ("../dep.tgz", "file:packs/dep.tgz"),
            ("file:./assets/dep.tgz", "file:packs/a/assets/dep.tgz"),
            ("assets/dep.tgz", ""),
        ] {
            let mut pkg = json!({"name":"a","version":"1.0.0","dependencies":{"dep":request}});
            if alternate {
                pkg["dependencies"]["dep"] = json!("2");
                pkg["acceptDependencies"] = json!({"dep":request});
            }
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            let paths = [
                "file:./packs/a/dep.tgz",
                "file:./packs/a/DEP.tgz",
                "file:packs/dep.tgz",
                "file:packs/a/assets/dep.tgz",
                "file:dep.tgz",
            ];
            for resolved in paths {
                let lock = Shrinkwrap::from_json(json!({
                    "lockfileVersion":3,"requires":true,"packages":{
                        "":root,(member):pkg,
                        "node_modules/a":{"link":true,"resolved":member},
                        "node_modules/dep":{"version":"1.0.0","resolved":resolved}
                    }
                }))
                .unwrap();
                let tree = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
                let edge = &tree.inventory.get(member).unwrap().edges_out["dep"];
                let valid = resolved == expected;
                assert_eq!(tree.edge_valid(edge), valid, "{request} {resolved}");
            }
        }
    }
}

// npm 11.21.3 loadVirtual, lib/from-path.js and dep-valid.js linkValid.
// Cancelled directory components need not exist during virtual inspection.
#[test]
fn virtual_directory_edges_normalize_intermediate_parent_segments() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let dir = tmp.path().join("packs/a");
    fs::create_dir_all(&dir).unwrap();
    let root = json!({"name":"r","workspaces":["packs/*"]});
    for alternate in [true, false] {
        for (request, expected) in [
            ("file:./sub/../dep", "packs/a/dep"),
            ("file:./sub/../../dep", "packs/dep"),
            ("./tmp/../dep", "packs/a/dep"),
            ("dep/", "packs/a/dep"),
            ("foo/bar", ""),
            ("foo/./bar", "packs/a/foo/bar"),
            ("foo/bar/baz", "packs/a/foo/bar/baz"),
        ] {
            let mut pkg = json!({"name":"a","version":"1.0.0","dependencies":{"dep":request}});
            if alternate {
                pkg["dependencies"]["dep"] = json!("2");
                pkg["acceptDependencies"] = json!({"dep":request});
            }
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            for resolved in [
                "packs/a/dep",
                "packs/a/DEP",
                "packs/dep",
                "dep",
                "packs/a/foo/bar",
                "packs/a/foo/bar/baz",
            ] {
                let lock = Shrinkwrap::from_json(json!({
                    "lockfileVersion":3,"requires":true,"packages":{
                        "":root,"packs/a":pkg,
                        "node_modules/a":{"link":true,"resolved":"packs/a"},
                        "node_modules/dep":{"link":true,"resolved":resolved},
                        (resolved):{"name":"dep","version":"1.0.0"}
                    }
                }))
                .unwrap();
                let tree = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
                let edge = &tree.inventory.get("packs/a").unwrap().edges_out["dep"];
                let valid = if cfg!(windows) {
                    resolved.eq_ignore_ascii_case(expected)
                } else {
                    resolved == expected
                };
                assert_eq!(tree.edge_valid(edge), valid, "{request} {resolved}");
            }
        }
    }
}

// npm 11.21.3 loadVirtual and npm/cli 7acc3775 lib/dep-valid.js.
// A nested consumer can accept the directory via either request. With
// installLinks a physical copy is required except for workspace members.
#[test]
fn nested_directory_acceptance_preserves_the_workspace_link_exception() {
    let tmp = tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let dir = tmp.path().join("lib");
    fs::create_dir(&dir).unwrap();
    let pkg = json!({"name":"a","version":"1.0.0"});
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    for (linked, workspace) in [(false, false), (true, false), (true, true)] {
        let mut root = json!({"name":"root","dependencies":{"p":"1"}});
        if workspace {
            root["workspaces"] = json!(["lib"]);
        }
        for (request, alternate, accepts_version) in [
            ("file:../../lib", "1", true),
            ("file:../../lib", "2", false),
            ("../../lib/", "2", false),
            ("1", "file:../../lib", true),
            ("2", "file:../../lib", false),
            ("2", "../../lib/", false),
        ] {
            let mut packages = json!({
                "":root,
                "node_modules/p":{"version":"1.0.0","dependencies":{"a":request},
                    "acceptDependencies":{"a":alternate}},
                "node_modules/a":pkg
            });
            if linked {
                packages["lib"] = pkg.clone();
                packages["node_modules/a"] = json!({"link":true,"resolved":"lib"});
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"requires":true,"packages":packages
            }))
            .unwrap();
            let tree = arb.load_inspection_tree(lock, Some(root.clone())).unwrap();
            let edge = &tree.inventory.get("node_modules/p").unwrap().edges_out["a"];
            for install_links in [false, true] {
                let valid = tree.edge_valid_with_install_links(edge, install_links);
                let expected = accepts_version || workspace || linked != install_links;
                assert_eq!(valid, expected, "{request} {alternate} {linked} {workspace}");
            }
        }
    }
}

// npm/cli@7acc3775 load-virtual.js loadVirtual({root}) skips setWorkspaces
// for both a supplied metadata object and a root with an on-disk lock.
#[test]
fn supplied_root_keeps_its_explicit_workspace_selection() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let pkg = json!({"name":"root","workspaces":["packages/*"]});
    let data = json!({"lockfileVersion":3,"requires":true,"packages":{
        "":pkg,
        "packages/old":{"name":"old","version":"1.0.0"},
        "node_modules/old":{"link":true,"resolved":"packages/old"},
        "packages/selected":{"name":"selected","version":"2.0.0"},
        "node_modules/selected":{"link":true,"resolved":"packages/selected"}
    }});
    fs::write(dir.join("package-lock.json"), data.to_string()).unwrap();
    let arb = Arborist::new(dir);
    for supplied in [false, true] {
        let lock = Shrinkwrap::from_json(data.clone()).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock.clone(), None).unwrap();
        let members = [("selected".to_owned(), dir.join("packages/selected"))];
        tree.set_workspaces(members.into_iter().collect(), dir).unwrap();
        arb.load_virtual_into(&mut tree, supplied.then_some(lock)).unwrap();
        let root = tree.root().unwrap();
        assert_eq!(root.workspaces(dir).unwrap().len(), 1);
        assert_eq!(root.edges_out.len(), 1);
        let edge = &root.edges_out["selected"];
        assert!(edge.workspace());
        assert_eq!(edge.to.as_deref(), Some("node_modules/selected"));
    }
}

// npm/cli@7acc3775 load-virtual.js loadVirtual({ root }) retains the
// caller's existing Node even when no lock is present.
#[test]
fn supplied_virtual_root_preserves_install_name_and_declared_name() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("@scope").join("folder");
    fs::create_dir_all(&dir).unwrap();
    let arb = Arborist::new(&dir);
    for mut pkg in [
        json!({}),
        json!({"name":null}),
        json!({"name":""}),
        json!({"name":"published"}),
    ] {
        pkg["version"] = json!("1.0.0");
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        let mut tree = arb.load_actual_force().unwrap();
        arb.load_virtual_into(&mut tree, None).unwrap();
        let root = tree.root().unwrap();
        assert_eq!(root.name, "@scope/folder");
        assert_eq!(root.declared_name(), pkg["name"].as_str());
        assert_eq!(root.package.get("name"), pkg.get("name"));
        let id = if pkg["name"] == "published" {
            "published@1.0.0"
        } else {
            "@scope/folder@1.0.0"
        };
        assert_eq!(root.pkgid(), id);
    }
}
