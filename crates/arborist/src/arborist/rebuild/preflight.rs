//! npm/cli test/lib/utils/strict-allow-scripts-preflight.js.
use super::*;
use crate::Node;
use serde_json::json;
use std::fs;

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

fn fixture(deps: Value) -> (tempfile::TempDir, Arborist, Tree) {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        json!({"name":"project","dependencies":deps}).to_string(),
    )
    .unwrap();
    let arb = Arborist::new(root.path());
    let tree = arb.load_actual().unwrap();
    (root, arb, tree)
}

fn add(tree: &mut Tree, name: &str) {
    let mut pkg = json!({"version":"1.0.0","resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),"hasInstallScript":true,"scripts":{"install":"node-gyp rebuild","postinstall":"echo done"}});
    if name == "no-version-pkg" {
        pkg.as_object_mut().unwrap().remove("version");
        pkg["scripts"] = json!({"install":"node-gyp rebuild"});
    }
    tree.inventory
        .add(Node::new(&format!("node_modules/{name}"), pkg).unwrap());
    tree.resolve_edges();
}

#[test]
fn gates_and_explicit_decisions() {
    let (_root, arb, mut tree) = fixture(json!({"canvas":"*"}));
    add(&mut tree, "canvas");
    let err = tree.preflight_scripts(&arb, strict()).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(
        err.message
            .contains("canvas@1.0.0 (install: node-gyp rebuild; postinstall: echo done)"),
        "{err}"
    );
    assert!(err.message.contains("Approve them with `mod install-scripts approve`, deny them with `mod install-scripts deny`"));
    tree.preflight_scripts(&arb, Default::default()).unwrap();
    tree.preflight_scripts(
        &arb,
        ReifyOptions {
            ignore_scripts: true,
            ..strict()
        },
    )
    .unwrap();
    for allow in [false, true] {
        let configured = Arborist::new(&arb.path).with_script_policy(json!({"canvas":allow}));
        tree.preflight_scripts(&configured, strict()).unwrap();
    }
    tree.preflight_scripts(&arb.with_allow_all_scripts(true), strict())
        .unwrap();
}

#[test]
fn borrowed_review_distinguishes_installed_and_locked_identities() {
    let (_root, arb, mut tree) = fixture(json!({"canvas":"*"}));
    add(&mut tree, "canvas");
    let node = tree.inventory.get("node_modules/canvas").unwrap();
    let original = serde_json::to_vec(&node.package).unwrap();
    let mut task = Task {
        location: node.location.clone(),
        path: arb.path.join(&node.location),
        manifest: json!({"name":"canvas","version":"1.0.0"}),
        metadata: node.package.clone(),
        flags: Flags::default(),
        link: false,
    };
    let allow = json!({"canvas@1.0.0":true});
    let deny = json!({"canvas":false});
    let review = ScriptReview::from(&task);
    assert!(std::ptr::eq(review.manifest, &task.manifest));
    assert!(std::ptr::eq(review.metadata, &task.metadata));
    assert_eq!(tree.script_decision(&review, &allow, false), Some(true));
    assert_eq!(tree.script_decision(&review, &deny, false), Some(false));
    assert!(tree.reviewed(&review, &deny, false));

    task.manifest["version"] = json!("2.0.0");
    let mismatch = ScriptReview::from(&task);
    assert_eq!(tree.script_decision(&mismatch, &allow, false), None);
    assert!(!tree.reviewed(&mismatch, &allow, false));

    task.manifest["version"] = json!("1.0.0");
    task.metadata = Value::Null;
    let lockless = ScriptReview::from(&task);
    assert_eq!(
        tree.script_decision(&lockless, &json!({"canvas":true}), false),
        None
    );
    assert_eq!(tree.script_decision(&lockless, &deny, false), Some(false));

    let strict_error = tree.preflight_scripts(&arb, strict()).unwrap_err();
    assert_eq!(strict_error.code, "ESTRICTALLOWSCRIPTS");
    let reviewed = arb.with_script_policy(deny);
    tree.preflight_scripts(&reviewed, strict()).unwrap();
    assert_eq!(serde_json::to_vec(&node.package).unwrap(), original);
}

#[test]
fn global_guidance() {
    let (_root, arb, mut tree) = fixture(json!({"canvas":"*"}));
    add(&mut tree, "canvas");
    let err = tree
        .preflight_scripts(&arb.with_global_scripts(), strict())
        .unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(err.message.contains("--allow-scripts"));
    assert!(
        err.message
            .contains("mod config set allow-scripts=canvas --location=user"),
        "{err}"
    );
    assert!(!err.message.contains("install-scripts approve"));
}

#[test]
fn disconnected_ideal_and_required() {
    let (_root, arb, mut tree) = fixture(json!({"required":"*"}));
    add(&mut tree, "orphan");
    tree.preflight_scripts(&arb, strict()).unwrap();
    add(&mut tree, "required");
    let err = tree.preflight_scripts(&arb, strict()).unwrap_err();
    assert!(
        err.message.contains(
            "1 package(s) have install scripts not covered by allowScripts:\n  required@1.0.0"
        ),
        "{err}"
    );
    assert!(!err.message.contains("orphan"));
}

#[test]
fn actual_tree_keeps_orphans() {
    let (root, arb, _ideal) = fixture(json!({}));
    let pkg = root.path().join("node_modules/orphan");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        json!({"name":"orphan","version":"1.0.0","scripts":{"install":"echo blocked > ran"}})
            .to_string(),
    )
    .unwrap();
    let err = arb.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(
        err.message
            .contains("orphan@1.0.0 (install: echo blocked > ran)"),
        "{err}"
    );
    assert!(!pkg.join("ran").exists());
}

#[test]
fn missing_version_label() {
    let (_root, arb, mut tree) = fixture(json!({"no-version-pkg":"*"}));
    add(&mut tree, "no-version-pkg");
    let err = tree.preflight_scripts(&arb, strict()).unwrap_err();
    assert!(
        err.message
            .contains("no-version-pkg (install: node-gyp rebuild)"),
        "{err}"
    );
}

#[test]
fn incompatible_optional_script_is_inert() {
    let (root, arb, _) = fixture(json!({}));
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"project","optionalDependencies":{"fsevents":"1"}}"#,
    )
    .unwrap();
    let mut tree = arb.load_actual().unwrap();
    tree.inventory.add(Node::new("node_modules/fsevents",json!({
        "version":"1.0.0","os":["unsupported-test-system"],"scripts":{"install":"node-gyp rebuild"}
    })).unwrap());
    tree.resolve_edges();
    assert!(tree
        .inert(strict())
        .unwrap()
        .contains("node_modules/fsevents"));
    tree.preflight_scripts(&arb, strict()).unwrap();
}

#[test]
fn install_resolves_once_and_ci_reuses_its_plan() {
    let (_root, arb, _) = fixture(json!({"fresh-pkg":"*"}));
    let mut resolutions = 0;
    let arb = arb.with_script_policy(json!({"fresh-pkg":true}));
    let tree = arb.build_ideal_tree_at(json!({"name":"project","dependencies":{"fresh-pkg":"*"}}),None,&[],|edge|{
        resolutions+=1;
        assert_eq!(edge.name,"fresh-pkg");
        Ok(json!({"name":"fresh-pkg","version":"1.0.0","resolved":"https://registry.npmjs.org/fresh-pkg/-/fresh-pkg-1.0.0.tgz","hasInstallScript":true,"scripts":{"install":"node-gyp rebuild"}}))
    }).unwrap();
    assert!(tree.inventory.get("node_modules/fresh-pkg").is_some());
    tree.preflight_scripts(&arb, strict()).unwrap();
    assert_eq!(resolutions, 1);
    tree.preflight_scripts(&arb, strict()).unwrap();
    assert_eq!(resolutions, 1);
}

#[test]
fn incoming_link_keeps_extraneous_target_in_review() {
    let (_root, arb, mut tree) = fixture(json!({}));
    let package = json!({"name":"orphan","version":"1.0.0","scripts":{"install":"echo blocked"}});
    tree.inventory
        .add(Node::new("detached", package.clone()).unwrap());
    let mut link = Node::new("node_modules/orphan", package).unwrap();
    link.target = Some("detached".into());
    tree.inventory.add(link);
    tree.resolve_edges();
    assert!(tree.calc_dep_flags(Flags::default())["detached"].extraneous);
    let arb = arb.with_script_policy(json!({"orphan":false}));
    let err = tree.preflight_scripts(&arb, strict()).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(err.message.contains("orphan@1.0.0"), "{err}");
}

#[test]
fn collect_ignored_and_missing_tree() {
    let (_root, arb, mut tree) = fixture(json!({"canvas":"*"}));
    add(&mut tree, "canvas");
    let ignored = ReifyOptions {
        ignore_scripts: true,
        ..strict()
    };
    assert!(arb
        .collect_unreviewed_scripts(None, strict(), false, false)
        .unwrap()
        .is_empty());
    assert!(arb
        .collect_unreviewed_scripts(Some(&tree), ignored, false, false)
        .unwrap()
        .is_empty());
    let entries = arb
        .collect_unreviewed_scripts(Some(&tree), ignored, true, false)
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].1["install"], "node-gyp rebuild");
    assert!(arb
        .with_allow_all_scripts(true)
        .collect_unreviewed_scripts(Some(&tree), strict(), false, false)
        .unwrap()
        .is_empty());
}

#[test]
fn collect_policy_and_orphans() {
    let (_root, arb, mut tree) = fixture(json!({"a":"*","b":"*"}));
    for name in ["a", "b", "orphan"] {
        add(&mut tree, name);
    }
    let names = |arb: &Arborist, skip| {
        arb.collect_unreviewed_scripts(Some(&tree), strict(), false, skip)
            .unwrap()
            .into_iter()
            .map(|(node, _)| node.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&arb, false), ["a", "b", "orphan"]);
    assert_eq!(names(&arb, true), ["a", "b"]);
    for value in [true, false] {
        let configured = Arborist::new(&arb.path).with_script_policy(json!({"a":value}));
        assert_eq!(names(&configured, true), ["b"]);
    }
}

#[test]
fn collect_events_by_source() {
    let (_root, arb, mut tree) = fixture(
        json!({"a":"*","b":"*","c":"*","test":"*","registry-pkg":"*","git-pkg":"git+https://example.invalid/repo.git#abcdef0123456789"}),
    );
    for (name, event) in [
        ("a", "preinstall"),
        ("b", "install"),
        ("c", "postinstall"),
        ("test", "test"),
        ("registry-pkg", "prepare"),
        ("git-pkg", "prepare"),
    ] {
        let mut pkg = json!({"name":name,"version":"1.0.0","scripts":{(event):"do"}});
        if name == "git-pkg" {
            pkg["resolved"] = json!("git+https://example.invalid/repo.git#abcdef0123456789");
        }
        tree.inventory
            .add(Node::new(&format!("node_modules/{name}"), pkg).unwrap());
    }
    tree.resolve_edges();
    let entries = arb
        .collect_unreviewed_scripts(Some(&tree), strict(), false, false)
        .unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|(n, _)| n.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c", "git-pkg"]
    );
    for ((_, scripts), event) in
        entries
            .iter()
            .zip(["preinstall", "install", "postinstall", "prepare"])
    {
        assert_eq!(scripts.get(event), Some(&json!("do")));
    }
}

#[test]
fn collect_excludes_owned_and_bundled() {
    let (root, arb, _) = fixture(json!({}));
    let member = root.path().join("packages/ws");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"project","workspaces":["packages/*"],"scripts":{"install":"root"}}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"ws","scripts":{"install":"member"}}"#,
    )
    .unwrap();
    let mut tree = arb.load_actual().unwrap();
    tree.synthesize_workspace_links().unwrap();
    assert!(tree.inventory.get("packages/ws").is_some());
    assert!(tree.inventory.get("node_modules/ws").is_some());
    tree.inventory.add(
        Node::new(
            "node_modules/parent",
            json!({"name":"parent","bundleDependencies":["child"]}),
        )
        .unwrap(),
    );
    tree.inventory.add(
        Node::new(
            "node_modules/parent/node_modules/child",
            json!({"inBundle":true,"scripts":{"install":"bundled"}}),
        )
        .unwrap(),
    );
    tree.resolve_edges();
    assert!(arb
        .collect_unreviewed_scripts(Some(&tree), strict(), false, false)
        .unwrap()
        .is_empty());
}

#[test]
fn new_ideal_skips_orphan() {
    let (_root, arb, _) = fixture(json!({}));
    let mut tree = arb
        .build_ideal_tree_at(json!({"name":"project"}), None, &[], |_| {
            panic!("unexpected resolution")
        })
        .unwrap();
    add(&mut tree, "orphan");
    tree.preflight_scripts(&arb, strict()).unwrap();
    assert!(tree.inventory.get("node_modules/orphan").is_some());
}
