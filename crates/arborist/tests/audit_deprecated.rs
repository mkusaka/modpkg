//! npm/cli workspaces/arborist/test/arborist/audit.js:30,52 (ISC).
//! All inputs are local copies or projections of the pinned test fixtures.
use modpkg_arborist::{
    audit_report::{AuditReport, RootFix},
    Arborist, Tree,
};
use modpkg_node_semver::satisfies;
use modpkg_npm_pick_manifest::pick_manifest;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn project(root: &Path, fix: bool) -> (Arborist, Tree, Value, Value) {
    fs::create_dir_all(root).unwrap();
    // deprecated-dep shares the v1 lock used by build-ideal-tree.js.
    let lock = include_str!("fixtures/ideal-audit-lock.json");
    let pkg = json!({"dependencies":{"mkdirp":"^0.5.1 <0.5.4"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock).unwrap();
    let arb = Arborist::new(root);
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
            let data = include_str!("fixtures/audit-deprecated-bulk.json");
            Ok(serde_json::from_str(data).unwrap())
        })
        .unwrap()
        .unwrap();

    // registry-mocks/content/{mkdirp,minimist}.min.json, retaining all
    // versions, tags, dependency declarations and deprecation markers.
    let data = include_str!("fixtures/audit-deprecated-registry.json");
    let registry: Value = serde_json::from_str(data).unwrap();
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
    let (installed, unchanged) = arb
        .reify_incremental(ideal, Default::default(), |node, dir| {
            fs::create_dir_all(dir).unwrap();
            let data = node.package.to_string();
            fs::write(dir.join("package.json"), data).unwrap();
            Ok(())
        })
        .unwrap();
    assert!(!unchanged);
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
