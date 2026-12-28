//! Reinforce the projected audit tests with the original npm/cli 7acc37758c66
//! lockfiles, manifests and JSON string snapshots from test/audit-report.js.
//! Registry responses are local data. No installer or transport is invoked.
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport, AuditSummary},
    Arborist, Node, Shrinkwrap, Tree,
};
use serde_json::{json, Value};

#[path = "support/audit_packument.rs"]
mod audit_packument;

const JAN_2020: i64 = 1_577_836_800_000;

fn load(case: &Value) -> Tree {
    let lock = Shrinkwrap::from_json(case["lock"].clone()).unwrap();
    Arborist::load_from_shrinkwrap(lock, Some(case["manifest"].clone())).unwrap()
}

struct Fixtures {
    cases: Value,
    nyc: Value,
    packs: Value,
}

impl Fixtures {
    fn new() -> Self {
        let cases: Value =
            serde_json::from_str(include_str!("fixtures/audit-lockfiles.json")).unwrap();
        let nyc: Value =
            serde_json::from_str(include_str!("fixtures/audit-outdated.json")).unwrap();
        let levels: Value =
            serde_json::from_str(include_str!("fixtures/audit-levels.json")).unwrap();
        let mut packs = json!({"@isaacs/minimist-git-dep":cases["git"]});
        for name in ["minimist", "mkdirp"] {
            let history = &levels["histories"][name];
            let mut pack = audit_packument::packument(name, history);
            if let Some(time) = nyc["time"].get(name) {
                pack["time"] = time.clone();
            }
            packs[name] = pack;
        }
        Self { cases, nyc, packs }
    }

    fn compare(&self, case: &str, report: AuditReport<'_>) -> AuditSummary {
        let input = &self.cases[case];
        let bulk = input.get("bulk").unwrap_or(&self.nyc["bulk"]);
        let result = report
            .calculate(bulk, 1, |name| {
                if name == "@isaacs/this-does-not-exist-at-all" {
                    return Ok(None);
                }
                Ok(Some(self.packs.get(name).expect(name).clone()))
            })
            .unwrap();
        assert_eq!(
            serde_json::to_string_pretty(&result.json).unwrap(),
            serde_json::to_string_pretty(&input["expected"]).unwrap(),
            "{case}"
        );
        result
    }
}

// Lines 54, 70, 87, 130, 327, 342. Include the versionless sibling in
// minimist-git-metadep and both its original converted bulk entries.
#[test]
fn registry_and_git_locks_match_complete_snapshots() {
    let fixtures = Fixtures::new();
    for (case, top) in [
        ("minimist-git-dep", Some("minimist")),
        ("minimist-git-metadep", Some("@isaacs/minimist-git-dep")),
        (
            "audit-missing-packument",
            Some("@isaacs/this-does-not-exist-at-all"),
        ),
        ("mkdirp-pinned", Some("mkdirp")),
        ("audit-one-vuln", None),
        ("audit-dep-vuln-with-own-advisory", None),
    ] {
        let tree = load(&fixtures.cases[case]);
        let result = fixtures.compare(case, AuditReport::new(&tree, &[]));
        assert_eq!(result.top_vulns.len(), usize::from(top.is_some()), "{case}");
        if let Some(name) = top {
            assert!(result.top_vulns.contains(name), "{case}");
        }
    }
}

// Line 101. Detach installed subtrees from a populated inventory.
#[test]
fn detached_subtrees_are_absent_despite_the_original_bulk_reply() {
    let fixtures = Fixtures::new();
    let mut tree = load(&fixtures.nyc);
    let locations: Vec<_> = tree
        .inventory
        .iter()
        .map(|(key, _)| key.to_owned())
        .collect();
    assert_eq!(locations.len(), 330);
    for key in locations {
        tree.inventory.delete(&key).unwrap();
    }
    tree.inventory
        .add(Node::new("", json!({"dependencies":{"fooo":""}})).unwrap());
    tree.inventory.add(
        Node::new(
            "node_modules/fooo",
            json!({"name":"fooo","version":"1.2.3"}),
        )
        .unwrap(),
    );
    tree.reload_edges().unwrap();
    let result = AuditReport::new(&tree, &[])
        .calculate(&fixtures.nyc["bulk"], 1, |_| panic!("unexpected lookup"))
        .unwrap();
    assert!(result.top_vulns.is_empty());
    assert_eq!(result.json["vulnerabilities"], json!({}));
}

// Line 549. Retain the entire v1 inventory, including nested copies.
#[test]
fn filter_set_limits_the_report_to_two_exact_locations() {
    let fixtures = Fixtures::new();
    let tree = load(&fixtures.nyc);
    let report = AuditReport::with_options(
        Some(&tree),
        AuditOptions {
            filter_set: &["node_modules/mkdirp", "node_modules/minimist"],
            ..Default::default()
        },
    );
    let result = fixtures.compare("filter", report);
    assert!(result.top_vulns.is_empty());
    assert!(result.json["vulnerabilities"].get("nyc").is_none());
    assert_eq!(
        result.json["vulnerabilities"]["mkdirp"]["range"],
        "0.4.1 - 0.5.1"
    );
}

fn alias(single: bool) -> Tree {
    let mut packages = json!({
        "":{"name":"mkdirp","version":"0.5.0","dependencies":{"novulnshereiswear":"npm:mkdirp@^0.5.0"}},
        "node_modules/novulnshereiswear":{"name":"mkdirp","version":"0.5.1","dependencies":{"minimist":"0.0.8"}},
        "node_modules/minimist":{"version":"0.0.8"}
    });
    if !single {
        packages[""]["dependencies"] = json!({
            "novulnshereiswear":"npm:mkdirp@*", "mkdirp":"npm:mkdirp@0.5.1"
        });
        packages["node_modules/mkdirp"] = packages["node_modules/novulnshereiswear"].clone();
    }
    // Upstream builds unclassified Node instances rather than a virtual lock.
    for package in packages.as_object_mut().unwrap().values_mut() {
        for flag in ["dev", "peer", "optional"] {
            package[flag] = json!(true);
        }
    }
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

// Lines 443, 489.
#[test]
fn alias_and_release_window_match_registry_names() {
    let fixtures = Fixtures::new();
    let tree = alias(false);
    let result = fixtures.compare("alias", AuditReport::new(&tree, &[]));
    assert_eq!(
        result.json["vulnerabilities"]["mkdirp"]["range"],
        "0.4.1 - 0.5.1"
    );
    let tree = alias(true);
    let report = AuditReport::new(&tree, &[])
        .calculate_before(
            &fixtures.nyc["bulk"],
            1,
            |name| Ok(Some(fixtures.packs.get(name).expect(name).clone())),
            JAN_2020,
        )
        .unwrap();
    assert_eq!(
        report.json["vulnerabilities"]["mkdirp"]["fixBlockedByReleaseAge"]["version"],
        "0.5.5"
    );
}

// Lines 184, 201, 216, 234. Apply the same windows to the full dependent
// graph. The propagated nyc repair must not mask a blocked direct update.
#[test]
fn release_windows_for_full_inventory() {
    let fixtures = Fixtures::new();
    let tree = load(&fixtures.nyc);
    let report = AuditReport::new(&tree, &[]);
    let levels: Value = serde_json::from_str(include_str!("fixtures/audit-levels.json")).unwrap();
    for (before, excluded, blocked) in [
        (JAN_2020, false, true),
        (1_609_459_200_000, false, false),
        (JAN_2020, true, false),
        (946_684_800_000, false, true),
    ] {
        let summary = report
            .calculate_with_policy(
                &fixtures.nyc["bulk"],
                1,
                |name| {
                    let mut pack = audit_packument::packument(name, &levels["histories"][name]);
                    if let Some(times) = fixtures.nyc["time"].get(name) {
                        pack["time"] = times.clone();
                    }
                    Ok(Some(pack))
                },
                |name| (!(excluded && name == "mkdirp")).then_some(before),
            )
            .unwrap();
        let record = &summary.json["vulnerabilities"]["mkdirp"];
        if blocked {
            assert_eq!(record["fixBlockedByReleaseAge"]["version"], "0.5.5");
        } else {
            assert!(record.get("fixBlockedByReleaseAge").is_none());
        }
    }
}

// Line 526. An entirely linked tree must make no advisory requests.
#[test]
fn linked_target_and_link_are_both_excluded() {
    let fixtures = Fixtures::new();
    let tree = load(&fixtures.cases["audit-linked-package"]);
    let report = AuditReport::new(&tree, &[]);
    assert!(report.prepare_bulk_data().is_empty());
    let result = report
        .calculate(&json!({}), 1, |_| panic!("unexpected lookup"))
        .unwrap();
    assert_eq!(result.json["vulnerabilities"], json!({}));
}
