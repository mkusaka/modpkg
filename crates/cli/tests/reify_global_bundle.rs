//! npm/cli workspaces/arborist/test/arborist/reify.js:1685.
use std::{fs, path::Path, process::Command};

// Exact test/fixtures/bundle.tgz from npm/cli, ISC.
// Git blob d7a1d3b2ccb11102cc68e7fbe3cf1bc1de9ee987. Neither the bundle
// nor its child has a version. Preserve the raw child manifest bytes.
const ARCHIVE: &[u8] = b"\
    \x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff\xed\x94\xcf\x0a\xc2\x30\x0c\xc6\x3d\xef\
    \x29\x42\xcf\xe2\xda\xd9\x75\xe0\xd9\xb7\x10\x91\xba\x06\x51\xb7\x6e\x58\x77\x1a\
    \x7b\x77\xbb\x3f\x28\x53\x41\x61\x32\x15\xfa\xbb\xa4\x24\x1f\x69\x4a\xf9\x92\xcb\
    \xf8\x28\x77\xe8\xeb\x4c\xe1\x26\xcd\x54\x91\xa0\xf1\x15\xe6\x7e\xde\x16\x66\x07\
    \x93\xe9\xc9\x30\x28\xa5\x82\x73\x78\x96\x6f\x08\x6c\x6d\x1e\x0a\xca\x98\x10\xd4\
    \x9e\x29\xe3\x91\x88\x6c\x1c\x78\xef\x5b\x14\xe6\x2c\x4f\x76\x94\xa1\x7d\xda\xa7\
    \xc0\x35\xfe\x09\xa5\x07\x40\xb4\x4c\x91\x2c\x80\xd8\x7f\x27\x5e\xe5\x7d\x7b\x26\
    \xc7\x78\x74\x36\xff\xa4\xdd\x1f\x78\xe1\x7f\x16\xd2\x7b\xff\xb3\x90\x07\xce\xff\
    \x63\xd0\xf3\xff\xb6\xd0\x2a\x41\x32\xad\x73\xed\x59\x2d\x31\x47\xad\x50\xc7\x7b\
    \x34\x56\xb2\xb2\x25\xe8\x16\x05\xc0\xba\x51\xaa\xbe\xa4\xbc\x49\x6c\xcb\x5a\x56\
    \xb9\x9d\xe2\x70\x38\x1c\x3f\xc7\x05\xb1\x44\x31\x75\x00\x0c\x00\x00";
const CHILD: &str = "{\n  \"name\": \"dep\"\n}\n";

fn install(root: &Path, success: bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .args(["install", "--global", "--prefix"])
        .arg(root.join("prefix"))
        .args(["--offline", "--ignore-scripts", "file:bundle.tgz"])
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{out:?}");
    if !success {
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains("EEXIST"), "{error}");
    }
}

#[test]
fn keep_root_bundled_dependencies_in_global_update() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(root.join("bundle.tgz"), ARCHIVE).unwrap();
    let parent = root.join(if cfg!(windows) {
        "prefix/node_modules/bundle"
    } else {
        "prefix/lib/node_modules/bundle"
    });
    let child = parent.join("node_modules/dep/package.json");
    for _ in 0..2 {
        install(root, true);
        assert_eq!(fs::read_to_string(&child).unwrap(), CHILD);
    }
    assert!(!root.join("package-lock.json").exists());

    // A versionless directory with additional files is not a known install.
    let marker = parent.join("user-file");
    fs::write(&marker, "keep").unwrap();
    install(root, false);
    assert_eq!(fs::read_to_string(marker).unwrap(), "keep");
    assert_eq!(fs::read_to_string(child).unwrap(), CHILD);
}

#[test]
fn versionless_archive_is_not_a_regular_project_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("bundle.tgz"), ARCHIVE).unwrap();
    let err = modpkg_pacote::file::manifest(root, "file:bundle.tgz").unwrap_err();
    assert_eq!(err, "missing tarball package version");
}

#[test]
fn unversioned_children_require_a_direct_global_archive() {
    use modpkg_arborist::{Arborist, InstallStrategy};
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let spec = "file:bundle.tgz";
    fs::write(root.join("bundle.tgz"), ARCHIVE).unwrap();
    let project = json!({"private":true,"dependencies":{"bundle":spec}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let manifest = modpkg_pacote::file::global_manifest(root, spec).unwrap();
    let build = |arb: &Arborist, parent: &serde_json::Value| {
        arb.build_ideal_tree_with_bundles(
            project.clone(),
            None,
            &[],
            |edge| {
                assert_eq!(edge.name, "bundle");
                Ok(parent.clone())
            },
            |_, dir| {
                modpkg_pacote::extract(ARCHIVE, dir).unwrap();
                Ok(())
            },
        )
    };
    let local = Arborist::new(root)
        .with_install_strategy(InstallStrategy::Shallow)
        .with_global_scripts();
    let global = Arborist::new_global(root, &[]).unwrap();
    let tree = build(&global, &manifest).unwrap();
    global.validate_ideal(&tree, Default::default()).unwrap();
    assert!(local.validate_ideal(&tree, Default::default()).is_err());
    let err = build(&local, &manifest).unwrap_err();
    assert_eq!(err.code, "EINVALIDBUNDLE");

    for field in ["version", "dependencies", "integrity"] {
        let mut parent = manifest.clone();
        match field {
            "version" => parent[field] = "1.0.0".into(),
            "dependencies" => parent[field]["dep"] = "^1".into(),
            _ => parent[field] = serde_json::Value::Null,
        }
        let err = build(&global, &parent).unwrap_err();
        assert_eq!(err.code, "EINVALIDBUNDLE", "{field}");
    }
}
