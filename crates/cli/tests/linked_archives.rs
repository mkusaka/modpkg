//! npm 12.2.3 linked installs keep logical public pins and derive store keys
//! from absolute file: URLs. These tarballs are authored entirely in this test.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], ok: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .args(["--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    assert_eq!(output.status.success(), ok, "{args:?} {output:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn read(root: &Path, location: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(location)).unwrap()).unwrap()
}

fn manifest(root: &Path, dir: &str, pkg: Value) {
    let path = root.join(dir);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn pack(root: &Path) {
    run(root, &["pack", "./source"], true);
    fs::rename(root.join("pkg-1.0.0.tgz"), root.join("pkg.tgz")).unwrap();
}

#[test]
fn workspace_archive_resolves_relative_to_member_and_replays() {
    for shared in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut pkg = json!({"name":"app","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"w":"*"}});
        if shared {
            pkg["dependencies"]["pkg"] = "file:pkg.tgz".into();
        }
        manifest(root, "", pkg);
        manifest(
            root,
            "packages/w",
            json!({"name":"w","version":"1.0.1","dependencies":{"pkg":"file:../../pkg.tgz"}}),
        );
        manifest(
            root,
            "source",
            json!({"name":"pkg","version":"1.0.0","license":"MIT"}),
        );
        pack(root);
        let mut saved = None;
        for cmd in ["install", "ci", "install"] {
            run(root, &[cmd, "--install-strategy=linked"], true);
            let lock = read(root, "package-lock.json");
            let current = fs::read(root.join("package-lock.json")).unwrap();
            assert_eq!(&current, saved.get_or_insert_with(|| current.clone()));
            assert_eq!(
                lock["packages"]["node_modules/pkg"]["resolved"],
                "file:pkg.tgz"
            );
            assert_eq!(
                lock["packages"]["packages/w"]["dependencies"]["pkg"],
                "file:../../pkg.tgz"
            );
            let linked = root.join("packages/w/node_modules/pkg");
            assert!(linked.is_symlink());
            let physical = linked.canonicalize().unwrap();
            assert!(physical.starts_with(root.join("node_modules/.store").canonicalize().unwrap()));
            assert_eq!(read(&physical, "package.json")["name"], "pkg");
            let root_link = root.join("node_modules/pkg");
            assert_eq!(root_link.exists(), shared);
            if shared {
                assert_eq!(root_link.canonicalize().unwrap(), physical);
            }
        }
    }
}

#[test]
fn linked_replays_implicit_bundles_without_changing_hoisted_locks() {
    for initial in ["linked", "hoisted"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        manifest(
            root,
            "",
            json!({"name":"app","dependencies":{"pkg":"file:pkg.tgz"}}),
        );
        manifest(
            root,
            "source",
            json!({"name":"pkg","version":"1.0.0","dependencies":{"isexe":"^1"},"bundleDependencies":["isexe"]}),
        );
        manifest(
            root,
            "source/node_modules/isexe",
            json!({"name":"isexe","version":"1.0.0"}),
        );
        pack(root);
        run(root, &["install", "--install-strategy", initial], true);
        let file = root.join("package-lock.json");
        let saved = fs::read(&file).unwrap();
        let packages = &read(root, "package-lock.json")["packages"];
        assert_eq!(
            packages
                .get("node_modules/pkg/node_modules/isexe")
                .is_some(),
            initial == "hoisted"
        );
        if initial == "linked" {
            assert!(
                run(root, &["ci", "--install-strategy=hoisted"], false).contains("EINVALIDBUNDLE")
            );
        }
        for cmd in ["ci", "install", "ci"] {
            run(root, &[cmd, "--install-strategy=linked"], true);
            assert_eq!(fs::read(&file).unwrap(), saved);
            assert_eq!(
                read(root, "node_modules/pkg/node_modules/isexe/package.json")["version"],
                "1.0.0"
            );
            assert!(!root.join("node_modules/isexe").exists());
            let hidden = read(root, "node_modules/.package-lock.json");
            assert!(
                hidden["packages"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|name| !name.ends_with("/isexe"))
            );
        }
    }
}

// Workspace membership and path normalization must both be checked. A
// syntactically identical dependency declared by a non-workspace local link
// does not authorize extracting the project archive.
#[test]
fn workspace_archive_requires_a_trusted_path_and_declaration() {
    for case in ["escape", "unrelated-link", "modified-lock", "symlink"] {
        if case == "symlink" && !cfg!(unix) {
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("app");
        let root = project.as_path();
        let pkg = if case == "unrelated-link" {
            json!({"name":"app","dependencies":{"w":"file:packages/w"}})
        } else {
            json!({"name":"app","workspaces":["packages/*"],"dependencies":{"w":"*"}})
        };
        manifest(root, "", pkg);
        let requested = if case == "escape" {
            "file:../../../pkg.tgz"
        } else {
            "file:../../pkg.tgz"
        };
        manifest(
            root,
            "packages/w",
            json!({"name":"w","version":"1.0.0","dependencies":{"pkg":requested}}),
        );
        manifest(root, "source", json!({"name":"pkg","version":"1.0.0"}));
        pack(root);
        let archive = root.join("pkg.tgz");
        let outside = tmp.path().join("pkg.tgz");
        fs::copy(&archive, &outside).unwrap();
        #[cfg(unix)]
        if case == "symlink" {
            fs::remove_file(&archive).unwrap();
            std::os::unix::fs::symlink(&outside, &archive).unwrap();
        }
        let linked = "--install-strategy=linked";
        if case == "modified-lock" {
            run(root, &["install", linked], true);
            let mut lock = read(root, "package-lock.json");
            lock["packages"]["node_modules/pkg"]["resolved"] = "file:other.tgz".into();
            fs::copy(&archive, root.join("other.tgz")).unwrap();
            fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
            assert!(run(root, &["ci", linked], false).contains("EINVALIDLOCATION"));
        } else {
            let code = if case == "symlink" {
                "EINVALIDLOCATION"
            } else {
                "ENOTSUP"
            };
            assert!(run(root, &["install", linked], false).contains(code));
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules").exists());
        }
    }
}

#[test]
fn partial_bundle_members_are_not_replaced_from_the_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        "",
        json!({"name":"app","dependencies":{"pkg":"file:pkg.tgz"}}),
    );
    manifest(
        root,
        "source",
        json!({"name":"pkg","version":"1.0.0","dependencies":{"left":"1","right":"1"},"bundleDependencies":["left","right"]}),
    );
    for name in ["left", "right"] {
        manifest(
            root,
            &format!("source/node_modules/{name}"),
            json!({"name":name,"version":"1.0.0"}),
        );
    }
    pack(root);
    run(root, &["install", "--install-strategy=hoisted"], true);
    let mut lock = read(root, "package-lock.json");
    assert!(
        lock["packages"]
            .as_object_mut()
            .unwrap()
            .remove("node_modules/pkg/node_modules/right")
            .is_some()
    );
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    assert!(run(root, &["ci", "--install-strategy=linked"], false).contains("EINVALIDBUNDLE"));
}
