//! Workspace selection follows npm/cli workspaces/arborist/lib/diff.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const A: &str = "packages/a/node_modules/extra";
const B: &str = "packages/b/node_modules/extra";
const DIRECT: &str = "node_modules/root-dep/node_modules/extra";
const ROOT: &str = "node_modules/root-extra";
const CACHE: &str = "node_modules/.package-lock.json";

fn package(root: &Path, location: &str, pkg: Value) {
    let dir = root.join(location);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn project(root: &Path) -> Arborist {
    let host = json!({
        "name":"app","workspaces":["packages/*"],
        "dependencies":{"root-dep":"1"}
    });
    package(root, "", host.clone());
    let mut hidden = json!({"name":"app","lockfileVersion":3,"requires":true,"packages":{}});
    for name in ["a", "b"] {
        let loc = format!("packages/{name}");
        let mut pkg = json!({
            "name":name,"version":"1.0.0","dependencies":{"shared":"1"},
            "devDependencies":{"shared-dev":"1"}
        });
        if name == "a" {
            pkg["devDependencies"]["only-a"] = "1".into();
        }
        package(root, &loc, pkg.clone());
        hidden["packages"][&loc] = pkg;
    }
    for name in ["shared", "shared-dev", "only-a", "root-dep"] {
        let loc = format!("node_modules/{name}");
        package(root, &loc, json!({"name":name,"version":"1.0.0"}));
        hidden["packages"][&loc] = json!({"version":"1.0.0"});
    }
    for loc in [A, B, DIRECT, ROOT] {
        let name = loc.rsplit('/').next().unwrap();
        package(root, loc, json!({"name":name,"version":"1.0.0"}));
        hidden["packages"][loc] = json!({"version":"1.0.0","extraneous":true});
    }
    hidden["packages"][B]["custom"] = json!({"preserved":true});
    fs::write(root.join(CACHE), hidden.to_string()).unwrap();
    hidden["packages"][""] = host;
    fs::write(root.join("package-lock.json"), hidden.to_string()).unwrap();
    Arborist::new(root)
}

#[test]
fn member_without_link_retains_shared_providers_and_unselected_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    let public = fs::read(root.join("package-lock.json")).unwrap();
    let before = fs::read(root.join(CACHE)).unwrap();
    let mut options = ReifyOptions::default();
    options.omit.dev = true;
    let select = |dry| {
        arb.prune_selected(options, dry, &["a".into()], false)
            .unwrap()
    };
    let (plan, snapshot) = select(true);
    assert_eq!(plan, ["node_modules/only-a", A]);
    assert!(snapshot.root().unwrap().edges_out["a"].to.is_none());
    assert!(root.join(A).is_dir());
    assert_eq!(fs::read(root.join(CACHE)).unwrap(), before);
    let (removed, snapshot) = select(false);
    assert_eq!(removed, plan);
    let mut expected: Value = serde_json::from_slice(&before).unwrap();
    for loc in removed {
        assert!(snapshot.inventory.get(&loc).is_some());
        assert!(!root.join(&loc).exists());
        expected["packages"].as_object_mut().unwrap().remove(&loc);
    }
    for loc in [
        B,
        DIRECT,
        ROOT,
        "node_modules/shared",
        "node_modules/shared-dev",
    ] {
        assert!(root.join(loc).is_dir(), "{loc}");
    }
    let after: Value = serde_json::from_slice(&fs::read(root.join(CACHE)).unwrap()).unwrap();
    assert_eq!(after, expected);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), public);
    assert!(select(false).0.is_empty());
}

#[test]
fn root_selection_seeds_direct_dependencies_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    let (removed, _) = arb
        .prune_selected(Default::default(), false, &["b".into()], true)
        .unwrap();
    assert_eq!(removed, [DIRECT, B]);
    assert!(root.join(ROOT).is_dir());
    assert!(root.join(A).is_dir());
    assert!(!root.join(DIRECT).exists());
    assert!(!root.join(B).exists());
}

#[test]
fn unknown_or_empty_selection_never_expands_to_all() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    for names in [vec![], vec!["a".into(), "absent".into()]] {
        let err = arb
            .prune_selected(Default::default(), false, &names, true)
            .unwrap_err();
        assert_eq!(err.code, "EWORKSPACES");
    }
    assert!(root.join(A).is_dir() && root.join(B).is_dir() && root.join(DIRECT).is_dir());
}

#[cfg(unix)]
#[test]
fn canonical_member_links_are_traversed_but_never_retired() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    for name in ["a", "b"] {
        std::os::unix::fs::symlink(
            format!("../packages/{name}"),
            root.join("node_modules").join(name),
        )
        .unwrap();
    }
    let (removed, _) = arb
        .prune_selected(Default::default(), false, &["a".into(), "b".into()], false)
        .unwrap();
    assert_eq!(removed, [A, B]);
    for name in ["a", "b"] {
        assert!(root.join("node_modules").join(name).is_symlink());
        assert!(root
            .join("packages")
            .join(name)
            .join("package.json")
            .is_file());
    }
    assert!(root.join(DIRECT).is_dir() && root.join(ROOT).is_dir());
}

#[cfg(unix)]
#[test]
fn reject_redirected_removals_before_any_directory_moves() {
    for outside in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        let arb = project(&root);
        let linked = root.join("packages/b/node_modules/redirect");
        let target = if outside {
            let dir = tmp.path().join("outside");
            package(&dir, "", json!({"name":"outside"}));
            dir
        } else {
            root.join("node_modules/shared")
        };
        std::os::unix::fs::symlink(&target, &linked).unwrap();
        let before = fs::read(root.join(CACHE)).unwrap();
        assert!(arb
            .prune_selected(Default::default(), false, &["a".into(), "b".into()], false)
            .is_err());
        assert!(linked.is_symlink());
        assert!(target.join("package.json").is_file());
        assert!(root.join(A).is_dir() && root.join(B).is_dir());
        assert_eq!(fs::read(root.join(CACHE)).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn redirected_cache_is_rejected_before_prune() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    let saved = root.join("cache-copy");
    fs::rename(root.join(CACHE), &saved).unwrap();
    let before = fs::read(&saved).unwrap();
    std::os::unix::fs::symlink(&saved, root.join(CACHE)).unwrap();
    let err = arb
        .prune_selected(Default::default(), false, &["a".into()], false)
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(root.join(A).is_dir() && root.join(CACHE).is_symlink());
    assert_eq!(fs::read(&saved).unwrap(), before);
}

// reify.js retains actual nodes outside the filter even when they weren't
// present in the ideal tree or the hidden lock from the previous install.
#[test]
fn stale_hidden_lock_includes_new_unselected_extras_without_trusting_manifest_pins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    let prune = |dry| {
        arb.prune_selected(Default::default(), dry, &["a".into()], false)
            .unwrap()
            .0
    };
    let cache =
        || -> Value { serde_json::from_slice(&fs::read(root.join(CACHE)).unwrap()).unwrap() };
    let original = cache();
    let public = fs::read(root.join("package-lock.json")).unwrap();
    let first = "packages/b/node_modules/late";
    let second = "node_modules/another";
    package(
        root,
        first,
        json!({
            "name":"late","version":"2.0.0","license":"ISC",
            "resolved":"file:untrusted.tgz","_integrity":"untrusted","inBundle":true
        }),
    );
    assert_eq!(prune(true), [A]);
    assert_eq!(cache(), original);
    assert_eq!(prune(false), [A]);
    let after = cache();
    assert!(after["packages"].get(A).is_none());
    assert_eq!(
        after["packages"][first],
        json!({"version":"2.0.0","license":"ISC","extraneous":true})
    );
    assert_eq!(after["packages"][B], original["packages"][B]);

    // A second selected prune can have no removals while the unselected
    // inventory changed. Refresh the cache even in that case.
    fs::remove_dir_all(root.join(first)).unwrap();
    package(root, second, json!({"name":"another","version":"1.0.0"}));
    assert!(prune(true).is_empty());
    assert_eq!(cache(), after);
    assert!(prune(false).is_empty());
    let refreshed = cache();
    assert!(refreshed["packages"].get(first).is_none());
    assert_eq!(
        refreshed["packages"][second],
        json!({"version":"1.0.0","extraneous":true})
    );
    assert!(root.join(second).is_dir());
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), public);
}

// npm saves a hidden v3 projection of the surviving installed tree. A
// version 2 dependencies table and uninstalled packages stay public only.
#[test]
fn recreate_missing_cache_from_the_public_lock_and_observed_inventory() {
    for version in [2, 3] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let arb = project(root);
        let path = root.join("package-lock.json");
        let mut lock: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        lock["lockfileVersion"] = version.into();
        if version == 2 {
            lock["dependencies"] = json!({"root-dep":{"version":"1.0.0"}});
        }
        lock["packages"]["node_modules/missing"] = json!({"version":"1.0.0"});
        lock["packages"]["node_modules/shared"]["resolved"] =
            "https://registry.example.test/shared/-/shared-1.0.0.tgz".into();
        let before = lock.to_string();
        fs::write(&path, &before).unwrap();
        fs::remove_file(root.join(CACHE)).unwrap();
        let select = |dry| {
            arb.prune_selected(Default::default(), dry, &["a".into()], false)
                .unwrap()
                .0
        };
        assert_eq!(select(true), [A]);
        assert!(!root.join(CACHE).exists());
        assert_eq!(select(false), [A]);
        let cache: Value = serde_json::from_slice(&fs::read(root.join(CACHE)).unwrap()).unwrap();
        let packages = &cache["packages"];
        assert_eq!(cache["lockfileVersion"], 3);
        assert!(cache.get("dependencies").is_none());
        for loc in ["", A, "node_modules/missing"] {
            assert!(packages.get(loc).is_none(), "{loc}");
        }
        assert_eq!(packages[B], json!({"version":"1.0.0","extraneous":true}));
        assert_eq!(
            packages["node_modules/shared"],
            lock["packages"]["node_modules/shared"]
        );
        assert_eq!(fs::read_to_string(path).unwrap(), before);
    }
}

#[test]
fn mismatched_public_identity_never_seeds_a_missing_cache() {
    for key in [
        "name",
        "version",
        "integrity",
        "resolved",
        "dependencies",
        "bin",
        "scripts",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let arb = project(root);
        fs::remove_file(root.join(CACHE)).unwrap();
        let mut shared = json!({"name":"shared","version":"1.0.0"});
        shared[key] = match key {
            "dependencies" => json!({"extra":"1"}),
            "version" => "2.0.0".into(),
            "bin" => json!({"test":"bin.js"}),
            "scripts" => json!({"install":"unused"}),
            _ => "other".into(),
        };
        package(root, "node_modules/shared", shared);
        let (removed, _) = arb
            .prune_selected(Default::default(), false, &["a".into()], false)
            .unwrap();
        assert_eq!(removed, [A]);
        assert!(!root.join(CACHE).exists(), "{key}");
    }
}

#[cfg(unix)]
#[test]
fn recreate_cache_only_for_matching_workspace_link_destinations() {
    for matches in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let arb = project(root);
        let public = root.join("package-lock.json");
        let mut lock: Value = serde_json::from_slice(&fs::read(&public).unwrap()).unwrap();
        let target = if matches { "packages/a" } else { "packages/b" };
        lock["packages"]["node_modules/a"] = json!({"link":true,"resolved":target});
        fs::write(public, lock.to_string()).unwrap();
        std::os::unix::fs::symlink("../packages/a", root.join("node_modules/a")).unwrap();
        fs::remove_file(root.join(CACHE)).unwrap();
        let (removed, _) = arb
            .prune_selected(Default::default(), false, &["a".into()], false)
            .unwrap();
        assert_eq!(removed, [A]);
        assert_eq!(root.join(CACHE).is_file(), matches);
        if matches {
            let cache: Value =
                serde_json::from_slice(&fs::read(root.join(CACHE)).unwrap()).unwrap();
            assert_eq!(
                cache["packages"]["node_modules/a"],
                lock["packages"]["node_modules/a"]
            );
        }
    }
}

#[test]
fn full_prune_omits_workspace_dev_dependencies_and_retires_root_extras() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    let member = root.join("packages/a/package.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&member).unwrap()).unwrap();
    manifest["devDependencies"]["nested"] = "1".into();
    manifest["dependencies"]["kept"] = "1".into();
    fs::write(member, manifest.to_string()).unwrap();

    let nested = "packages/a/node_modules/nested";
    let kept = "packages/a/node_modules/kept";
    let mut cache: Value = serde_json::from_slice(&fs::read(root.join(CACHE)).unwrap()).unwrap();
    cache["packages"]["packages/a"] = manifest;
    for (loc, name) in [(nested, "nested"), (kept, "kept")] {
        package(root, loc, json!({"name":name,"version":"1.0.0"}));
        cache["packages"][loc] = json!({"version":"1.0.0"});
    }
    cache["packages"][nested]["dev"] = true.into();
    fs::write(root.join(CACHE), cache.to_string()).unwrap();
    let public = fs::read(root.join("package-lock.json")).unwrap();
    let mut options = ReifyOptions::default();
    options.omit.dev = true;
    let preview = arb.prune(options, true).unwrap();
    assert_eq!(
        preview,
        [
            "node_modules/only-a",
            DIRECT,
            ROOT,
            "node_modules/shared-dev",
            A,
            nested,
            B
        ]
    );
    for loc in &preview {
        assert!(root.join(loc).is_dir(), "{loc}");
    }
    assert_eq!(
        fs::read(root.join(CACHE)).unwrap(),
        cache.to_string().as_bytes()
    );
    assert_eq!(arb.prune(options, false).unwrap(), preview);
    for loc in &preview {
        assert!(!root.join(loc).exists(), "{loc}");
        cache["packages"].as_object_mut().unwrap().remove(loc);
    }
    for loc in [
        kept,
        "node_modules/root-dep",
        "node_modules/shared",
        "packages/a",
        "packages/b",
    ] {
        assert!(root.join(loc).join("package.json").is_file(), "{loc}");
    }
    let actual: Value = serde_json::from_slice(&fs::read(root.join(CACHE)).unwrap()).unwrap();
    assert_eq!(actual, cache);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), public);
    assert!(arb.prune(options, true).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn unselected_consumer_does_not_protect_a_selected_members_own_dev_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = project(root);
    let path = root.join("packages/b/package.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["dependencies"]["a"] = "1".into();
    fs::write(&path, manifest.to_string()).unwrap();
    for name in ["a", "b"] {
        std::os::unix::fs::symlink(
            format!("../packages/{name}"),
            root.join("node_modules").join(name),
        )
        .unwrap();
    }
    let mut options = ReifyOptions::default();
    options.omit.dev = true;
    let select = |dry| {
        arb.prune_selected(options, dry, &["a".into()], false)
            .unwrap()
            .0
    };
    let preview = select(true);
    assert_eq!(preview, ["node_modules/only-a", A]);
    assert_eq!(select(false), preview);
    for loc in [B, ROOT, "node_modules/shared-dev", "node_modules/shared"] {
        assert!(root.join(loc).is_dir(), "{loc}");
    }
    for loc in &preview {
        assert!(!root.join(loc).exists(), "{loc}");
    }
    assert!(select(true).is_empty());
}

#[cfg(unix)]
#[test]
fn disabled_members_are_unlinked_with_their_private_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        "",
        json!({
            "name":"root","workspaces":["packages/*"],
            "dependencies":{"shared":"1"},"devDependencies":{"tool":"1"}
        }),
    );
    package(
        root,
        "packages/member",
        json!({
            "name":"member","version":"1.0.0",
            "dependencies":{"shared":"1","nested":"1","hoist":"1"}
        }),
    );
    let nested = "packages/member/node_modules/nested";
    for loc in [
        nested,
        "node_modules/hoist",
        "node_modules/shared",
        "node_modules/tool",
    ] {
        let name = loc.rsplit('/').next().unwrap();
        package(root, loc, json!({"name":name,"version":"1.0.0"}));
    }
    let link = "node_modules/member";
    std::os::unix::fs::symlink("../packages/member", root.join(link)).unwrap();
    let arb = Arborist::new(root);
    let mut options = ReifyOptions::default();
    assert_eq!(
        arb.prune_with_workspaces(options, true, false).unwrap(),
        ["node_modules/hoist", link, nested]
    );
    assert!(root.join(link).is_symlink());
    assert!(root.join(nested).is_dir());
    options.omit.dev = true;
    let expected = ["node_modules/hoist", link, "node_modules/tool", nested];
    let snapshot = arb
        .prune_with_report_snapshot(options, true, false)
        .unwrap();
    assert_eq!(snapshot.removed, expected);
    assert_eq!(
        snapshot.filtered_removals,
        Some(vec!["node_modules/tool".to_owned()])
    );
    assert!(root.join(link).is_symlink());
    assert!(root.join(nested).is_dir());
    assert_eq!(
        arb.prune_with_workspaces(options, false, false).unwrap(),
        expected
    );
    for loc in expected {
        assert!(root.join(loc).symlink_metadata().is_err(), "{loc}");
    }
    assert!(root.join("node_modules/shared/package.json").is_file());
    assert!(root.join("packages/member/package.json").is_file());
}

// npm/cli 7acc3775: workspaceDependencySet includes the link and
// its target. diff.js leaves an unchanged directory link in place.
#[cfg(unix)]
#[test]
fn selected_member_retains_declared_directory_link_while_pruning_extra() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"app","workspaces":["packages/*"]}));
    package(
        root,
        "packages/a",
        json!({
            "name":"a","version":"1.0.0",
            "dependencies":{"kit":"file:../../kit"}
        }),
    );
    package(root, "kit", json!({"name":"kit","version":"1.0.0"}));
    package(root, A, json!({"name":"extra","version":"1.0.0"}));
    fs::create_dir_all(root.join("node_modules")).unwrap();
    symlink("../packages/a", root.join("node_modules/a")).unwrap();
    let link = root.join("node_modules/kit");
    symlink("../kit", &link).unwrap();
    let manifest = root.join("kit/package.json");
    let before = fs::read(&manifest).unwrap();
    let arb = Arborist::new(root);
    for dry in [true, false] {
        let (removed, _) = arb
            .prune_selected(Default::default(), dry, &["a".into()], false)
            .unwrap();
        assert_eq!(removed, [A]);
        assert_eq!(root.join(A).is_dir(), dry);
        assert!(link.is_symlink());
        assert_eq!(
            link.canonicalize().unwrap(),
            root.join("kit").canonicalize().unwrap()
        );
        assert_eq!(fs::read(&manifest).unwrap(), before);
    }
}
