//! Synthetic counterparts of npm/cli workspaces/arborist/test/audit-report.js.
//! All records and eligible updates are provided in memory by the caller.
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport, ReleaseWindow, RootFix},
    Arborist, Shrinkwrap, Tree,
};
use serde_json::{json, Value};

fn aliases() -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"fixture-target","version":"1.0.0","dependencies":{
            "fixture-alias":"npm:fixture-target@^1.0.0",
            "fixture-target":"npm:fixture-target@1.0.1"
        }},
        "node_modules/fixture-alias":{"name":"fixture-target","version":"1.0.1",
            "dependencies":{"fixture-child":"1.0.0"}},
        "node_modules/fixture-target":{"version":"1.0.1",
            "dependencies":{"fixture-child":"1.0.0"}},
        "node_modules/fixture-child":{"version":"1.0.0"}
    }}))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn records() -> Value {
    json!({
        "fixture-target":[{"id":1,"severity":"low","vulnerable_versions":"1.0.0 - 1.0.1"}],
        "fixture-child":[{"id":2,"severity":"low","vulnerable_versions":"1.0.0"}]
    })
}

// audit-report.js:443
#[test]
fn same_version_alias_shares_the_request_but_preserves_both_locations() {
    let tree = aliases();
    let report = AuditReport::new(&tree, &[]);
    assert_eq!(
        json!(report.prepare_bulk_data()),
        json!({"fixture-target":["1.0.1"],"fixture-child":["1.0.0"]})
    );
    let (summary, _) = report.report(&records(), 0).unwrap();
    let entries = &summary["vulnerabilities"];
    assert_eq!(entries.as_object().unwrap().len(), 2);
    let target = &entries["fixture-target"];
    assert_eq!(target["range"], "1.0.0 - 1.0.1");
    assert_eq!(target["isDirect"], true);
    assert_eq!(
        target["nodes"],
        json!(["node_modules/fixture-alias", "node_modules/fixture-target"])
    );
    assert_eq!(entries["fixture-child"]["isDirect"], false);
    assert_eq!(summary["metadata"]["dependencies"]["total"], 3);
}

// audit-report.js:549
#[test]
fn filtering_by_location_keeps_only_the_selected_alias_and_child() {
    let tree = aliases();
    let report = AuditReport::with_options(
        Some(&tree),
        AuditOptions {
            filter_set: &["node_modules/fixture-alias", "node_modules/fixture-child"],
            ..Default::default()
        },
    );
    let (summary, _) = report.report(&records(), 0).unwrap();
    let entries = &summary["vulnerabilities"];
    assert_eq!(
        entries["fixture-target"]["nodes"],
        json!(["node_modules/fixture-alias"])
    );
    assert_eq!(
        entries["fixture-child"]["nodes"],
        json!(["node_modules/fixture-child"])
    );
    assert_eq!(summary["metadata"]["dependencies"]["total"], 3);
}

#[test]
fn offline_filter_skips_both_transport_and_request_events() {
    let tree = aliases();
    let report = AuditReport::with_options(
        Some(&tree),
        AuditOptions {
            offline: true,
            filter_set: &["node_modules/fixture-child"],
            ..Default::default()
        },
    );
    assert_eq!(
        json!(report.prepare_bulk_data()),
        json!({"fixture-child":["1.0.0"]})
    );
    let result = report.request_observed::<()>(
        |_| panic!("offline transport"),
        |_| panic!("offline error body"),
        |_| panic!("offline request event"),
    );
    assert_eq!(result.into_result().unwrap(), None);
}

// audit-report.js:489
#[test]
fn release_window_uses_the_alias_target_and_includes_the_exact_cutoff() {
    let tree = aliases();
    let root = tree.root().unwrap();
    let alias = &root.edges_out["fixture-alias"];
    let pinned = &root.edges_out["fixture-target"];
    let pack = json!({
        "name":"fixture-target",
        "dist-tags":{"latest":"1.0.2"},
        "versions":{"1.0.2":{"name":"fixture-target","version":"1.0.2"}},
        "time":{"1.0.2":"2020-01-01T00:00:00.000Z"}
    });
    let fix = RootFix {
        name: "fixture-target",
        range: "1.0.0 - 1.0.1",
        eligible: &["1.0.2"],
    };
    let mut window = ReleaseWindow {
        packument: &pack,
        before: 1_577_836_799_999,
    };
    let blocked = window.fix_blocked_by_release_age(alias, &fix, &[]).unwrap();
    assert_eq!(blocked.as_deref(), Some("1.0.2"));
    let pinned_fix = window.fix_blocked_by_release_age(pinned, &fix, &[]);
    assert_eq!(pinned_fix.unwrap(), None);
    let excluded = ["fixture-target".into()];
    let exempt = window.fix_blocked_by_release_age(alias, &fix, &excluded);
    assert_eq!(exempt.unwrap(), None);
    window.before += 1;
    let exact = window.fix_blocked_by_release_age(alias, &fix, &[]).unwrap();
    assert_eq!(exact, None);
}
