//! Request-set ports from npm/cli workspaces/arborist/test/arborist/reify.js.
//! All names, versions and response records are synthetic and local.
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport, PackageDetail, Repair},
    Arborist, InstallStrategy, Tree,
};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, path::Path};

fn write(dir: &Path, package: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), package.to_string()).unwrap();
}

fn build(arb: &Arborist, root: &Path, manifest: Value) -> Tree {
    write(root, &manifest);
    arb.build_ideal_tree_at(manifest, None, &[], |edge| {
        assert!(matches!(edge.name.as_str(), "fixture-a" | "fixture-b"));
        assert_eq!(edge.spec, "1.0.0");
        let name = &edge.name;
        let pin = modpkg_ssri::from_data(name.as_bytes(), "sha512").unwrap();
        Ok(json!({
            "name":name,"version":"1.0.0","integrity":pin.to_string(),
            "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")
        }))
    })
    .unwrap()
}

fn install(arb: &Arborist, ideal: Tree) -> Tree {
    let (installed, unchanged) = arb
        .reify_incremental(ideal, Default::default(), |node, dest| {
            assert_eq!(node.name, "fixture-a");
            write(dest, &json!({"name":node.name,"version":"1.0.0"}));
            Ok(())
        })
        .unwrap();
    assert!(!unchanged);
    installed
}

fn check_request(report: &AuditReport<'_>) {
    let response = report
        .request::<()>(|payload| {
            assert_eq!(json!(payload), json!({"fixture-a":["1.0.0"]}));
            let entry = json!([{
                "id":1,"title":"Fixture","url":"https://example.invalid/1",
                "severity":"low","vulnerable_versions":"1.0.0"
            }]);
            Ok(json!({"fixture-a":entry,"fixture-b":entry}))
        })
        .unwrap()
        .unwrap();
    let repair = Repair::Update {
        name: "fixture-a",
        version: "1.0.1",
        major: false,
    };
    let details = [PackageDetail::repair("fixture-a", repair)];
    let result = report.report_with_details(&response, 0, &details).unwrap();
    let records = &result.json["vulnerabilities"];
    assert!(records.get("fixture-b").is_none());
    let nodes = json!(["node_modules/fixture-a"]);
    assert_eq!(records["fixture-a"]["nodes"], nodes);
    let record = &records["fixture-a"];
    assert_eq!(record["severity"], "low");
    assert_eq!(record["name"], "fixture-a");
    assert_eq!(record["range"], "1.0.0");
    assert_eq!(
        record["fixAvailable"],
        json!({"name":"fixture-a","version":"1.0.1","isSemVerMajor":false})
    );
    assert_eq!(
        record["via"],
        json!([{
            "source":1,"name":"fixture-a","dependency":"fixture-a",
            "title":"Fixture","url":"https://example.invalid/1",
            "severity":"low","range":"1.0.0"
        }])
    );
}

// reify.js:226. A store layout is not the queryable inventory.
#[test]
fn linked_install_reports_the_logical_dependency() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path()).with_install_strategy(InstallStrategy::Linked);
    let root = tmp.path();
    let pkg = json!({"name":"root","dependencies":{"fixture-a":"1.0.0"}});
    let ideal = build(&arb, root, pkg);
    let lock = ideal.lockfile_v3().unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let tree = arb.load_virtual().unwrap();
    arb.preview_ideal(&tree, Default::default()).unwrap();
    assert!(!root.join("node_modules").exists());
    let layout = tree
        .isolated_tree_at(tmp.path(), Default::default(), &Default::default())
        .unwrap();
    let stored = layout
        .packages
        .iter()
        .any(|(path, source)| source == "node_modules/fixture-a" && path != source);
    assert!(stored);
    let report = AuditReport::for_install(&arb, &tree, AuditOptions::default());
    assert_eq!(
        report.prepare_bulk_data(),
        AuditReport::new(&tree, &[]).prepare_bulk_data()
    );
    check_request(&report);

    let installed = install(&arb, tree);
    let link = root.join("node_modules/fixture-a");
    let base = root.canonicalize().unwrap();
    assert_ne!(
        link.canonicalize().unwrap(),
        base.join("node_modules/fixture-a")
    );
    assert!(link.join("package.json").is_file());
    check_request(&AuditReport::for_install(
        &arb,
        &installed,
        Default::default(),
    ));
}

// reify.js:2584. The ideal tree still has both workspace closures.
#[test]
fn workspace_install_reports_only_the_selected_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["a", "b"] {
        let pkg = json!({
            "name":name,"version":"1.2.3",
            "dependencies":{(format!("fixture-{name}")):"1.0.0"}
        });
        write(&root.join("packages").join(name), &pkg);
    }
    let arb = Arborist::new(root);
    let pkg = json!({"name":"root","workspaces":["packages/*"]});
    let tree = build(&arb, root, pkg);
    assert_eq!(
        json!(AuditReport::new(&tree, &[]).prepare_bulk_data()),
        json!({"fixture-a":["1.0.0"],"fixture-b":["1.0.0"]})
    );
    let mut selected: HashSet<String> = tree
        .workspace_dependency_set(&["a"], false, |_, warning| panic!("{warning}"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    selected.insert("node_modules/a".into());
    let arb = arb.with_frozen_locations(selected);
    check_request(&AuditReport::for_install(&arb, &tree, Default::default()));

    let installed = install(&arb, tree);
    check_request(&AuditReport::for_install(
        &arb,
        &installed,
        Default::default(),
    ));
    assert_eq!(
        root.join("node_modules/a").canonicalize().unwrap(),
        root.join("packages/a").canonicalize().unwrap()
    );
    assert!(!root.join("node_modules/b").exists());
    assert!(!root.join("node_modules/fixture-b").exists());
    let actual = arb.load_actual().unwrap();
    check_request(&AuditReport::for_install(&arb, &actual, Default::default()));
    let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    let hidden: Value = serde_json::from_slice(&bytes).unwrap();
    let pin = modpkg_ssri::from_data(b"fixture-a", "sha512").unwrap();
    assert_eq!(
        hidden["packages"],
        json!({
            "node_modules/a":{"resolved":"packages/a","link":true},
            "packages/a":{"version":"1.2.3","dependencies":{"fixture-a":"1.0.0"}},
            "node_modules/fixture-a":{
                "version":"1.0.0","integrity":pin.to_string(),
                "resolved":"https://registry.npmjs.org/fixture-a/-/fixture-a-1.0.0.tgz"
            }
        })
    );

    // An empty selection must not fall back to a request for the entire lock.
    let empty = arb.with_frozen_locations(Default::default());
    let report = AuditReport::for_install(&empty, &installed, Default::default());
    let result = report.request::<()>(|_| panic!("unexpected request"));
    assert_eq!(result.unwrap(), None);
}
