//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:794 (ISC).
//! The fixture combines external-link-dep, cli-750 and the four TAP snapshots.
//! JSON objects and arrays represent npm's Map and Set values.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, path::Path};

#[test]
fn links_inside_modules_and_outside_project() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/external-link-dep.json")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    for (location, package) in fixture["fixtures"].as_object().unwrap() {
        let dir = base.join(location);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), package.to_string()).unwrap();
    }
    let project = base.join("external-link-dep");
    let root = &fixture["fixtures"]["external-link-dep"];
    let lock = Shrinkwrap::from_json(fixture["lock"].clone()).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let display = Path::new("{CWD}/test/fixtures/external-link-dep");
    for (title, locked, follow) in [
        ("linky deps with lockfile", true, false),
        ("linky deps without lockfile", false, false),
        ("linky deps followed", true, true),
        ("linky deps followed without lockfile", false, true),
    ] {
        let mut arb = Arborist::new(&project);
        arb.authorize_directory("../cli-750").unwrap();
        if follow {
            arb.authorize_directory_within(base, "../cli-750/app")
                .unwrap();
            arb.authorize_directory_within(base, "../cli-750/lib")
                .unwrap();
        }
        arb.follow_authorized_directories(follow).unwrap();
        let mut fetched = Vec::new();
        let preview = arb
            .preview_ideal_tree(root.clone(), locked.then_some(&tree), &[], |edge| {
                fetched.push(edge.name.clone());
                Ok(json!({
                    "name":"abbrev","version":"1.1.1",
                    "resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"
                }))
            })
            .unwrap();
        // npm/cli 7acc3775 lib/link.js _loadDeps: following a directory
        // visits its target without retaining a second edge table.
        for (_, node) in preview.inventory.iter() {
            if node.target.is_some() {
                assert_eq!(node.edges_out.capacity(), 0, "{title}: {}", node.location);
            }
        }
        assert_eq!(fetched.len(), usize::from(!locked), "{title}");
        assert!(fetched.iter().all(|name| name == "abbrev"));
        assert_eq!(
            preview.printable(display),
            fixture["snapshots"][title],
            "{title}"
        );
    }
    assert!(!project.join("node_modules").exists());
    assert!(!base.join("cli-750/node_modules").exists());
}

#[test]
fn following_a_link_does_not_grant_access_to_its_children() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let dep = tmp.path().join("dep");
    fs::create_dir(&project).unwrap();
    fs::create_dir_all(dep.join("child")).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"dep","dependencies":{"child":"file:./child"}}"#,
    )
    .unwrap();
    fs::write(dep.join("child/package.json"), "not json").unwrap();
    let mut arb = Arborist::new(&project);
    arb.authorize_directory("../dep").unwrap();
    arb.follow_authorized_directories(true).unwrap();
    let error = arb
        .preview_ideal_tree(json!({"dependencies":{"dep":"../dep"}}), None, &[], |_| {
            panic!("unexpected registry request")
        })
        .unwrap_err();
    assert_eq!(error.code, "EINVALIDLOCATION");
}
