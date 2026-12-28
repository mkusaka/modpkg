//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js (ISC).
//! The TAP snapshots become JSON maps and arrays. Shorten only the test
//! directory name to "case" so Windows temp paths stay below MAX_PATH.
use base64::{engine::general_purpose::STANDARD, Engine};
use modpkg_arborist::Arborist;
use serde_json::Value;
use std::{fs, path::Path};

fn link(target: &Path, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, path).unwrap();
}

fn snapshot(cwd: &Path, actual: Value, fixture: &str) {
    let base = cwd.to_string_lossy().replace('\\', "/");
    let normalized = actual.to_string().replace(&base, "{CWD}");
    let expected: Value = serde_json::from_str(fixture).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&normalized).unwrap(),
        expected
    );
}

#[test]
fn archive_under_a_linked_global_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().canonicalize().unwrap();
    let case = cwd.join("test/arborist/case");
    let prefix = case.join("another-path/global-root");
    fs::create_dir_all(case.join("real-root")).unwrap();
    fs::create_dir_all(prefix.parent().unwrap()).unwrap();
    link(&case.join("real-root"), &prefix);

    let source = "test/fixtures/registry-mocks/content/mkdirp/-/mkdirp-1.0.2.tgz";
    fs::create_dir_all(cwd.join(source).parent().unwrap()).unwrap();
    // Only the name and version of the upstream tarball enter this snapshot.
    let archive = STANDARD
        .decode(concat!(
            "H4sIAAAAAAACA+3NsQrCMBRG4TyK3LnEpA0dfJugQWppGhJ1kb67UQfBuYjg+ZZz+Zeb",
            "/H70x7BNr+pTmaNamal6556tPmuM6973Y7e2bzu1MeoLLuXsc32v/tNNop+C7GQaD0NO",
            "0sg15DLMsU5WG93KogAAAAAAAAAAAAAAAAAAv+cOGgIaYAAoAAA=",
        ))
        .unwrap();
    fs::write(cwd.join(source), archive).unwrap();
    let project = Arborist::new_global(&prefix, &[])
        .unwrap()
        .preview_global_project(&cwd, source, |_| panic!("unexpected registry request"))
        .unwrap();
    // The graph retains the canonical archive URL even when the printable
    // edge below is relative to a different prefix. On Windows this includes
    // the verbatim drive prefix in the portable file://?/C:/... spelling.
    let tree = project.tree();
    let edge = &tree.root().unwrap().edges_out["mkdirp"];
    let child = tree.inventory.get("node_modules/mkdirp").unwrap();
    let path = cwd.join(source).to_string_lossy().replace('\\', "/");
    assert_eq!(edge.spec, format!("file:{path}"));
    assert_eq!(child.package["resolved"], edge.spec);
    assert!(child.dep_valid(&edge.spec), "{}", edge.spec);
    assert!(tree.edge_valid(edge));
    let other = edge.spec.replace("mkdirp-1.0.2.tgz", "mkdirp-1.0.3.tgz");
    assert!(!child.dep_valid(&other));
    snapshot(
        &cwd,
        project.printable(),
        include_str!("fixtures/global-archive-symlink.json"),
    );
}

#[test]
fn explicit_link_argument_resolves_to_its_target() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().canonicalize().unwrap();
    let case = cwd.join("test/arborist/case");
    let root = case.join("my-project");
    let package = case.join("linked-pkg");
    let alias = case.join("global-prefix/lib/node_modules/a");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&package).unwrap();
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    link(&package, &alias);
    let arg = [format!("file:{}", alias.display())];
    let mut arb = Arborist::new(&root);
    assert!(arb.local_package(&arg[0]).is_err());
    assert!(arb.authorize_link_argument(&root, &alias).is_err());
    arb.authorize_link_argument(&case, &alias).unwrap();
    let tree = arb
        .build_ideal_tree_from_disk(&arg, |_| panic!("unexpected registry request"))
        .unwrap();
    snapshot(
        &cwd,
        tree.printable(&root),
        include_str!("fixtures/linked-directory-argument.json"),
    );
    assert!(!root.join("node_modules").exists());

    #[cfg(unix)]
    fs::remove_file(&alias).unwrap();
    #[cfg(windows)]
    fs::remove_dir(&alias).unwrap();
    link(&cwd, &alias);
    let err = arb
        .build_ideal_tree_from_disk(&arg, |_| panic!("unexpected registry request"))
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(arb.authorize_link_argument(&case, &alias).is_err());
}

#[test]
fn internal_link_argument_records_only_the_selected_target_with_install_links() {
    let tmp = tempfile::tempdir().unwrap();
    let boundary = tmp.path().canonicalize().unwrap();
    let root = boundary.join("project");
    let local = root.join("local");
    let alias = boundary.join("alias");
    fs::create_dir_all(&local).unwrap();
    fs::write(
        local.join("package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    link(&local, &alias);
    let mut arb = Arborist::new(&root).with_install_links(true);
    assert_eq!(
        arb.authorize_link_argument(&boundary, &alias).unwrap(),
        "local"
    );
    assert!(arb.authorize_link_argument(&root, &alias).is_err());
}
