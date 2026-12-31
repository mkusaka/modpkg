//! npm/cli workspaces/arborist/test/arborist/reify.js, links and stale installs.
use modpkg_arborist::{Arborist, Error, Flags, Node, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write(path: &Path, pkg: Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn unpack(node: &Node, dest: &Path) -> Result<(), Error> {
    write(dest, node.package.clone());
    Ok(())
}

#[test]
fn do_not_delete_linked_targets_when_link_omitted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let arb = Arborist::new(path);
    let root = json!({"devDependencies":{"foo":"file:foo"},"dependencies":{"abbrev":""}});
    write(path, root.clone());
    write(
        &path.join("foo"),
        json!({"name":"foo","version":"1.2.3","dependencies":{"bar":"1.2.3"}}),
    );
    write(
        &path.join("foo/node_modules/bar"),
        json!({"name":"bar","version":"1.2.3"}),
    );
    write(
        &path.join("node_modules/abbrev"),
        json!({"name":"abbrev","version":"1.2.3"}),
    );
    fs::write(path.join("foo/index.js"), "original").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../foo", path.join("node_modules/foo")).unwrap();
    let ideal=arb.build_ideal_tree_at(root,None,&[],|edge|{
        Ok(json!({"name":edge.name,"version":"1.2.3","resolved":"https://example.org/package.tgz","integrity":"sha512-fixture"}))
    }).unwrap();
    let options = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let tree = arb.reify_tree(ideal, options, unpack).unwrap();
    assert!(path.join("foo/node_modules/bar/package.json").is_file());
    assert_eq!(
        fs::read_to_string(path.join("foo/index.js")).unwrap(),
        "original"
    );
    assert!(tree.inventory.get("foo").is_some());
    assert!(tree.inventory.get("node_modules/foo").is_none());
    assert!(!path.join("node_modules/foo").is_symlink());
    let hidden: Value =
        serde_json::from_slice(&fs::read(path.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    assert_eq!(hidden["packages"]["foo"]["dev"], true);
    assert!(hidden["packages"].get("node_modules/foo").is_none());
}

#[test]
fn omitted_mocha_fixture_keeps_metadata_only_when_modules_exists() {
    // Reduced from mocha's local @test/esm-only-loader dev dependency.
    let target = "test/compiler-fixtures/esm-only-loader";
    for exists in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let root = json!({"name":"mocha","devDependencies":{"@test/esm-only-loader":format!("./{target}")}});
        write(path, root.clone());
        write(
            &path.join(target),
            json!({"name":"@test/esm-only-loader","type":"module"}),
        );
        if exists {
            fs::create_dir(path.join("node_modules")).unwrap();
        }
        let arb = Arborist::new(path);
        let tree = arb
            .build_ideal_tree_at(root, None, &[], |_| panic!())
            .unwrap();
        fs::write(
            path.join("package-lock.json"),
            tree.lockfile_v3().unwrap().to_string(),
        )
        .unwrap();
        let options = ReifyOptions {
            omit: Flags {
                dev: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let installed = arb.reify_with_options(options, |_, _| panic!()).unwrap();
        assert!(installed.inventory.get(target).is_some());
        let hidden = path.join("node_modules/.package-lock.json");
        assert_eq!(path.join("node_modules").exists(), exists);
        assert_eq!(hidden.exists(), exists);
        if exists {
            let lock: Value = serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert_eq!(
                lock["packages"],
                json!({(target):{"dev":true,"name":"@test/esm-only-loader"}})
            );
        }
    }
}

fn abbrev() -> Value {
    json!({"name":"abbrev","version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz","integrity":"sha512-fixture"})
}

#[test]
fn stale_installed_version_cannot_inherit_the_lock_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let arb = Arborist::new(path);
    let root = json!({"dependencies":{"abbrev":"1.1.1"}});
    write(path, root.clone());
    let mut locked = abbrev();
    locked["dev"] = true.into();
    fs::write(
        path.join("package-lock.json"),
        json!({
            "lockfileVersion":2,"requires":true,"packages":{
                "":{"devDependencies":{"abbrev":"1.1.1"}},
                "node_modules/abbrev":locked
            },
            "dependencies":{"abbrev":locked}
        })
        .to_string(),
    )
    .unwrap();
    write(
        &path.join("node_modules/abbrev"),
        json!({"name":"abbrev","version":"1.1.0"}),
    );
    let lock = arb.load_virtual().unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, Some(&lock), &[], |_| Ok(abbrev()))
        .unwrap();
    let (tree, reused) = arb
        .reify_incremental(ideal, Default::default(), unpack)
        .unwrap();
    assert!(!reused);
    assert_eq!(
        tree.inventory
            .get("node_modules/abbrev")
            .unwrap()
            .version
            .as_deref(),
        Some("1.1.1")
    );
    let disk: Value =
        serde_json::from_slice(&fs::read(path.join("node_modules/abbrev/package.json")).unwrap())
            .unwrap();
    assert_eq!(disk["version"], "1.1.1");
}

#[cfg(unix)]
#[test]
fn move_aside_symlink_clutter() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let arb = Arborist::new(path);
    let root = json!({"dependencies":{"abbrev":"latest"}});
    write(path, root.clone());
    let original = json!({"name":"ABBREV","version":"1.0.0"});
    write(&path.join("target"), original.clone());
    fs::write(path.join("target/file"), "do not delete me please").unwrap();
    fs::create_dir(path.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../target", path.join("node_modules/ABBREV")).unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, None, &[], |_| Ok(abbrev()))
        .unwrap();
    arb.reify_incremental(ideal, Default::default(), unpack)
        .unwrap();
    let dest = path.join("node_modules/abbrev");
    assert!(dest.symlink_metadata().unwrap().is_dir());
    assert!(!path.join("node_modules/ABBREV").is_symlink());
    assert_eq!(
        fs::read_to_string(path.join("target/file")).unwrap(),
        "do not delete me please"
    );
    let before: Value =
        serde_json::from_slice(&fs::read(path.join("target/package.json")).unwrap()).unwrap();
    assert_eq!(before, original);
    let after: Value =
        serde_json::from_slice(&fs::read(dest.join("package.json")).unwrap()).unwrap();
    assert_eq!(after["name"], "abbrev");
    assert_eq!(after["version"], "1.1.1");
}

// The upstream reify snapshots observe the returned tree before the
// separate package.json save. Unlike the CLI fresh-load test, this checks
// the native reify API's in-memory graph for both original and explicit-add
// requests. The CLI test separately checks the ordered persisted manifest.
#[test]
fn reify_case_variant_returned_graph_keeps_lowercase_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let arb = Arborist::new(path);
    let mut manifest = json!({"dependencies":{"ABBREV":"file:target","abbrev":"1"}});
    write(path, manifest.clone());
    let original = json!({"name":"ABBREV","version":"1.0.0"});
    write(&path.join("target"), original.clone());
    let sentinel = "do not delete me please";
    fs::write(path.join("target/file"), sentinel).unwrap();
    let modules = path.join("node_modules");
    fs::create_dir(&modules).unwrap();
    let link = modules.join("ABBREV");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../target", &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(path.join("target"), &link).unwrap();
    let mut previous = None;
    for spec in ["1", "^1.1.1"] {
        // The explicit request updates the same lowercase key in the
        // in-memory declaration, keeping its position after ABBREV.
        manifest["dependencies"]["abbrev"] = spec.into();
        let updates = if previous.is_some() {
            vec!["abbrev".to_owned()]
        } else {
            Vec::new()
        };
        let ideal = arb
            .build_ideal_tree_at(manifest.clone(), previous.as_ref(), &updates, |edge| {
                assert_eq!(edge.name, "abbrev");
                Ok(abbrev())
            })
            .unwrap();
        let (returned, _) = arb
            .reify_incremental(
                ideal,
                ReifyOptions {
                    ignore_scripts: true,
                    ..Default::default()
                },
                unpack,
            )
            .unwrap();
        let owner = returned.root().unwrap();
        assert_eq!(
            owner.package["dependencies"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["ABBREV", "abbrev"]
        );
        assert_eq!(owner.edges_out.len(), 1);
        let edge = &owner.edges_out["abbrev"];
        assert_eq!(edge.name, "abbrev");
        assert_eq!(edge.kind, modpkg_arborist::EdgeType::Prod);
        assert_eq!(edge.spec, spec);
        assert_eq!(edge.raw_spec, spec);
        assert_eq!(edge.to.as_deref(), Some("node_modules/abbrev"));
        assert!(returned.edge_valid(edge));
        assert_eq!(returned.edge_error(edge), None);
        let provider = returned.inventory.get("node_modules/abbrev").unwrap();
        assert_eq!(provider.edges_in, [(String::new(), "abbrev".to_owned())]);
        assert_eq!(provider.version(), "1.1.1");
        assert!(provider.target.is_none());
        assert_eq!(provider.package["resolved"], abbrev()["resolved"]);
        let dest = modules.join("abbrev");
        assert!(dest.symlink_metadata().unwrap().is_dir());
        assert!(!link.is_symlink());
        let names: Vec<_> = fs::read_dir(&modules)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().eq_ignore_ascii_case("abbrev"))
            .collect();
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].to_str(), Some("abbrev"));
        assert_eq!(
            fs::read_to_string(path.join("target/file")).unwrap(),
            sentinel
        );
        assert_eq!(
            fs::read_to_string(path.join("target/package.json")).unwrap(),
            original.to_string()
        );
        let installed: Value =
            serde_json::from_slice(&fs::read(dest.join("package.json")).unwrap()).unwrap();
        assert_eq!(installed["name"], "abbrev");
        assert_eq!(installed["version"], "1.1.1");
        previous = Some(returned);
    }
}

#[test]
fn adding_an_unresolvable_optional_dep_is_ok() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let arb = Arborist::new(path);
    let root = json!({"optionalDependencies":{"abbrev":"999999"}});
    write(path, root.clone());
    let ideal = arb
        .build_ideal_tree_at(root, None, &["abbrev".into()], |_| {
            Err(Error::new("ETARGET", "no matching version"))
        })
        .unwrap();
    let tree = arb
        .reify_tree(ideal, Default::default(), |_, _| panic!())
        .unwrap();
    assert_eq!(tree.inventory.iter().count(), 1);
}

#[test]
fn case_variant_edges_keep_last_spelling_and_exact_key_order() {
    let pkg = json!({
        "name":"fixture",
        "peerDependencies":{"a":"^1","b":"^1","Mix":"^1"},
        "dependencies":{"a":"1","other":"*","mix":"2"},
        "optionalDependencies":{"MIX":"3"},
        "devDependencies":{"b":"1"}
    });
    let node = Node::new("", pkg.clone()).unwrap();
    assert_eq!(node.package, pkg);
    let keys: Vec<_> = node.edges_out.keys().map(String::as_str).collect();
    // npm/cli 7acc377, workspaces/arborist/lib/edge.js detaches the previous
    // edge before addEdgeOut. CIMap.set also deletes the old spelling first.
    // The final dev declaration of b therefore follows the optional MIX.
    assert_eq!(keys, ["a", "other", "MIX", "b"]);
    assert_eq!(node.edges_out["a"].kind, modpkg_arborist::EdgeType::Prod);
    assert_eq!(node.edges_out["b"].kind, modpkg_arborist::EdgeType::Dev);
    assert_eq!(node.edges_out["MIX"].spec, "3");

    // A dependency omits dev edges. Here b retains its peer position,
    // whereas a moves after b when its production declaration replaces it.
    let nested = Node::new("node_modules/fixture", pkg).unwrap();
    let keys: Vec<_> = nested.edges_out.keys().map(String::as_str).collect();
    assert_eq!(keys, ["b", "a", "other", "MIX"]);
    assert_eq!(nested.edges_out["b"].kind, modpkg_arborist::EdgeType::Peer);

    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(
                r#"
                const { Node } = require('node:module').createRequire(process.argv[1])('@npmcli/arborist')
                const pkg = JSON.parse(process.argv[2])
                const root = new Node({ path: process.cwd(), pkg })
                const child = new Node({ parent: root, name: 'fixture', pkg })
                console.log(JSON.stringify([root, child].map(n => [...n.edgesOut.keys()])))
                "#,
            )
            .arg(oracle)
            .arg(node.package.to_string())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let expected: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let root_keys: Vec<_> = node.edges_out.keys().collect();
        assert_eq!(expected, json!([root_keys, keys]));
    }

    let reversed = json!({"dependencies":{"x":"1","X":"2"}});
    let node = Node::new("", reversed).unwrap();
    assert_eq!(node.edges_out.len(), 1);
    assert_eq!(node.edges_out["X"].spec, "2");
}
