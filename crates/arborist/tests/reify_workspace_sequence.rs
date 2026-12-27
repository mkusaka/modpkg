//! Filtered installs in npm/cli test/arborist/reify.js:1994 (ISC).
//! Compare the complete package table of each hidden lock to the snapshots.
use modpkg_arborist::Arborist;
use serde_json::{json, Value};
use std::{collections::HashSet, fs, path::Path};

fn write(path: &Path, manifest: &Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), manifest.to_string()).unwrap();
}

fn manifest(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path.join("package.json")).unwrap()).unwrap()
}

fn wrappy(version: &str) -> Value {
    let integrity = match version {
        "1.0.0" => "sha1-iq5PxrTNa+MqRVOYW88ys+4THk4=",
        "1.0.2" => "sha1-tSQ9jz7BqjXxNkYFvA0QNuMKtp8=",
        _ => panic!("unexpected wrappy version: {version}"),
    };
    json!({
        "version":version, "integrity":integrity, "license":"ISC",
        "resolved":format!("https://registry.npmjs.org/wrappy/-/wrappy-{version}.tgz")
    })
}

fn once() -> Value {
    json!({
        "version":"1.4.0","integrity":"sha1-WDsap3WWHUsROsF9nFC6753Xa9E=",
        "resolved":"https://registry.npmjs.org/once/-/once-1.4.0.tgz",
        "license":"ISC","dependencies":{"wrappy":"1"}
    })
}

fn install(root: &Path, member: &str, expected: Option<&Value>) {
    let mut arb = Arborist::new(root);
    let mut filters = Vec::new();
    if !member.is_empty() {
        let dir = root.join(member);
        let pkg = manifest(&dir);
        filters.push(pkg["name"].as_str().unwrap().to_owned());
        arb = arb.with_workspace_manifest(dir, pkg).unwrap();
    }
    let lock = root.join("package-lock.json");
    let prev = lock.exists().then(|| arb.load_virtual().unwrap());
    let ideal = arb
        .build_ideal_tree_at(manifest(root), prev.as_ref(), &[], |edge| {
            let mut data = match edge.name.as_str() {
                "wrappy" if edge.spec == "1" => wrappy("1.0.2"),
                "wrappy" => wrappy(&edge.spec),
                "once" => once(),
                "abbrev" => json!({
                    "version":"1.1.1","integrity":"sha512-fixture",
                    "resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"
                }),
                other => panic!("unexpected dependency: {other}"),
            };
            data["name"] = edge.name.clone().into();
            Ok(data)
        })
        .unwrap();
    let public = ideal.lockfile_v3().unwrap();
    assert_eq!(public["packages"]["node_modules/wrappy"], wrappy("1.0.0"));
    if public["packages"].get("packages/a").is_some() {
        assert_eq!(
            public["packages"]["packages/a/node_modules/wrappy"],
            wrappy("1.0.2")
        );
    }
    if let Some(name) = filters.first() {
        let mut selected: HashSet<String> = ideal
            .workspace_dependency_set(&[name], false, |_, _| panic!("missing member"))
            .into_iter()
            .map(str::to_owned)
            .collect();
        selected.insert(format!("node_modules/{name}"));
        if public["packages"].get("packages/a").is_none() {
            filters.push("a".into());
            let actual = arb.load_actual().unwrap();
            selected.extend(ideal.removed_workspace_packages(&actual, &filters));
        }
        arb = arb.with_frozen_locations(selected);
    }
    arb.reify_incremental(ideal, Default::default(), |node, dest| {
        assert_ne!(node.name, "abbrev");
        write(dest, &node.package);
        Ok(())
    })
    .unwrap();
    fs::write(lock, public.to_string()).unwrap();
    let Some(expected) = expected else {
        return;
    };
    let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    let hidden: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(&hidden["packages"], expected, "{member}");
    let actual = arb.load_actual().unwrap();
    for (location, pkg) in expected.as_object().unwrap() {
        let node = actual.inventory.get(location).unwrap();
        if pkg["link"] == true {
            assert_eq!(node.target.as_deref(), pkg["resolved"].as_str());
        } else {
            assert_eq!(node.version.as_deref(), pkg["version"].as_str());
        }
    }
    if expected.get("node_modules/x").is_some() {
        let edge = &actual.root().unwrap().edges_out["x"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/x"));
        assert_eq!(actual.edge_valid(edge), edge.spec == "file:apps/x");
    }
    assert!(!root.join("node_modules/b").exists());
    assert!(!root.join("node_modules/abbrev").exists());
}

#[test]
fn selected_workspace_reserves_the_hoisted_version() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(root, &json!({"workspaces":["apps/*","packages/*"]}));
    for (dir, name, deps) in [
        ("apps/x", "x", json!({})),
        ("foo/x", "x", json!({})),
        ("packages/a", "a", json!({"once":"","wrappy":"1.0.2"})),
        ("packages/b", "b", json!({"abbrev":""})),
        ("packages/c", "c", json!({"wrappy":"1.0.0"})),
    ] {
        let mut pkg = json!({"name":name,"version":"1.2.3"});
        if name != "x" {
            pkg["dependencies"] = deps;
        }
        write(&root.join(dir), &pkg);
    }
    let mut expected = json!({
        "node_modules/c":{"resolved":"packages/c","link":true},
        "node_modules/wrappy":wrappy("1.0.0"),
        "packages/c":{"version":"1.2.3","dependencies":{"wrappy":"1.0.0"}}
    });
    install(root, "packages/c", Some(&expected));
    expected["apps/x"] = json!({"version":"1.2.3"});
    expected["node_modules/x"] = json!({"resolved":"apps/x","link":true});
    install(root, "apps/x", Some(&expected));
    let mut removed = expected.clone();
    expected["node_modules/a"] = json!({"resolved":"packages/a","link":true});
    expected["node_modules/once"] = once();
    expected["packages/a"] = json!({
        "version":"1.2.3","dependencies":{"once":"","wrappy":"1.0.2"}
    });
    expected["packages/a/node_modules/wrappy"] = wrappy("1.0.2");
    install(root, "packages/a", Some(&expected));

    // Remove a and change x's target, without selecting x. Its actual link
    // must keep pointing to apps/x while the ideal tree refers to foo/x.
    let changed = json!({"workspaces":["foo/*","packages/b","packages/c"]});
    write(root, &changed);
    install(root, "packages/c", Some(&removed));
    assert!(!root.join("node_modules/a").exists());
    assert!(!root.join("node_modules/once").exists());

    // Now foo/x already exists as the target of an independent file: alias.
    write(
        root,
        &json!({
            "dependencies":{"foox":"file:foo/x"},
            "workspaces":["apps/x","packages/a","packages/c"]
        }),
    );
    install(root, "", None);
    write(root, &changed);
    removed["node_modules/foox"] = json!({"resolved":"foo/x","link":true});
    install(root, "packages/c", Some(&removed));
    assert!(!root.join("node_modules/a").exists());
    assert!(!root.join("node_modules/once").exists());
}
