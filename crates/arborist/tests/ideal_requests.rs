//! Ports of npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Use the fixture manifests and inspect the returned graph before reification.
use modpkg_arborist::{Arborist, Edge, EdgeType, Error, Flags};
use serde_json::{json, Value};

const MISSING: &str = "@isaacs/this-does-not-exist-at-all";
const NOT_FOUND: &str = "@isaacs/testing-prod-dep-metadata-missing";
const NO_TARGET: &str = "@isaacs/prod-dep-enotarget";

fn registry(edge: &Edge) -> Result<Value, Error> {
    let name = &edge.name;
    match name.as_str() {
        "tap" => {
            assert_eq!(edge.spec, "9999.0000.9999");
            Err(Error::new("ETARGET", "no matching version"))
        }
        MISSING => Err(Error::new("E404", "not found")),
        NOT_FOUND => Ok(json!({"name":name,"version":"1.0.0","dependencies":{(MISSING):"*"}})),
        NO_TARGET => {
            Ok(json!({"name":name,"version":"1.0.0","dependencies":{"tap":"9999.0000.9999"}}))
        }
        "abbrev" => Ok(
            json!({"name":name,"version":"1.1.1","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"}),
        ),
        _ => panic!("unexpected {name}"),
    }
}

#[test]
fn optional_dependency_failures() {
    for (dep, spec, child, code) in [
        ("abbrev", "^1.1.1", "abbrev", None),
        ("tap", "9999.0000.9999", "tap", Some("ETARGET")),
        (MISSING, "*", MISSING, Some("E404")),
        (NO_TARGET, "", "tap", Some("ETARGET")),
        (NOT_FOUND, "*", MISSING, Some("E404")),
    ] {
        let tree =
            Arborist::build_ideal_tree(json!({"optionalDependencies":{(dep):spec}}), registry)
                .unwrap();
        let parent = if dep == child {
            String::new()
        } else {
            format!("node_modules/{dep}")
        };
        let loc = if dep == child {
            format!("node_modules/{child}")
        } else {
            format!("{parent}/node_modules/{child}")
        };
        let root_edge = &tree.root().unwrap().edges_out[dep];
        assert_eq!(root_edge.kind, EdgeType::Optional);
        let edge = &tree.inventory.get(&parent).unwrap().edges_out[child];
        assert_eq!(edge.to.as_deref(), Some(loc.as_str()));
        if dep != child {
            assert_eq!(edge.kind, EdgeType::Prod);
            assert_eq!(root_edge.to.as_deref(), Some(parent.as_str()));
            assert!(tree.inventory.get(&parent).unwrap().inert());
        }
        let node = tree.inventory.get(&loc).unwrap();
        assert_eq!(node.name, child);
        assert_eq!(node.inert(), code.is_some());
        assert!(tree.calc_dep_flags(Flags::default())[loc.as_str()].optional);
        assert_eq!(node.errors.first().map(|e| e.code), code);
        if code.is_none() {
            assert_eq!(node.version.as_deref(), Some("1.1.1"));
            assert_eq!(
                node.package["resolved"],
                "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"
            );
        }
    }
}

#[test]
fn production_dependency_failures() {
    for (dep, spec, code) in [("tap", "9999.0000.9999", "ETARGET"), (MISSING, "*", "E404")] {
        let err =
            Arborist::build_ideal_tree(json!({"dependencies":{(dep):spec}}), registry).unwrap_err();
        assert_eq!(err.code, code);
    }
}

#[test]
fn dev_engines_are_not_lock_metadata() {
    let tree = Arborist::build_ideal_tree(
        json!({"name":"empty-update","devEngines":{"runtime":{"name":"node"}}}),
        |_| panic!("empty project"),
    )
    .unwrap();
    assert_eq!(
        tree.lockfile_v3().unwrap(),
        json!({"name":"empty-update","lockfileVersion":3,"requires":true,"packages":{"":{"name":"empty-update"}}})
    );
}

fn put(dir: &std::path::Path, loc: &str, pkg: Value) {
    let path = dir.join(loc);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn malformed_project_json() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"name":"malformed-json","devDependencies":{"abbrev":"^1.0.0",}}"#,
    )
    .unwrap();
    let err = Arborist::new(dir.path())
        .build_ideal_tree_from_disk(&[], |_| panic!("invalid project fetched metadata"))
        .unwrap_err();
    assert_eq!(err.code, "EJSONPARSE");
}

#[test]
fn missing_dep_does_not_upgrade_existing() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    put(
        path,
        "",
        json!({"dependencies":{"mkdirp":"1","once":"^1.3.3"}}),
    );
    put(
        path,
        "node_modules/once",
        json!({"name":"once","version":"1.3.3","dependencies":{"wrappy":"1"}}),
    );
    put(
        path,
        "node_modules/wrappy",
        json!({"name":"wrappy","version":"1.0.1"}),
    );
    let tree=Arborist::new(path).build_ideal_tree_from_disk(&[],|edge|{
 assert_eq!(edge.name,"mkdirp");
 assert_eq!(edge.spec,"1");
 Ok(json!({"name":"mkdirp","version":"1.0.4","resolved":"https://registry.npmjs.org/mkdirp/-/mkdirp-1.0.4.tgz"}))
 }).unwrap();
    assert_eq!(tree.inventory.iter().len(), 4);
    for (name, v) in [("mkdirp", "1.0.4"), ("once", "1.3.3"), ("wrappy", "1.0.1")] {
        let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
        assert_eq!(node.version.as_deref(), Some(v));
        assert_eq!(node.edges_in.len(), 1);
    }
    assert_eq!(
        tree.inventory.get("node_modules/once").unwrap().edges_out["wrappy"]
            .to
            .as_deref(),
        Some("node_modules/wrappy")
    );
}

#[test]
fn exposes_named_requests() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "", json!({"name":"simple","version":"2.0.0"}));
    let tree = Arborist::new(dir.path())
        .build_ideal_tree_from_disk(&["abbrev".into()], registry)
        .unwrap();
    assert_eq!(
        tree.explicit_requests.iter().collect::<Vec<_>>(),
        ["abbrev"]
    );
    assert!(tree.inventory.get("node_modules/abbrev").is_some());
}

#[test]
fn remove_actual_dep_without_manifest() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "node_modules/foo",
        json!({"name":"foo","version":"1.2.3"}),
    );
    let arb = Arborist::new(dir.path()).with_removal("foo");
    let tree = arb
        .build_ideal_tree_from_disk(&[], |_| panic!("remove needs no fetch"))
        .unwrap();
    assert!(tree.inventory.get("node_modules/foo").is_none());
    assert!(dir.path().join("node_modules/foo/package.json").is_file());
}

#[test]
fn remove_rejects_versioned_names() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "node_modules/foo",
        json!({"name":"foo","version":"1.2.3"}),
    );
    for (arg, hint) in [
        ("foo@1.2.3", "foo"),
        ("foo@next", "foo"),
        ("foo@^1.0.0", "foo"),
        ("foo@>=2.0.0", "foo"),
        ("foo@2", "foo"),
        ("@scope/foo@1.2.3", "@scope/foo"),
        ("./foo", "<pkg>"),
    ] {
        let err = Arborist::new(dir.path())
            .with_removal(arg)
            .build_ideal_tree_from_disk(&[], |_| panic!("invalid request"))
            .unwrap_err();
        assert_eq!(err.code, "ERMARGS");
        assert!(err.message.contains(&format!("npm rm {hint}")));
    }
}

#[test]
fn nested_bundle_override_cannot_escape() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","dependencies":{"dep":"1.0.0"},"overrides":{"bar":"2.0.0"}});
    let tree=Arborist::new(dir.path()).build_ideal_tree_with_bundles(root,None,&[],|edge|{
 assert_eq!(edge.name,"dep");
 Ok(json!({"name":"dep","version":"1.0.0","dependencies":{"bar":"1.0.0"},"bundleDependencies":["bar"]}))
 },|_,path|{
 put(path,"node_modules/bar",json!({"name":"bar","version":"1.0.0"}));
 Ok(())
 }).unwrap();
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["dep"]));
    assert!(tree.inventory.get("node_modules/bar").is_none());
    assert_eq!(
        tree.inventory
            .get("node_modules/dep/node_modules/bar")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
}

#[test]
fn shared_production_path_keeps_transitive_failure_fatal() {
    let root = json!({"dependencies":{"z":"*"},"optionalDependencies":{(NOT_FOUND):"*"}});
    let err = Arborist::build_ideal_tree(root, |edge| {
        if edge.name == "z" {
            Ok(json!({"name":"z","version":"1.0.0","dependencies":{(NOT_FOUND):"*"}}))
        } else {
            registry(edge)
        }
    })
    .unwrap_err();
    assert_eq!(err.code, "E404");
}

#[test]
fn duplicated_metadep_with_same_name_as_project() {
    let name = "test-root-matches-metadep";
    let x = format!("{name}-x");
    let y = format!("{name}-y");
    let deps = json!({(&x):"1.0.0",(&y):"1.0.0"});
    let root = json!({"name":name,"version":"1.0.1","dependencies":deps});
    let tree=Arborist::build_ideal_tree(root,|edge|{
 let pkg=&edge.name;let v=&edge.spec;
 let children=if pkg==name{deps.clone()}else{json!({(name):if pkg==&x{"1.0.0"}else{"1.0.1"}})};
 Ok(json!({"name":pkg,"version":v,"dependencies":children,"resolved":format!("https://registry.npmjs.org/{pkg}/-/{pkg}-{v}.tgz")}))
 }).unwrap();
    assert_eq!(tree.inventory.iter().len(), 5);
    for (parent, dep, version) in [
        (&x, format!("node_modules/{name}"), "1.0.0"),
        (&y, format!("node_modules/{y}/node_modules/{name}"), "1.0.1"),
    ] {
        let provider = tree.inventory.get(&dep).unwrap();
        assert_eq!(provider.version.as_deref(), Some(version));
        assert_eq!(provider.edges_in.len(), 1);
        for target in [&x, &y] {
            assert_eq!(
                provider.edges_out[target].to,
                tree.root().unwrap().edges_out[target].to
            );
        }
        assert_eq!(
            tree.inventory
                .get(&format!("node_modules/{parent}"))
                .unwrap()
                .edges_out[name]
                .to
                .as_deref(),
            Some(dep.as_str())
        );
    }
}

#[test]
fn manifest_updates_do_not_write_back_or_mutate_reused_locks() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"simple","dependencies":{"abbrev":"1","other":"1"}});
    let lock = json!({"name":"simple","lockfileVersion":3,"requires":true,"packages":{"":root,"node_modules/abbrev":{"version":"1.1.1"},"node_modules/other":{"version":"1.0.0"}}});
    let path = dir.path().join("package-lock.json");
    put(dir.path(), "", root.clone());
    std::fs::write(&path, lock.to_string()).unwrap();
    let arb = Arborist::new(dir.path()).with_removal("other");
    let tree = arb
        .build_ideal_tree_from_disk(&[], |_| panic!("abbrev must remain pinned"))
        .unwrap();
    assert!(tree.inventory.get("node_modules/other").is_none());
    assert_eq!(
        tree.inventory
            .get("node_modules/abbrev")
            .unwrap()
            .version
            .as_deref(),
        Some("1.1.1")
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), lock.to_string());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("package.json")).unwrap(),
        root.to_string()
    );
}
