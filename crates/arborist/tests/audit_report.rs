//! npm/cli workspaces/arborist/test/audit-report.js. All responses are local
//! fixture data. These tests exercise request policy and report formatting.
use modpkg_arborist::{
    audit_report::{threshold, AuditOptions, AuditReport},
    Arborist, Shrinkwrap, Tree,
};
use serde_json::{json, Value};

fn tree(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn example() -> Tree {
    tree(json!({
        "":{"name":"fixture","version":"1.0.0","dependencies":{"sample":"1.2.3"}},
        "node_modules/sample":{"version":"1.2.3"}
    }))
}

fn skipped(report: &AuditReport<'_>) {
    let response = report
        .request::<()>(|_| panic!("unexpected registry call"))
        .unwrap();
    assert_eq!(response, None);
}

#[test]
fn defaults_without_tree() {
    let report = AuditReport::default();
    assert!(report.tree().is_none());
    assert_eq!(report.options(), AuditOptions::default());
    skipped(&report);
}

#[test]
fn disabled_by_config() {
    let t = example();
    let report = AuditReport::with_options(
        Some(&t),
        AuditOptions {
            audit: Some(false),
            ..Default::default()
        },
    );
    assert!(!report.prepare_bulk_data().is_empty());
    skipped(&report);
}

#[test]
fn offline_mode() {
    let t = example();
    let report = AuditReport::with_options(
        Some(&t),
        AuditOptions {
            offline: true,
            audit: Some(true),
            ..Default::default()
        },
    );
    assert!(!report.prepare_bulk_data().is_empty());
    skipped(&report);
}

#[test]
fn empty_tree() {
    skipped(&AuditReport::new(&tree(json!({"":{}})), &[]));
}

#[test]
fn omitted_all_packages() {
    let t = tree(json!({
        "":{"name":"tree","version":"1.2.3","devDependencies":{"something":"1.2.3"}},
        "node_modules/something":{"version":"1.2.3","dev":true}
    }));
    skipped(&AuditReport::new(&t, &["dev".into()]));
}

#[test]
fn no_linked_package_data() {
    let t = tree(json!({
        "":{"name":"audit-linked-package","dependencies":{"electron-test-app":"1.0.0"}},
        "node_modules/electron-test-app":{"resolved":"resolved/electron-test-app","link":true},
        "resolved/electron-test-app":{"version":"1.0.0"}
    }));
    let report = AuditReport::new(&t, &[]);
    skipped(&report);
    let (result, fail) = report.report(&json!({}), 0).unwrap();
    assert!(!fail);
    assert_eq!(result["vulnerabilities"], json!({}));
    assert_eq!(result["metadata"]["vulnerabilities"]["total"], 0);
}

#[test]
fn unrelated_older_response_records_are_ignored() {
    let t = example();
    let report = AuditReport::new(&t, &[]);
    let advisory = json!([{"id":1,"severity":"low","vulnerable_versions":"*"}]);
    let (result, fail) = report
        .report(&json!({"removed":advisory,"also-removed":advisory}), 0)
        .unwrap();
    assert!(!fail);
    assert_eq!(result["vulnerabilities"], json!({}));
    assert_eq!(result["metadata"]["vulnerabilities"]["total"], 0);
    for invalid in [
        json!({"removed":null}),
        json!({"removed":[{}]}),
        json!({"sample":[{}]}),
    ] {
        assert_eq!(report.report(&invalid, 0).unwrap_err().code, "EAUDIT");
    }
}

#[test]
fn request_failure_is_distinct_from_empty_response() {
    let t = example();
    let report = AuditReport::new(&t, &[]);
    let result = report.request(|payload| {
        assert_eq!(json!(payload), json!({"sample":["1.2.3"]}));
        Err((503, "no audit for you"))
    });
    assert_eq!(result, Err((503, "no audit for you")));
    assert_eq!(
        report.request::<()>(|_| Ok(json!({}))).unwrap(),
        Some(json!({}))
    );
}

#[test]
fn filter_uses_locations_and_keeps_inventory_counts() {
    let t = tree(json!({
        "":{"name":"tree","dependencies":{"a":"npm:shared@1.0.0","b":"npm:shared@2.0.0","c":"1.0.0"}},
        "node_modules/a":{"name":"shared","version":"1.0.0"},
        "node_modules/b":{"name":"shared","version":"2.0.0"},
        "node_modules/c":{"version":"1.0.0"}
    }));
    let all = AuditReport::new(&t, &[]);
    assert_eq!(
        json!(all.prepare_bulk_data()),
        json!({"shared":["1.0.0","2.0.0"],"c":["1.0.0"]})
    );
    let filtered = AuditReport::with_options(
        Some(&t),
        AuditOptions {
            filter_set: &["node_modules/b"],
            ..Default::default()
        },
    );
    assert_eq!(
        json!(filtered.prepare_bulk_data()),
        json!({"shared":["2.0.0"]})
    );
    let (report, _) = filtered.report(&json!({}), 0).unwrap();
    assert_eq!(report["metadata"]["dependencies"]["total"], 3);
}

#[test]
fn omit_matrix() {
    let t = tree(json!({
        "":{"name":"tree","version":"1.0.0"},
        "node_modules/dev":{"version":"1.0.0","dev":true},
        "node_modules/opt":{"version":"1.0.0","optional":true},
        "node_modules/peer":{"version":"1.0.0","peer":true},
        "node_modules/shared":{"version":"1.0.0","devOptional":true}
    }));
    for (groups, expected) in [
        ("", "dev opt peer shared"),
        ("dev", "opt peer shared"),
        ("optional", "dev peer shared"),
        ("dev optional", "peer"),
        ("peer", "dev opt shared"),
        ("peer dev", "opt shared"),
        ("peer dev optional", ""),
    ] {
        let omit = groups
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let report = AuditReport::new(&t, &omit);
        assert_eq!(
            report
                .prepare_bulk_data()
                .keys()
                .copied()
                .collect::<Vec<_>>()
                .join(" "),
            expected
        );
        let (result, _) = report.report(&json!({}), 0).unwrap();
        assert_eq!(
            result["metadata"]["dependencies"],
            json!({"total":4,"prod":2,"dev":1,"peer":1,"optional":1,"peerOptional":0})
        );
    }
}

#[test]
fn stable_order_across_registry_responses() {
    let t = tree(json!({
        "":{"name":"tree","dependencies":{"z":"1.0.0","A":"1.0.0"}},
        "node_modules/A":{"version":"1.0.0"},
        "node_modules/z":{"version":"1.0.0"}
    }));
    let report = AuditReport::new(&t, &[]);
    let entry = |id| json!({"id":id,"severity":"low","vulnerable_versions":"*","title":"fixture"});
    let a = json!({"z":[entry(2),entry(11)],"A":[entry(3)]});
    let b = json!({"A":[entry(3)],"z":[entry(11),entry(2)]});
    let (first, fail) = report.report(&a, threshold("moderate").unwrap()).unwrap();
    assert!(!fail);
    let (second, fail) = report.report(&b, threshold("low").unwrap()).unwrap();
    assert!(fail);
    assert_eq!(first.to_string(), second.to_string());
    assert_eq!(first["vulnerabilities"]["z"]["via"][0]["source"], 11);
}

// npm/cli workspaces/arborist/test/audit-report.js:249
#[test]
fn audit_returns_an_error() {
    use modpkg_arborist::audit_report::AuditEvent;

    let tree = example();
    let report = AuditReport::new(&tree, &[]);
    let mut logs = Vec::new();
    let outcome = report.request_observed(
        |payload| {
            assert_eq!(json!(payload), json!({"sample":["1.2.3"]}));
            Err(modpkg_arborist::Error::new("E503", "no audit for you"))
        },
        |error| Some(error.message.as_str()),
        |event| match event {
            AuditEvent::BulkRequest => logs.push(json!(["silly", "audit", "bulk request"])),
            AuditEvent::Error(error) => {
                logs.push(json!(["verbose", "audit error", error.to_string()]))
            }
            AuditEvent::ErrorBody(body) => logs.push(json!(["silly", "audit error", body])),
        },
    );
    assert!(outcome.report.is_none());
    let error = outcome.error.unwrap();
    assert_eq!(error.code, "E503");
    let bulk = outcome.report.unwrap_or_else(|| json!({}));
    let (summary, failed) = report.report(&bulk, 0).unwrap();
    assert!(summary["vulnerabilities"].as_object().unwrap().is_empty());
    assert!(!failed);
    assert_eq!(
        logs,
        [
            json!(["silly", "audit", "bulk request"]),
            json!(["verbose", "audit error", error.to_string()]),
            json!(["silly", "audit error", "no audit for you"]),
        ]
    );
}
