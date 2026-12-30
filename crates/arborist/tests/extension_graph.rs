//! npm/cli workspaces/arborist/test/arborist/{package-extensions,reify-package-extensions}.js.
//! A deterministic manifest source and extractor replace the two HTTP mocks.
use modpkg_arborist::{
    package_extensions::canonical_hash, Arborist, Edge, Error, InstallStrategy, Node, Shrinkwrap,
    Tree,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn project(range: Option<&str>) -> Value {
    let mut root = json!({"name":"root","dependencies":{"foo":"1.0.0"}});
    if let Some(range) = range {
        root["packageExtensions"] = json!({"foo@1":{"dependencies":{"bar":range}}});
    }
    root
}
fn source(edge: &Edge) -> Result<Value, Error> {
    let version = match (edge.name.as_str(), edge.spec.as_str()) {
        ("bar", "^2.0.0") => "2.0.0",
        ("bar", "1.0.0") => "1.0.0",
        ("bar", _) => "1.2.3",
        ("foo" | "baz", _) => "1.0.0",
        _ => panic!("unexpected dependency {edge:?}"),
    };
    Ok(
        json!({"name":edge.name,"version":version,"resolved":format!("https://example.invalid/{}.tgz",edge.name),
        "integrity":modpkg_ssri::from_data(edge.name.as_bytes(),"sha512").unwrap().to_string()}),
    )
}
fn unpack(node: &Node, dir: &Path) -> Result<(), Error> {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("package.json"),
        json!({"name":node.package_name(),"version":node.version}).to_string(),
    )
    .unwrap();
    Ok(())
}

fn save(arb: &Arborist, root: &Value, old: Option<&Tree>) -> Tree {
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    let t = arb
        .build_ideal_tree_at(root.clone(), old, &[], source)
        .unwrap();
    fs::write(
        arb.path.join("package-lock.json"),
        t.lockfile().unwrap().to_string(),
    )
    .unwrap();
    arb.reify_incremental(t, Default::default(), unpack)
        .unwrap();
    arb.load_virtual_for_install().unwrap()
}
fn bar(t: &Tree) -> Option<&Node> {
    let repaired = t.inventory.get("node_modules/foo").unwrap();
    let edge = repaired.edges_out.get("bar")?;
    assert!(t.edge_valid(edge));
    t.inventory.get(edge.to.as_deref().unwrap())
}
fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn dependency_and_provenance() {
    let t = Arborist::build_ideal_tree(project(Some("^1.0.0")), source).unwrap();
    let repaired = t.inventory.get("node_modules/foo").unwrap();
    assert_eq!(bar(&t).unwrap().version.as_deref(), Some("1.2.3"));
    assert_eq!(
        repaired.package["packageExtensionsApplied"],
        json!({"selector":"foo@1","dependencies":["bar"]})
    );
    let why = repaired.explain_edge(&repaired.edges_out["bar"], None, None);
    assert_eq!(
        why["packageExtensions"],
        json!({"selector":"foo@1","field":"dependencies"})
    );
}

#[test]
fn existing_edge_has_no_provenance() {
    let t = Arborist::build_ideal_tree(project(Some("^1.0.0")), |edge| {
        let mut v = source(edge)?;
        if edge.name == "foo" {
            v["dependencies"] = json!({"baz":"1.0.0"})
        }
        Ok(v)
    })
    .unwrap();
    let repaired = t.inventory.get("node_modules/foo").unwrap();
    for name in ["bar", "baz"] {
        let why = repaired.explain_edge(&repaired.edges_out[name], None, None);
        assert_eq!(why.get("packageExtensions").is_some(), name == "bar");
    }
}
#[test]
fn overrides() {
    let dir = tempfile::tempdir().unwrap();
    let mut pkg = project(Some("^1.0.0"));
    pkg["overrides"] = json!({"bar":"1.0.0"});
    let arb = Arborist::new(dir.path());
    let t = save(&arb, &pkg, None);
    assert_eq!(bar(&t).unwrap().version.as_deref(), Some("1.0.0"));
    pkg["overrides"]["bar"] = json!("1.2.3");
    let t = save(&arb, &pkg, None);
    assert_eq!(bar(&t).unwrap().version.as_deref(), Some("1.2.3"));
}
#[test]
fn name_only() {
    let mut pkg = project(None);
    pkg["packageExtensions"] = json!({"foo":{"dependencies":{"bar":"^1"}}});
    assert!(bar(&Arborist::build_ideal_tree(pkg, source).unwrap()).is_some());
}
#[test]
fn invalid_rules() {
    for (rules, code) in [
        (json!({"foo":{},"foo@1":{}}), "EEXTENSIONCONFLICT"),
        (json!({"foo@latest":{}}), "EEXTENSIONSELECTOR"),
        (
            json!({"foo":{"dependencies":{"bar":"1"}}}),
            "EEXTENSIONDUPDEP",
        ),
    ] {
        let mut pkg = project(None);
        pkg["packageExtensions"] = rules;
        let err = Arborist::build_ideal_tree(pkg, |edge| {
            let mut v = source(edge)?;
            if edge.name == "foo" {
                v["dependencies"] = json!({"bar":"2"})
            }
            Ok(v)
        })
        .err()
        .unwrap();
        assert_eq!(err.code, code);
    }
}
#[test]
fn root_policy_only() {
    let t = Arborist::build_ideal_tree(project(None), |edge| {
        let mut v = source(edge)?;
        v["packageExtensions"] = json!({"foo":{"dependencies":{"bar":"^1"}}});
        v["packageExtensionsApplied"] = json!({"selector":"untrusted"});
        Ok(v)
    })
    .unwrap();
    assert!(bar(&t).is_none());
    assert!(t
        .inventory
        .get("node_modules/foo")
        .unwrap()
        .package
        .get("packageExtensionsApplied")
        .is_none());
}

#[test]
fn all_strategies() {
    for strategy in [
        InstallStrategy::Hoisted,
        InstallStrategy::Nested,
        InstallStrategy::Shallow,
        // Physical linked layouts require directory symlink privileges.
        // The logical strategy is also covered on Windows by linked_graph.
        #[cfg(unix)]
        InstallStrategy::Linked,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let arb = Arborist::new(dir.path()).with_install_strategy(strategy);
        let pkg = project(Some("^1.0.0"));
        let t = save(&arb, &pkg, None);
        assert_eq!(bar(&t).unwrap().version.as_deref(), Some("1.2.3"));
        let public = read(&dir.path().join("package-lock.json"));
        assert_eq!(public["lockfileVersion"], 4);
        assert_eq!(
            public["packages"][""]["packageExtensionsHash"],
            canonical_hash(&pkg["packageExtensions"]).unwrap()
        );
        let repaired = &public["packages"]["node_modules/foo"];
        assert_eq!(
            repaired["packageExtensionsApplied"],
            json!({"selector":"foo@1","dependencies":["bar"]})
        );
        assert_eq!(repaired["dependencies"], json!({"bar":"^1.0.0"}));
        assert_eq!(
            repaired["packageExtensionsApplied"],
            t.inventory.get("node_modules/foo").unwrap().package["packageExtensionsApplied"]
        );
        let installed = read(&dir.path().join("node_modules/foo/package.json"));
        assert!(installed.get("dependencies").is_none());
        let hidden = read(&dir.path().join("node_modules/.package-lock.json"));
        assert_eq!(hidden["lockfileVersion"], 3);
        arb.reify(unpack).unwrap();
        assert_eq!(public, read(&dir.path().join("package-lock.json")));
    }
}
#[test]
fn changed_rules_refresh_only_the_affected_graph() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let mut lock = None;
    for (range, version) in [
        (None, None),
        (Some("^1.0.0"), Some("1.2.3")),
        (Some("^2.0.0"), Some("2.0.0")),
        (None, None),
    ] {
        let tree = save(&arb, &project(range), lock.as_ref());
        assert_eq!(bar(&tree).and_then(|n| n.version.as_deref()), version);
        let saved = read(&dir.path().join("package-lock.json"));
        assert_eq!(saved["lockfileVersion"], if lock.is_none() { 3 } else { 4 });
        let packages = &saved["packages"];
        assert_eq!(packages.get("node_modules/bar").is_some(), range.is_some());
        assert_eq!(
            packages[""].get("packageExtensionsHash").is_some(),
            range.is_some()
        );
        assert_eq!(
            packages["node_modules/foo"]
                .get("packageExtensionsApplied")
                .is_some(),
            range.is_some()
        );
        lock = Some(tree);
    }
}
#[test]
fn frozen_validation() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    save(&arb, &project(Some("^1.0.0")), None);
    let path = dir.path().join("package-lock.json");
    let mut lock = read(&path);
    lock["packages"]["node_modules/foo"]["dependencies"]["bar"] = json!("*");
    fs::write(&path, lock.to_string()).unwrap();
    assert_eq!(arb.reify(unpack).err().unwrap().code, "EUSAGE");
    lock["lockfileVersion"] = json!(5);
    fs::write(&path, lock.to_string()).unwrap();
    assert_eq!(arb.load_virtual().err().unwrap().code, "ELOCKFILEVERSION");
    assert_eq!(
        Shrinkwrap::load(dir.path()).unwrap_err().code,
        "ELOCKFILEVERSION"
    );
}

#[test]
fn workspace_warnings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"root","workspaces":["packages/*"],"packageExtensions":{"ws":{"dependencies":{"bar":"^1.0.0"}}}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    for name in ["ws", "other-ws", "a", "b"] {
        let dir = root.join("packages").join(name);
        fs::create_dir_all(&dir).unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if name == "ws" {
            pkg["packageExtensions"] = json!({"other":{"dependencies":{"x":"^1"}}})
        }
        if name == "a" {
            fs::write(dir.join(".npm-extension.cjs"), "throw Error('not loaded')").unwrap();
        }
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let tree = Arborist::new(root)
        .build_ideal_tree_at(project, None, &[], |_| {
            panic!("workspace members must not be extended")
        })
        .unwrap();
    assert!(!tree
        .inventory
        .get("packages/ws")
        .unwrap()
        .edges_out
        .contains_key("bar"));
    let warnings = tree.workspace_extension_warnings(root);
    for expected in [
        "workspace package ws@1.0.0",
        "in workspace ws is ignored",
        "\".npm-extension\" in workspace a is ignored",
    ] {
        assert_eq!(
            warnings.iter().filter(|w| w.contains(expected)).count(),
            1,
            "{warnings:?}"
        );
    }
    assert_eq!(warnings.len(), 3);
}

#[test]
fn absent_javascript_extension() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    save(&arb, &project(None), None);
    let lock = read(&tmp.path().join("package-lock.json"));
    assert!(lock["packages"][""].get("npmExtensionHash").is_none());
    assert!(lock["packages"]["node_modules/foo"]
        .get("dependencies")
        .is_none());
}

// npm/cli 7acc3775 build-ideal-tree.js #warnWorkspacePackageExtensions
// followed by #warnWorkspaceNpmExtension. The target name is its folder.
#[test]
fn workspace_warnings_use_physical_names_and_empty_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = root.join("packages/dir");
    fs::create_dir_all(&first).unwrap();
    fs::write(first.join(".npm-extension.cjs"), "throw Error()").unwrap();
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{
                "name":"root",
                "workspaces":["packages/*"],
                "packageExtensions":{"other":{},"@scope/actual":{}}
            },
            "packages/dir":{"name":"@scope/actual","packageExtensions":{}},
            "packages/other":{"name":"unversioned","packageExtensions":{}},
            "node_modules/@scope/actual":{"link":true,"resolved":"packages/dir"},
            "node_modules/unversioned":{"link":true,"resolved":"packages/other"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let warnings = tree.workspace_extension_warnings(root);
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    for warning in &warnings[..3] {
        assert!(warning.starts_with("packageExtensions "));
    }
    let messages = warnings[..3].join("\n");
    assert!(messages.contains("workspace dir is ignored"));
    assert!(messages.contains("workspace package other@;"));
    assert_eq!(
        warnings[3],
        "npm-extension \".npm-extension\" in workspace dir is ignored; \
         it is only honored at the workspace root"
    );
}
