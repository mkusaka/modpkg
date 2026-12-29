//! Ports of workspaces/arborist/test/get-workspace-nodes.js.
use modpkg_arborist::{Arborist, Tree};

fn fixture() -> Tree {
    let dir = tempfile::tempdir().unwrap();
    let lock = include_str!("fixtures/shared-deps-virtual/package-lock.json");
    std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
    Arborist::new(dir.path()).load_virtual().unwrap()
}

#[test]
fn basic() {
    let tree = fixture();
    let nodes = tree.workspace_nodes(tree.root().unwrap(), &["a"], |_, msg| panic!("{msg}"));
    let link = tree.inventory.get("node_modules/a").unwrap();
    let target = tree.inventory.get(link.target.as_deref().unwrap()).unwrap();
    assert_eq!(nodes.len(), 1);
    assert!(std::ptr::eq(nodes[0], target));
}

fn warning(tree: &Tree, owner: &str, name: &str, expected: &str) {
    let mut warnings = Vec::new();
    let root = tree.inventory.get(owner).unwrap();
    let nodes = tree.workspace_nodes(root, &[name], |scope, message| {
        assert_eq!(scope, "workspaces");
        warnings.push(message.to_owned());
    });
    assert!(nodes.is_empty());
    assert_eq!(warnings, [expected]);
}

#[test]
fn no_map() {
    let tree = fixture();
    warning(
        &tree,
        "packages/b",
        "xyz",
        "filter set, but no workspaces present",
    );
}

// npm/cli 7acc3775: _setWorkspaces only assigns nonempty discovery results.
#[test]
fn unmatched_workspace_glob_warns_once_for_the_entire_filter() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    let tree = Arborist::new(dir.path()).load_actual_force().unwrap();
    let mut warnings = Vec::new();
    let root = tree.root().unwrap();
    let nodes = tree.workspace_nodes(root, &["a", "b"], |scope, msg| {
        assert_eq!(scope, "workspaces");
        warnings.push(msg.to_owned());
    });
    assert!(nodes.is_empty());
    assert_eq!(warnings, ["filter set, but no workspaces present"]);
}

#[test]
fn unknown_name() {
    warning(
        &fixture(),
        "",
        "xyz",
        "xyz in filter set, but not in workspaces",
    );
}

#[test]
fn detached_target() {
    let mut tree = fixture();
    tree.inventory.delete("packages/c").unwrap();
    warning(
        &tree,
        "",
        "c",
        "c in filter set, but no workspace folder present",
    );
}
