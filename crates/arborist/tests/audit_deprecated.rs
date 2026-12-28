//! npm/cli workspaces/arborist/test/arborist/audit.js:30,41,52,69,122 (ISC).
//! All inputs are local copies or projections of the pinned test fixtures.
use modpkg_arborist::{
    audit_report::{AuditReport, RootFix},
    Arborist, Tree,
};
use modpkg_node_semver::satisfies;
use modpkg_npm_pick_manifest::pick_manifest;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn prepare(root: &Path) -> (Arborist, Value, Value) {
    fs::create_dir_all(root).unwrap();
    // deprecated-dep shares the v1 lock used by build-ideal-tree.js.
    let lock = include_str!("fixtures/ideal-audit-lock.json");
    let pkg = json!({"dependencies":{"mkdirp":"^0.5.1 <0.5.4"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock).unwrap();

    // registry-mocks/content/{mkdirp,minimist}.min.json, retaining all
    // versions, tags, dependency declarations and deprecation markers.
    let data = include_str!("fixtures/audit-deprecated-registry.json");
    let registry: Value = serde_json::from_str(data).unwrap();
    let data = include_str!("fixtures/audit-deprecated-bulk.json");
    let bulk = serde_json::from_str(data).unwrap();
    (Arborist::new(root), bulk, registry)
}

fn project(root: &Path, fix: bool) -> (Arborist, Tree, Value, Value) {
    let (arb, response, registry) = prepare(root);
    let tree = arb.load_audit_tree(fix).unwrap();
    let report = AuditReport::new(&tree, &[]);
    // audit-nyc-mkdirp/advisory-bulk.json is the grouped projection of
    // all 13 records in the legacy audit.json used with convert: true.
    let bulk = report
        .request::<()>(|payload| {
            assert_eq!(
                json!(payload),
                json!({"mkdirp":["0.5.1"],"minimist":["0.0.8"]})
            );
            Ok(response)
        })
        .unwrap()
        .unwrap();

    (arb, tree, bulk, registry)
}

fn calculate(tree: &Tree, bulk: &Value, registry: &Value) -> Value {
    let result = AuditReport::new(tree, &[])
        .calculate(bulk, 0, |name| {
            let pack = registry.get(name).expect("unexpected package request");
            Ok(Some(pack.clone()))
        })
        .unwrap();
    assert!(result.top_vulns.is_empty());
    result.json
}

#[test]
fn audit_finds_the_bad_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_, tree, bulk, registry) = project(root, false);
    let result = calculate(&tree, &bulk, &registry);
    let records = result["vulnerabilities"].as_object().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.contains_key("minimist"));
    assert!(records.contains_key("mkdirp"));
    let after = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(after, include_str!("fixtures/ideal-audit-lock.json"));
    assert!(!root.join("node_modules").exists());
}

#[test]
fn no_package_lock_finds_no_bad_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (arb, bulk, registry) = prepare(root);
    let fresh = arb
        .build_unlocked_audit_tree(|edge| {
            let package = &registry[&edge.name];
            let options = Default::default();
            Ok(pick_manifest(package, &edge.spec, &options).unwrap())
        })
        .unwrap();
    let payload = AuditReport::new(&fresh, &[]);
    assert_eq!(
        json!(payload.prepare_bulk_data()),
        json!({"mkdirp":["0.5.3"],"minimist":["1.2.5"]})
    );
    let result = calculate(&fresh, &bulk, &registry);
    assert_eq!(result["vulnerabilities"], json!({}));
    let after = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(after, include_str!("fixtures/ideal-audit-lock.json"));
    assert!(!root.join("node_modules").exists());
}

#[test]
fn audit_fix_reifies_out_the_bad_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "tap-testdir-audit-audit-fix-reifies-out-the-bad-deps";
    let root = tmp.path().join(name);
    let (arb, tree, bulk, registry) = project(&root, true);
    let result = calculate(&tree, &bulk, &registry);
    let record = &result["vulnerabilities"]["mkdirp"];
    let range = record["range"].as_str().unwrap();
    let eligible = registry["mkdirp"]["versions"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .filter(|version| !satisfies(version, range))
        .collect::<Vec<_>>();
    let fix = RootFix {
        name: "mkdirp",
        range,
        eligible: &eligible,
    };
    let ideal = arb
        .build_audit_update(
            &tree,
            fix,
            false,
            |edge| {
                let pack = &registry[&edge.name];
                Ok(pick_manifest(pack, &edge.spec, &Default::default()).unwrap())
            },
            |heading, message| panic!("{heading}: {message}"),
        )
        .unwrap();
    let installed = install_manifests(&arb, ideal);
    let actual = arb.load_actual().unwrap();
    for key in ["node_modules/mkdirp", "node_modules/minimist"] {
        let node = actual.inventory.get(key).unwrap();
        let expected = installed.inventory.get(key).unwrap();
        assert_eq!(node.version(), expected.version());
    }
    let data = include_str!("fixtures/audit-deprecated-tree.json");
    let expected: Value = serde_json::from_str(data).unwrap();
    let base = Path::new("{CWD}/test/arborist").join(name);
    assert_eq!(installed.printable(&base), expected);
    let after = calculate(&installed, &bulk, &registry);
    assert_eq!(after["vulnerabilities"], json!({}));
}

fn install_manifests(arb: &Arborist, ideal: Tree) -> Tree {
    let (installed, unchanged) = arb
        .reify_incremental(ideal, Default::default(), |node, dir| {
            fs::create_dir_all(dir).unwrap();
            let data = node.package.to_string();
            fs::write(dir.join("package.json"), data).unwrap();
            Ok(())
        })
        .unwrap();
    assert!(!unchanged);
    installed
}

// Reproduce the saved state after adding mkdirp@0.5.0 to each workspace.
// The saved range is wider than the installed version. Keep both distinct.
fn workspace_project(root: &Path) -> (Value, Value) {
    let data = include_str!("fixtures/audit-deprecated-registry.json");
    let registry: Value = serde_json::from_str(data).unwrap();
    let pkg = json!({"workspaces":["packages/*"],"dependencies":{"mkdirp":"1"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for name in ["a", "b"] {
        let dir = root.join("packages").join(name);
        fs::create_dir_all(&dir).unwrap();
        let manifest = json!({
            "name":name,"version":"1.2.3","dependencies":{"mkdirp":"^0.5.0"}
        });
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let arb = Arborist::new(root);
    let tree = arb
        .build_ideal_tree_at(pkg, None, &[], |edge| {
            let request = match edge.from.as_str() {
                "packages/a" | "packages/b" => "0.5.0",
                _ => edge.spec.as_str(),
            };
            let pack = &registry[&edge.name];
            Ok(pick_manifest(pack, request, &Default::default()).unwrap())
        })
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    install_manifests(&arb, tree);
    let bulk = include_str!("fixtures/audit-deprecated-bulk.json");
    (registry, serde_json::from_str(bulk).unwrap())
}

fn workspace_records(
    arb: &Arborist,
    tree: &Tree,
    selected: &[&str],
    registry: &Value,
    bulk: &Value,
) -> Value {
    let warn = |_: &str, message: &str| panic!("{message}");
    let enabled = !selected.is_empty();
    let options = Default::default();
    let report = arb.workspace_audit_report(tree, options, selected, enabled, warn);
    let summary = report
        .calculate(bulk, 0, |name| {
            let value = registry.get(name).expect("unknown fixture");
            Ok(Some(value.clone()))
        })
        .unwrap();
    summary.json["vulnerabilities"].clone()
}

#[test]
fn audit_in_a_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (registry, bulk) = workspace_project(root);
    let arb = Arborist::new(root);
    let tree = arb.load_audit_tree(false).unwrap();
    let a = workspace_records(&arb, &tree, &["a"], &registry, &bulk);
    assert_eq!(
        a["mkdirp"]["nodes"],
        json!(["packages/a/node_modules/mkdirp"])
    );
    assert_eq!(a["minimist"]["nodes"], json!(["node_modules/minimist"]));

    let tree = arb.load_audit_tree(true).unwrap();
    let b = workspace_records(&arb, &tree, &["b"], &registry, &bulk);
    let member = tree.inventory.get("packages/b").unwrap().package.clone();
    let arb = arb.with_workspace_manifest("packages/b", member).unwrap();
    let project = tree.root().unwrap().package.clone();
    let updates: Vec<_> = b
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, record)| record["isDirect"] == true)
        .map(|(name, _)| name.clone())
        .collect();
    assert_eq!(updates, ["mkdirp"]);
    let ideal = arb
        .build_ideal_tree_at(project, Some(&tree), &updates, |edge| {
            let pack = &registry[&edge.name];
            let options = modpkg_npm_pick_manifest::Options {
                avoid: b[&edge.name]["range"].as_str().map(str::to_owned),
                ..Default::default()
            };
            Ok(pick_manifest(pack, &edge.spec, &options).unwrap())
        })
        .unwrap();
    let fixed = install_manifests(&arb, ideal);
    let actual = arb.load_actual().unwrap();
    for (member, version) in [("a", "0.5.0"), ("b", "0.5.5")] {
        let loc = format!("packages/{member}/node_modules/mkdirp");
        assert_eq!(fixed.inventory.get(&loc).unwrap().version(), version);
        assert_eq!(actual.inventory.get(&loc).unwrap().version(), version);
    }
    let repaired = workspace_records(&arb, &fixed, &["b"], &registry, &bulk);
    assert_eq!(repaired, json!({}));
    let untouched = workspace_records(&arb, &fixed, &["a"], &registry, &bulk);
    assert_eq!(untouched["mkdirp"]["nodes"], a["mkdirp"]["nodes"]);
}

#[test]
fn audit_with_workspaces_disabled() {
    let tmp = tempfile::tempdir().unwrap();
    let (registry, bulk) = workspace_project(tmp.path());
    let arb = Arborist::new(tmp.path());
    let tree = arb.load_audit_tree(false).unwrap();
    let records = workspace_records(&arb, &tree, &[], &registry, &bulk);
    assert!(records.get("mkdirp").is_none());
    assert!(records.get("minimist").is_none());
}
