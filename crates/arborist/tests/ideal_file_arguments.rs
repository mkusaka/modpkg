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

// npm/cli 7acc3775 build-ideal-tree.js #loadPeerSet and place-dep.js.
// A shallow global archive has no higher slot for w. The owner's direct
// j@1 wins against w's peer j@2 unless strict mode rejects the conflict.
#[test]
fn global_archive_preview_honors_force_over_strict_peers() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("project");
    let prefix = tmp.path().join("global");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&prefix).unwrap();
    // Gzip-compressed ustar with a@1.0.0 depending on j@1 and w@1.
    let bytes = STANDARD
        .decode(concat!(
            "H4sIAAAAAAACA+3Nuw6CQBCF4X0UM7XBRQkkvM0GJgaMy4b1UhDe3QULE2ujhf/X",
            "nJkzxQTXnNxRd+GZWR8Hbz7MJmVRrJm8p7VV9ZqXPs/Lw95srPmCa7y4Mb03/2kS",
            "784qtTjZyk3H2A0+bXlmM5uaVoP6Vn3TaZR6kn65pf6+5jwbAAAAAAAAAAAAAAAA",
            "AMBvPACeDc21ACgAAA==",
        ))
        .unwrap();
    let file = "a-1.0.0.tgz";
    fs::write(cwd.join(file), bytes).unwrap();
    for strict in [false, true] {
        for force in [false, true] {
            let result = Arborist::new_global(&prefix, &[])
                .unwrap()
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force)
                .preview_global_archive(&cwd, file, |edge| {
                    let mut pkg = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
                    if edge.name == "w" {
                        pkg["peerDependencies"] = json!({"j":"2"});
                    }
                    Ok(pkg)
                });
            if strict && !force {
                assert_eq!(result.unwrap_err().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let host = tree.inventory.get("node_modules/a/node_modules/j").unwrap();
            let plugin = tree.inventory.get("node_modules/a/node_modules/w").unwrap();
            assert_eq!(host.version(), "1.0.0");
            assert!(!tree.edge_valid(&plugin.edges_out["j"]));
            assert!(tree.inventory.get("node_modules/j").is_none());
        }
    }
    assert!(!prefix.join("node_modules").exists());
}

// npm/cli 7acc3775 build-ideal-tree.js dedupe-tests inside a global
// tarball. A shallow install can still dedupe below the first level.
#[test]
fn global_archive_preview_forwards_prefer_dedupe() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("project");
    let prefix = tmp.path().join("global");
    fs::create_dir(&cwd).unwrap();
    fs::create_dir(&prefix).unwrap();
    // Gzip-compressed ustar with a@1.0.0 depending on j@1||2 and w@1.
    let bytes = STANDARD
        .decode(concat!(
            "H4sIAAAAAAACA+3Nuw6CQBCF4X0UM7XBXUIw4W02MjFgXAjrpQDe3QUTC2ujhf/XnJkz",
            "xfT+cPJH3fXPzNrYBfNhNimLYs3kPa2z+Wtee+dKtzcba77gGi9+SO/Nfxol+LNKJV62",
            "ctMhNl1Im8tsZlNTa6+h1nBoNEo1SrvcpilPp/syyjwbAAAAAAAAAAAAAAAAAMAPPADd",
            "KEyEACgAAA==",
        ))
        .unwrap();
    let file = "a-1.0.0.tgz";
    fs::write(cwd.join(file), bytes).unwrap();
    for prefer in [false, true] {
        let preview = Arborist::new_global(&prefix, &[])
            .unwrap()
            .with_prefer_dedupe(prefer)
            .preview_global_archive(&cwd, file, |edge| {
                Ok(match (edge.name.as_str(), edge.spec.as_str()) {
                    ("w", "1") => json!({"name":"w","version":"1.0.0","dependencies":{"j":"1"}}),
                    ("j", "1||2") => json!({"name":"j","version":"2.0.0"}),
                    ("j", "1") => json!({"name":"j","version":"1.0.0"}),
                    _ => panic!("{edge:?}"),
                })
            })
            .unwrap();
        let host = preview
            .inventory
            .get("node_modules/a/node_modules/j")
            .unwrap();
        assert_eq!(host.version(), if prefer { "1.0.0" } else { "2.0.0" });
        let nested = "node_modules/a/node_modules/w/node_modules/j";
        assert_eq!(preview.inventory.get(nested).is_none(), prefer);
    }
    assert!(!prefix.join("node_modules").exists());
}
