//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! The pinned deprecated-dep, mkdirp-pinned and mkdirp-unfixable fixtures
//! share one v1 lock. Candidates are projections of the independent
//! registry-mocks/content/{mkdirp,minimist}.min.json manifests.
use modpkg_arborist::audit_report::{AuditReport, RootFix};
use modpkg_arborist::{Arborist, Tree};
use modpkg_node_semver::satisfies;
use serde_json::{json, Value};
use std::{cell::RefCell, fs};

thread_local! {
    static WARNINGS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

fn record(heading: &str, message: &str) {
    WARNINGS.with(|log| log.borrow_mut().push((heading.into(), message.into())));
}

fn repair(spec: &str, force: bool, unavailable: bool) -> Tree {
    let root = tempfile::tempdir().unwrap();
    let pkg = json!({"dependencies":{"mkdirp":spec}});
    let lock = include_str!("fixtures/ideal-audit-lock.json");
    let manifest = root.path().join("package.json");
    let path = root.path().join("package-lock.json");
    fs::write(&manifest, pkg.to_string()).unwrap();
    fs::write(&path, lock).unwrap();
    let arb = Arborist::new(root.path()).with_legacy_warnings(None, |heading, message, code| {
        assert!(code.is_none());
        record(heading, message);
    });
    let tree = arb.load_virtual().unwrap();
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-audit-registry.json")).unwrap();
    // Synthetic bulk responses from the two pinned audit.json fixtures.
    let avoid = "<0.2.1 || >=1.0.0 <1.2.3";
    let bulk = if unavailable {
        json!({"mkdirp":[{"severity":"low","vulnerable_versions":"*"}]})
    } else {
        json!({"minimist":[{"severity":"low","vulnerable_versions":avoid}]})
    };
    let report = |tree: &Tree| AuditReport::new(tree, &[]).report(&bulk, 0).unwrap().1;
    assert!(report(&tree));
    let children = registry["minimist"].as_array().unwrap();
    let eligible = registry["mkdirp"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pkg| {
            !unavailable
                && pkg["dependencies"]["minimist"].as_str().is_none_or(|req| {
                    children.iter().any(|child| {
                        let v = child["version"].as_str().unwrap();
                        satisfies(v, req) && !satisfies(v, avoid)
                    })
                })
        })
        .map(|pkg| pkg["version"].as_str().unwrap())
        .collect::<Vec<_>>();
    let fix = RootFix {
        name: "mkdirp",
        range: if unavailable { "*" } else { "<0.5.2" },
        eligible: &eligible,
    };
    let next = arb
        .build_audit_update(
            &tree,
            fix,
            force,
            |edge| {
                let pkg = registry[&edge.name]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|p| satisfies(p["version"].as_str().unwrap(), &edge.spec))
                    .unwrap();
                Ok(pkg.clone())
            },
            record,
        )
        .unwrap();
    assert_eq!(report(&next), unavailable);
    assert_eq!(fs::read_to_string(path).unwrap(), lock);
    assert_eq!(fs::read_to_string(manifest).unwrap(), pkg.to_string());
    next
}

fn check(tree: &Tree, spec: &str, parent: &str, child_spec: &str, child: &str) {
    assert_eq!(tree.inventory.iter().len(), 3);
    let mut from = tree.root().unwrap();
    for (name, range, version) in [("mkdirp", spec, parent), ("minimist", child_spec, child)] {
        let edge = &from.edges_out[name];
        let loc = format!("node_modules/{name}");
        assert_eq!(edge.spec, range);
        assert_eq!(edge.to.as_deref(), Some(loc.as_str()));
        assert!(tree.edge_valid(edge));
        from = tree.inventory.get(&loc).unwrap();
        assert_eq!(from.version(), version);
        assert_eq!(from.edges_in.len(), 1);
        let url = format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz");
        assert_eq!(from.package["resolved"], url);
    }
}

#[test]
fn repair_within_deprecated_range() {
    let spec = "^0.5.1 <0.5.4";
    check(
        &repair(spec, false, false),
        spec,
        "0.5.3",
        "^1.2.5",
        "1.2.5",
    );
}

#[test]
fn force_compatible_pin() {
    let tree = repair("0.5.1", true, false);
    check(&tree, "0.5.5", "0.5.5", "^1.2.5", "1.2.5");
}

#[test]
fn no_fix_available() {
    let tree = repair("0.5.1", true, true);
    check(&tree, "0.5.1", "0.5.1", "0.0.8", "0.0.8");
    let warnings = WARNINGS.take();
    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[0].0, "old lockfile");
    assert!(warnings[0].1.contains("created with an old version of npm"));
    assert_eq!(warnings[1].0, "audit");
    assert_eq!(warnings[1].1, "No fix available for mkdirp@*");
}
