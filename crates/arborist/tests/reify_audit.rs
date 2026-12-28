//! npm/cli 7acc37758c66, workspaces/arborist/test/arborist/reify.js:226,2584.
//! The installer receives local manifests and the audit uses pinned responses.
#[path = "support/audit_packument.rs"]
mod audit_packument;
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport},
    Arborist, InstallStrategy, Tree,
};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, path::Path};

const KIND_PIN: &str = "sha512-sUd5AnFyOPh+RW+ZIHd1FHuwM4OFvhKCPVxxhamLxWLpmv1xQ394lzRMmhLQOiMpXvnB64YRLezWaJi5xGk7Dg==";
const KIND_URL: &str = "https://registry.npmjs.org/kind-of/-/kind-of-6.0.0.tgz";

fn write(dir: &Path, package: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), package.to_string()).unwrap();
}

fn install(arb: &Arborist, ideal: Tree, expected: &str) -> Tree {
    let (installed, unchanged) = arb
        .reify_incremental(ideal, Default::default(), |node, dest| {
            assert_eq!(node.name, expected);
            write(dest, &json!({"name":node.name,"version":node.version()}));
            Ok(())
        })
        .unwrap();
    assert!(!unchanged);
    installed
}

fn calculate(report: &AuditReport<'_>, expected: Value, bulk: &Value) -> Value {
    let reply = report
        .request::<()>(|payload| {
            assert_eq!(json!(payload), expected);
            Ok(bulk.clone())
        })
        .unwrap()
        .unwrap();
    let fixture: Value = serde_json::from_str(include_str!("fixtures/audit-levels.json")).unwrap();
    let result = report
        .calculate(&reply, 0, |name| {
            let history = fixture["histories"].get(name).expect(name);
            Ok(Some(audit_packument::packument(name, history)))
        })
        .unwrap();
    result.json["vulnerabilities"].clone()
}

fn check_request(report: &AuditReport<'_>) {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/audit-outdated.json")).unwrap();
    let records = calculate(report, json!({"kind-of":["6.0.0"]}), &fixture["bulk"]);
    assert!(records.get("minimist").is_none());
    assert_eq!(records.as_object().unwrap().len(), 1);
    let record = &records["kind-of"];
    assert_eq!(record["nodes"], json!(["node_modules/kind-of"]));
    assert_eq!(record["severity"], "low");
    assert_eq!(record["name"], "kind-of");
    assert_eq!(record["range"], "6.0.0 - 6.0.2");
    assert_eq!(
        record["fixAvailable"],
        json!({"name":"kind-of","version":"6.0.3","isSemVerMajor":false})
    );
    assert_eq!(
        record["via"],
        json!([{
            "source":1490,"name":"kind-of","dependency":"kind-of",
            "title":"Validation Bypass","url":"https://npmjs.com/advisories/1490",
            "severity":"low","range":">=6.0.0 <6.0.3"
        }])
    );
}

// reify.js:226. Audit the logical inventory even for a linked lock-only preview.
#[test]
fn linked_install_reports_the_logical_dependency() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path()).with_install_strategy(InstallStrategy::Linked);
    let root = tmp.path();
    let fixtures: Value =
        serde_json::from_str(include_str!("fixtures/audit-lockfiles.json")).unwrap();
    let source = &fixtures["audit-one-vuln"];
    write(root, &source["manifest"]);
    let path = root.join("package-lock.json");
    fs::write(&path, source["lock"].to_string()).unwrap();
    let tree = arb.load_virtual().unwrap();
    arb.preview_ideal(&tree, Default::default()).unwrap();
    fs::write(path, tree.lockfile_v3().unwrap().to_string()).unwrap();
    assert!(!root.join("node_modules").exists());
    let layout = tree
        .isolated_tree_at(tmp.path(), Default::default(), &Default::default())
        .unwrap();
    let stored = layout
        .packages
        .iter()
        .any(|(path, source)| source == "node_modules/minimist" && path != source);
    assert!(stored);
    let report = AuditReport::for_install(&arb, &tree, AuditOptions::default());
    assert_eq!(
        report.prepare_bulk_data(),
        AuditReport::new(&tree, &[]).prepare_bulk_data()
    );
    let check = |report: &AuditReport<'_>| {
        let records = calculate(report, json!({"minimist":["1.0.0"]}), &source["bulk"]);
        assert!(records.get("minimist").is_some());
        assert_eq!(records, source["expected"]["vulnerabilities"]);
    };
    check(&report);
    let installed = install(&arb, tree, "minimist");
    let link = root.join("node_modules/minimist");
    assert_ne!(
        link.canonicalize().unwrap(),
        root.canonicalize().unwrap().join("node_modules/minimist")
    );
    assert!(link.join("package.json").is_file());
    check(&AuditReport::for_install(
        &arb,
        &installed,
        Default::default(),
    ));
}

// Normalize the temporary path prefix when comparing printTree's snapshot.
fn check_resulting_tree(tree: &Tree, root: &Path) {
    assert_eq!(tree.inventory.iter().len(), 4);
    let project = tree.root().unwrap();
    assert_eq!(project.name, root.file_name().unwrap().to_str().unwrap());
    assert_eq!(project.location, "");
    assert_eq!(project.edges_out.len(), 2);
    let members = project.workspaces(root).unwrap();
    assert_eq!(members.len(), 2);
    for name in ["a", "b"] {
        let edge = &project.edges_out[name];
        assert!(edge.workspace());
        assert_eq!(edge.from, "");
        assert_eq!(edge.name, name);
        assert_eq!(edge.spec, format!("file:packages/{name}"));
        assert_eq!(members[name], root.join("packages").join(name));
    }
    assert_eq!(project.edges_out["a"].to.as_deref(), Some("node_modules/a"));
    let missing = &project.edges_out["b"];
    assert!(missing.to.is_none());
    assert_eq!(tree.edge_error(missing), Some("MISSING"));
    let link = tree.inventory.get("node_modules/a").unwrap();
    let member = tree.inventory.get("packages/a").unwrap();
    assert_eq!(link.target.as_deref(), Some("packages/a"));
    assert_eq!(link.edges_in, vec![(String::new(), String::from("a"))]);
    for node in [link, member] {
        assert!(tree.is_workspace(node));
        assert_eq!(node.name, "a");
        assert_eq!(node.version(), "1.2.3");
    }
    assert_eq!(member.edges_out.len(), 1);
    let edge = &member.edges_out["kind-of"];
    assert!(edge.prod());
    assert_eq!(edge.spec, "6.0.0");
    assert_eq!(edge.to.as_deref(), Some("node_modules/kind-of"));
    let dep = tree.inventory.get("node_modules/kind-of").unwrap();
    assert_eq!(dep.name, "kind-of");
    assert_eq!(dep.version(), "6.0.0");
    assert_eq!(dep.package["resolved"], KIND_URL);
    assert_eq!(
        dep.edges_in,
        vec![(String::from("packages/a"), String::from("kind-of"))]
    );
    #[cfg(unix)]
    assert_eq!(
        fs::read_link(root.join("node_modules/a")).unwrap(),
        Path::new("../packages/a")
    );
}

// reify.js:2584. Both workspaces exist in the ideal tree, only a is installed.
#[test]
fn workspace_install_reports_only_the_selected_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (name, dependency, version) in [("a", "kind-of", "6.0.0"), ("b", "minimist", "0.0.8")] {
        let pkg = json!({
            "name":name,"version":"1.2.3","dependencies":{(dependency):version}
        });
        write(&root.join("packages").join(name), &pkg);
    }
    let arb = Arborist::new(root);
    let pkg = json!({"workspaces":["packages/*"]});
    write(root, &pkg);
    let tree = arb
        .build_ideal_tree_at(pkg, None, &[], |edge| match edge.name.as_str() {
            "kind-of" => Ok(json!({
                "name":"kind-of","version":"6.0.0","integrity":KIND_PIN,"resolved":KIND_URL
            })),
            "minimist" => Ok(json!({
                "name":"minimist","version":"0.0.8",
                "resolved":"https://registry.npmjs.org/minimist/-/minimist-0.0.8.tgz",
                "integrity":"sha1-hX/Kv8M5fSYluCKCYuhqp6ARsF0="
            })),
            name => panic!("unexpected lookup for {name}"),
        })
        .unwrap();
    assert_eq!(
        json!(AuditReport::new(&tree, &[]).prepare_bulk_data()),
        json!({"kind-of":["6.0.0"],"minimist":["0.0.8"]})
    );
    let mut selected: HashSet<String> = tree
        .workspace_dependency_set(&["a"], false, |_, warning| panic!("{warning}"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    selected.insert("node_modules/a".into());
    let arb = arb.with_frozen_locations(selected);
    check_request(&AuditReport::for_install(&arb, &tree, Default::default()));

    let installed = install(&arb, tree, "kind-of");
    check_resulting_tree(&installed, root);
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
    assert!(!root.join("node_modules/minimist").exists());
    let actual = arb.load_actual().unwrap();
    check_request(&AuditReport::for_install(&arb, &actual, Default::default()));
    let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    let hidden: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        hidden["packages"],
        json!({
            "node_modules/a":{"resolved":"packages/a","link":true},
            "packages/a":{"version":"1.2.3","dependencies":{"kind-of":"6.0.0"}},
            "node_modules/kind-of":{
                "version":"6.0.0","integrity":KIND_PIN,
                "resolved":KIND_URL
            }
        })
    );

    // An empty selection must not fall back to a request for the entire lock.
    let empty = arb.with_frozen_locations(Default::default());
    let report = AuditReport::for_install(&empty, &installed, Default::default());
    let result = report.request::<()>(|_| panic!("unexpected request"));
    assert_eq!(result.unwrap(), None);
}
