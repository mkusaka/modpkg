//! Adapted from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js (ISC).
use base64::{engine::general_purpose::STANDARD, Engine};
use modpkg_arborist::Arborist;
use std::fs;

#[test]
fn resolve_file_deps_from_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("root-bundler");
    let prefix = tmp.path().join("global");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&prefix).unwrap();
    let file = "child-1.2.3.tgz";
    // Gzip-compressed ustar containing package/package.json only.
    let bytes = STANDARD
        .decode(concat!(
            "H4sIAAAAAAACA+3NuwoCMRBG4XkUmVpiEsMWvk1Yg66X7LLRbcR3N2ohWIsInq85w9/M",
            "ENt93KTF8KzZlT7Lh9mqCeHR6r3WBv+677tzjfcys/IF53KKY30v/+miOR6TrrTddoe1",
            "znVKY+n6XBdnvFnqVQAAAAAAAAAAAAAAAAAAP+gGURysYwAoAAA=",
        ))
        .unwrap();
    fs::write(cwd.join(file), &bytes).unwrap();
    fs::write(prefix.join(file), b"wrong directory").unwrap();
    let arb = Arborist::new_global(&prefix, &[]).unwrap();
    let tree = arb
        .preview_global_archive(&cwd, file, |_| panic!("unexpected registry request"))
        .unwrap();
    let child = tree.inventory.get("node_modules/child").unwrap();
    let expected = cwd.join(file).to_string_lossy().replace('\\', "/");
    assert_eq!(child.package["resolved"], format!("file:{expected}"));
    assert_eq!(child.version(), "1.2.3");
    let edge = &tree.root().unwrap().edges_out["child"];
    assert!(tree.edge_valid(edge));
    let (_, staged) = Arborist::resolve_global_archive(&cwd, file).unwrap();
    assert_eq!(staged, bytes);
    assert!(!prefix.join("node_modules").exists());
}

// Mirrors test/fixtures/fs-parent-dots. The JSON snapshot translates npm's
// Map and Set instances to objects and arrays without changing path order.
#[test]
fn fs_parent_with_dot_segments() {
    use serde_json::{json, Value};
    use std::path::Path;

    let tmp = tempfile::tempdir().unwrap();
    let boundary = tmp.path().join("x");
    let root = boundary.join("y/z");
    fs::create_dir_all(&root).unwrap();
    for (dir, name) in [("", "x"), ("a", "a"), ("y", "y"), ("y/b", "b")] {
        let folder = boundary.join(dir);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("package.json"),
            json!({"name":name,"version":"1.2.3"}).to_string(),
        )
        .unwrap();
    }
    let manifest = json!({"name":"z","dependencies":{
        "a":"file:../../a","b":"file:../b","y":"file:..","x":"file:../.."
    }});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let mut arb = Arborist::new(&root);
    assert!(arb
        .authorize_directory_within(&boundary, "file:../../..")
        .is_err());
    for spec in ["file:../..", "file:..", "file:../../a", "file:../b"] {
        arb.authorize_directory_within(&boundary, spec).unwrap();
    }
    let tree = arb
        .build_ideal_tree_from_disk(&[], |_| panic!("unexpected registry request"))
        .unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/fs-parent-dots.json")).unwrap();
    let base = Path::new("{CWD}/test/fixtures/fs-parent-dots/x/y/z");
    assert_eq!(tree.printable(base), expected);
    for (name, parent) in [
        ("a", Some("../..")),
        ("b", Some("..")),
        ("x", None),
        ("y", Some("../..")),
    ] {
        let link = tree.link(&format!("node_modules/{name}")).unwrap();
        let target = link.target();
        assert!(tree.inventory.get(&target.location).is_some());
        let actual = tree.ancestry(&target.location).nth(1);
        assert_eq!(actual.map(|node| node.location.as_str()), parent);
    }
}

#[test]
fn parent_directory_link_has_no_project_fs_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("y");
    fs::create_dir(&project).unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"name":"x","version":"1.2.3"}"#,
    )
    .unwrap();
    fs::write(
        project.join("package.json"),
        r#"{"name":"y","version":"1.2.3","dependencies":{"x":"file:../"}}"#,
    )
    .unwrap();
    let mut arb = Arborist::new(&project);
    assert!(arb.local_package("file:../").is_err());
    let target = arb
        .authorize_directory_within(tmp.path(), "file:../")
        .unwrap();
    assert_eq!(target, "..");
    let tree = arb
        .build_ideal_tree_from_disk(&[], |_| panic!("unexpected registry request"))
        .unwrap();
    let parent = tree.link("node_modules/x").unwrap().target();
    assert_eq!(parent.location, "..");
    assert_eq!(parent.name, "x");
    assert!(tree.ancestry(&parent.location).nth(1).is_none());
    let request = &tree.root().unwrap().edges_out["x"];
    assert_eq!(request.raw_spec, "file:../");
    assert!(tree.edge_valid(request));
}
