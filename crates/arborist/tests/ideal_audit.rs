//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! The pinned deprecated-dep, mkdirp-pinned and mkdirp-unfixable fixtures
//! share one v1 lock. Candidates are projections of the independent
//! registry-mocks/content/{mkdirp,minimist}.min.json manifests.
use modpkg_arborist::audit_report::{AuditReport, ReleaseWindow, RootFix};
use modpkg_arborist::{Arborist, Edge, InstallStrategy, Tree};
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
    let (tree, vulnerable) = repair_before(spec, force, unavailable, None);
    assert_eq!(vulnerable, unavailable);
    tree
}

fn repair_before(spec: &str, force: bool, unavailable: bool, before: Option<i64>) -> (Tree, bool) {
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
    let pack = registry_pack(&registry);
    let fetch = |edge: &Edge| {
        let pkg = registry[&edge.name]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|p| satisfies(p["version"].as_str().unwrap(), &edge.spec))
            .unwrap();
        Ok(pkg.clone())
    };
    let next = match before {
        Some(before) => {
            let window = ReleaseWindow {
                packument: &pack,
                before,
            };
            arb.build_audit_update_with_window(&tree, fix, force, Some(window), fetch, record)
        }
        None => arb.build_audit_update(&tree, fix, force, fetch, record),
    }
    .unwrap();
    let vulnerable = report(&next);
    assert_eq!(fs::read_to_string(path).unwrap(), lock);
    assert_eq!(fs::read_to_string(manifest).unwrap(), pkg.to_string());
    (next, vulnerable)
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

// build-ideal-tree.js:854. Only the affected mkdirp/minimist branch of
// audit-nyc-mkdirp is needed for the blocked version and warning checks.
#[test]
fn audit_fix_warns_when_min_release_age_blocks_a_fix() {
    let cutoff = modpkg_npm_pick_manifest::timestamp("2020-01-01").unwrap();
    for force in [false, true] {
        let spec = if force { "0.5.1" } else { "^0.5.1" };
        let (tree, vulnerable) = repair_before(spec, force, false, Some(cutoff));
        assert!(vulnerable);
        check(&tree, spec, "0.5.1", "0.0.8", "0.0.8");
        let warnings = WARNINGS.take();
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].0, "old lockfile");
        assert_eq!(warnings[1].0, "audit");
        assert_eq!(
            warnings[1].1,
            "A fix for mkdirp is available (mkdirp@0.5.5) but was published after the configured \
             release-age cutoff (2020-01-01), so mkdirp was left at a vulnerable version.\n\
             To install it, add \"mkdirp\" to min-release-age-exclude, or relax \
             min-release-age or before."
        );
    }
}

#[test]
fn audit_fix_includes_the_cutoff_and_falls_back_to_an_older_patch() {
    let spec = "^0.5.1";
    let published = modpkg_npm_pick_manifest::timestamp("2020-04-03T17:12:26.436Z").unwrap();
    for (before, version) in [(published, "0.5.5"), (published - 1, "0.5.4")] {
        let (tree, vulnerable) = repair_before(spec, false, false, Some(before));
        assert!(!vulnerable);
        check(&tree, spec, version, "^1.2.5", "1.2.5");
        assert!(WARNINGS.take().iter().all(|(key, _)| key != "audit"));
    }
}

// npm/cli build-ideal-tree.js:962. The caller supplies the empty set of
// eligible versions. No report discovery or transport is involved.
fn linked_plan(strategy: InstallStrategy, root_pin: bool) -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("audit-mkdirp");
    let linked = project.join("mkdirp-unfixable");
    fs::create_dir_all(&linked).unwrap();
    let mut root = json!({"dependencies":{"mkdirp-unfixable":"file:mkdirp-unfixable"}});
    if root_pin {
        root["dependencies"]["minimist"] = "1.2.5".into();
    }
    let local = json!({"dependencies":{"mkdirp":"0.5.1"}});
    let lock = include_str!("fixtures/ideal-audit-linked-lock.json");
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    fs::write(linked.join("package.json"), local.to_string()).unwrap();
    fs::write(project.join("package-lock.json"), lock).unwrap();
    let arb = Arborist::new(&project)
        .with_install_strategy(strategy)
        .with_legacy_warnings(None, |heading, message, code| {
            assert!(code.is_none());
            record(heading, message);
        });
    let prior = arb.load_virtual().unwrap();
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-audit-registry.json")).unwrap();
    let fix = RootFix {
        name: "mkdirp",
        range: "*",
        eligible: &[],
    };
    let fetch = |edge: &Edge| {
        let pkg = registry[&edge.name]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| satisfies(p["version"].as_str().unwrap(), &edge.spec))
            .unwrap();
        Ok(pkg.clone())
    };
    let tree = arb
        .build_audit_update(&prior, fix, true, fetch, record)
        .unwrap();
    let warnings = WARNINGS.take();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert_eq!(warnings[0].0, "old lockfile");
    assert!(warnings[0].1.contains("created with an old version of npm"));
    assert_eq!(warnings[1].0, "audit");
    assert_eq!(
        warnings[1].1,
        "Manual fix required in linked project at ./mkdirp-unfixable for mkdirp@*.\n\
         'cd ./mkdirp-unfixable' and run 'npm audit' for details."
    );
    let saved = fs::read_to_string(linked.join("package.json")).unwrap();
    assert_eq!(saved, local.to_string());
    let saved = fs::read_to_string(project.join("package-lock.json")).unwrap();
    assert_eq!(saved, lock);
    tree
}

#[test]
fn no_fix_available_in_linked_project() {
    let tree = linked_plan(InstallStrategy::Hoisted, false);
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/ideal-audit-linked-tree.json")).unwrap();
    let base = std::path::Path::new("{CWD}/test/fixtures/audit-mkdirp");
    assert_eq!(tree.printable(base), expected);
}

#[test]
fn linked_pins_stay_private_for_nested_strategy_or_root_conflict() {
    let nested = linked_plan(InstallStrategy::Nested, false);
    let conflict = linked_plan(InstallStrategy::Hoisted, true);
    for tree in [&nested, &conflict] {
        let owner = "mkdirp-unfixable/node_modules/mkdirp";
        let node = tree.inventory.get(owner).unwrap();
        let edge = &node.edges_out["minimist"];
        assert!(tree.edge_valid(edge));
        let private = "mkdirp-unfixable/node_modules/minimist";
        assert_eq!(edge.to.as_deref(), Some(private));
        assert_eq!(tree.inventory.get(private).unwrap().version(), "0.0.8");
    }
    let root_pin = conflict.inventory.get("node_modules/minimist").unwrap();
    assert_eq!(root_pin.version(), "1.2.5");
}

fn registry_pack(registry: &Value) -> Value {
    // Publication times from the pinned registry-mocks/content/mkdirp.json.
    let mut pack = json!({"name":"mkdirp","versions":{}, "time":{
        "0.5.2":"2020-03-17T16:27:28.746Z",
        "0.5.3":"2020-03-17T16:28:33.897Z",
        "0.5.4":"2020-03-23T17:53:03.257Z",
        "0.5.5":"2020-04-03T17:12:26.436Z",
        "1.0.4":"2020-04-03T17:03:08.825Z"
    }});
    for pkg in registry["mkdirp"].as_array().unwrap() {
        pack["versions"][pkg["version"].as_str().unwrap()] = pkg.clone();
    }
    pack
}

// npm/cli workspaces/arborist/test/audit-report.js. The candidate list is
// supplied up front. Only release timing and alias resolution are exercised.
fn blocked_fix(cutoff: &str, exclude: bool, alias: bool) -> Option<String> {
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-audit-registry.json")).unwrap();
    let pack = registry_pack(&registry);
    let (name, spec) = if alias {
        ("novulnshereiswear", "npm:mkdirp@^0.5.0")
    } else {
        ("mkdirp", "^0.5.0")
    };
    let manifest = json!({"dependencies":{(name):spec}});
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":manifest,
        (format!("node_modules/{name}")):{"name":"mkdirp","version":"0.5.1"}
    }});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let tree = Arborist::new(root).load_virtual().unwrap();
    let edge = &tree.root().unwrap().edges_out[name];
    let window = ReleaseWindow {
        packument: &pack,
        before: modpkg_npm_pick_manifest::timestamp(cutoff).unwrap(),
    };
    let fix = RootFix {
        name: "mkdirp",
        range: "<0.5.2",
        eligible: &["0.5.5", "0.5.2", "0.5.4", "0.5.3", "1.0.4"],
    };
    let excluded = if exclude {
        vec!["mkdirp".into()]
    } else {
        vec![]
    };
    window
        .fix_blocked_by_release_age(edge, &fix, &excluded)
        .unwrap()
}

#[test]
fn release_age_blocks_available_fix() {
    let result = blocked_fix("2020-01-01", false, false);
    assert_eq!(result.as_deref(), Some("0.5.5"));
}

#[test]
fn old_enough_fix_is_available() {
    assert_eq!(blocked_fix("2021-01-01", false, false), None);
    assert_eq!(blocked_fix("2020-03-20", false, false), None);
}

#[test]
fn release_age_excludes_named_package() {
    assert_eq!(blocked_fix("2020-01-01", true, false), None);
}

#[test]
fn release_age_excludes_every_version() {
    let result = blocked_fix("2000-01-01", false, false);
    assert_eq!(result.as_deref(), Some("0.5.5"));
}

#[test]
fn release_age_uses_the_alias_target() {
    let result = blocked_fix("2020-01-01", false, true);
    assert_eq!(result.as_deref(), Some("0.5.5"));
    assert_eq!(blocked_fix("2020-01-01", true, true), None);
}
