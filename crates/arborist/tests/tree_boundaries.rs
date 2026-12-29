//! npm/cli workspaces/arborist/lib/{deepest-nesting-target,optional-set}.js.
use indexmap::IndexSet;
use modpkg_arborist::{Arborist, Error};
use serde_json::json;
use std::fs;

#[test]
fn global_top_is_a_peer_placement_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
    let app = "node_modules/@tools/app";
    let plugin = "node_modules/@tools/app/node_modules/plugin";
    for (path, name) in [(app, "@tools/app"), (plugin, "plugin")] {
        fs::create_dir_all(root.join(path)).unwrap();
        let package = json!({"name":name,"version":"1.0.0","peerDependencies":{"provider":"*"}});
        fs::write(root.join(path).join("package.json"), package.to_string()).unwrap();
    }
    let provider = root.join(app).join("node_modules/provider");
    fs::create_dir_all(&provider).unwrap();
    fs::write(
        provider.join("package.json"),
        r#"{"name":"provider","version":"1.0.0"}"#,
    )
    .unwrap();
    let arb = Arborist::new(root);
    let project = arb.load_actual().unwrap();
    let global = arb.load_global_actual(|_| true).unwrap();
    let request = &project.inventory.get(app).unwrap().edges_out["provider"];
    assert!(!project.edge_valid(request));
    assert_eq!(project.edge_error(request), Some("PEER LOCAL"));
    for start in [app, plugin] {
        let peer = &global.inventory.get(start).unwrap().edges_out["provider"];
        assert_eq!(
            peer.to.as_deref(),
            Some("node_modules/@tools/app/node_modules/provider")
        );
        assert!(global.edge_valid(peer));
        assert_eq!(global.edge_error(peer), None);
        // npm/cli 7acc3775: deepest-nesting-target.js reads a CaseInsensitiveMap.
        for name in ["provider", "Provider", "ＰＲＯＶＩＤＥＲ"] {
            let local_target = project.deepest_nesting_target(start, name).unwrap();
            assert_eq!(local_target.location, "", "{start} {name}");
            let global_target = global.deepest_nesting_target(start, name).unwrap();
            assert_eq!(global_target.location, app, "{start} {name}");
        }
    }
    assert_eq!(
        global
            .deepest_nesting_target(plugin, "other")
            .unwrap()
            .location,
        plugin
    );
}

#[test]
fn failed_consumer_does_not_keep_shared_optional_dependency_alive() {
    let tree = Arborist::build_ideal_tree(
        json!({"name":"root","optionalDependencies":{"a":"1","b":"1"}}),
        |edge| match edge.name.as_str() {
            "a" => Ok(
                json!({"name":"a","version":"1.0.0","dependencies":{"missing":"1","shared":"1"}}),
            ),
            "b" => Ok(json!({"name":"b","version":"1.0.0","dependencies":{"shared":"1"}})),
            "shared" => Ok(json!({"name":"shared","version":"1.0.0"})),
            "missing" => Err(Error::new("E404", "missing fixture")),
            _ => panic!("unexpected request {edge:?}"),
        },
    )
    .unwrap();
    let a = tree.inventory.get("node_modules/a").unwrap();
    let b = tree.inventory.get("node_modules/b").unwrap();
    assert!(a.inert());
    assert!(!b.inert());
    let shared = a.edges_out["shared"].to.as_ref().unwrap();
    assert_eq!(b.edges_out["shared"].to.as_ref(), Some(shared));
    assert!(!tree.inventory.get(shared).unwrap().inert());
    let omitted = tree.optional_set(&b.location, &IndexSet::new()).unwrap();
    assert!(omitted.contains(&b.location));
    assert!(omitted.contains(shared));
    assert_eq!(omitted.len(), 2);
}

#[test]
fn global_peer_sets_and_replacements_respect_the_prefix() {
    use modpkg_arborist::{CanPlaceDep, Node, Placement, Shrinkwrap};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
    let app = "node_modules/app";
    let other = "node_modules/other";
    for (path, package) in [
        (
            app,
            json!({"name":"app","version":"1.0.0","peerDependencies":{"other":"1","missing":"*"}}),
        ),
        (other, json!({"name":"other","version":"1.0.0"})),
    ] {
        fs::create_dir_all(root.join(path)).unwrap();
        fs::write(root.join(path).join("package.json"), package.to_string()).unwrap();
    }
    let arb = Arborist::new(root);
    let project = arb.load_actual().unwrap();
    let global = arb.load_global_actual(|_| true).unwrap();
    let replacement = Node::new(other, json!({"name":"other","version":"2.0.0"})).unwrap();
    assert!(project.can_replace_with(other, &replacement, &["app"]));
    assert!(!global.can_replace_with(other, &replacement, &["app"]));

    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{"":{"name":"candidate"},"node_modules/missing":{"version":"1.0.0"}}
    }))
    .unwrap();
    let group = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let dep = group.inventory.get("node_modules/missing").unwrap();
    let policy = CanPlaceDep::default();
    for (tree, result) in [(&project, Placement::Conflict), (&global, Placement::Ok)] {
        let target = tree.inventory.get(app).unwrap();
        let edge = &target.edges_out["missing"];
        assert_eq!(policy.check(tree, target, edge, dep), result);
        let report = policy
            .check_group(tree, target, edge, &group, |_| false)
            .unwrap();
        assert_eq!(report.placement, result);
        let entries = tree.peer_entry_sets(other);
        let direct = entries.iter().any(|(edge, members)| {
            edge.from == app && edge.name == "other" && members.contains(other)
        });
        assert_eq!(direct, result == Placement::Ok);
    }
}

#[test]
fn globally_installed_apps_have_their_own_omission_boundary() {
    use modpkg_arborist::{Flags, ReifyOptions};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let app = "node_modules/@tools/app";
    let plugin = "node_modules/@tools/app/node_modules/plugin";
    let leaf = "node_modules/@tools/app/node_modules/plugin/node_modules/leaf";
    for (location, package) in [
        (
            "",
            json!({"name":"project","dependencies":{"@tools/app":"*"}}),
        ),
        (
            app,
            json!({"name":"@tools/app","version":"1.0.0","optionalDependencies":{"plugin":"*"}}),
        ),
        (
            plugin,
            json!({"name":"plugin","version":"1.0.0","dependencies":{"leaf":"*"}}),
        ),
        (leaf, json!({"name":"leaf","version":"1.0.0"})),
    ] {
        let path = root.join(location);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), package.to_string()).unwrap();
    }

    let arb = Arborist::new(root);
    let project = arb.load_actual().unwrap();
    let global = arb.load_global_actual(|_| true).unwrap();
    for (tree, omitted) in [(&project, true), (&global, false)] {
        let flags = tree.calc_dep_flags(Flags::default());
        assert!(!flags[app].optional);
        let inert = tree
            .inert(ReifyOptions {
                omit: Flags {
                    optional: true,
                    ..Flags::default()
                },
                ..ReifyOptions::default()
            })
            .unwrap();
        for location in [plugin, leaf] {
            assert!(flags[location].optional, "{location}");
            assert_eq!(inert.contains(location), omitted, "{location}");
        }
    }
}

#[test]
fn external_link_retains_its_ancestors_but_not_its_descendants() {
    use modpkg_arborist::{Flags, Node, Shrinkwrap};

    for target in ["..", "../.."] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{"":{"name":"project","dependencies":{"linked":format!("file:{target}")}}}
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for (location, name) in [("..", "near"), ("../..", "far")] {
            tree.inventory
                .add(Node::new(location, json!({"name":name})).unwrap());
        }
        let mut link = Node::new("node_modules/linked", json!({"name":"linked"})).unwrap();
        link.target = Some(target.to_owned());
        tree.inventory.add(link);
        tree.reload_edges().unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        assert!(!flags["node_modules/linked"].extraneous);
        assert!(!flags["../.."].extraneous, "{target}");
        assert_eq!(flags[".."].extraneous, target == "../..");
    }
}

#[test]
fn linked_subdirectory_uses_its_filesystem_parent_for_peer_placement() {
    use modpkg_arborist::Shrinkwrap;

    let host = "node_modules/host";
    let local = "node_modules/host/vendor";
    let provider = "node_modules/host/vendor/node_modules/provider";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"project","dependencies":{"host":"1"}},
            (host):{"version":"1.0.0","dependencies":{"local":"file:./vendor"}},
            "node_modules/host/node_modules/local":{"link":true,"resolved":local},
            (local):{"name":"local","version":"1.0.0","peerDependencies":{"provider":"1"}},
            (provider):{"version":"1.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert!(tree.parent_of(local).is_none());
    assert_eq!(tree.fs_parent_of(local).unwrap().location, host);
    let peer = &tree.inventory.get(local).unwrap().edges_out["provider"];
    assert_eq!(peer.to.as_deref(), Some(provider));
    assert_eq!(tree.edge_error(peer), None);
    assert_eq!(
        tree.deepest_nesting_target(local, "provider")
            .unwrap()
            .location,
        host
    );
}

#[test]
fn linked_filesystem_tops_load_dev_edges_but_store_payloads_do_not() {
    use modpkg_arborist::{Node, Shrinkwrap};

    let manifest = json!({
        "name":"fixture","version":"1.0.0",
        "dependencies":{"prod":"1"},"devDependencies":{"tool":"2"}
    });
    for (location, dev) in [
        ("packages/fixture", true),
        ("node_modules/host/vendor/fixture", true),
        ("node_modules/host/node_modules/fixture", false),
        (
            "node_modules/.store/fixture@1.0.0/node_modules/fixture",
            false,
        ),
        (
            "node_modules/.store/fixture@1.0.0/node_modules/fixture/vendor",
            false,
        ),
    ] {
        let node = Node::new(location, manifest.clone()).unwrap();
        assert!(node.edges_out["prod"].prod(), "{location}");
        assert_eq!(node.edges_out.contains_key("tool"), dev, "{location}");
        // npm/cli 7acc3775 test/shrinkwrap.js: construct metadata from node and package data.
        let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
        assert_eq!(
            meta.get("devDependencies"),
            dev.then_some(&manifest["devDependencies"]),
            "{location}"
        );
    }
}
