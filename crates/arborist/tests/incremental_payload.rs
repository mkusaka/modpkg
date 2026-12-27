//! Incremental installs against a partial checkout with no hidden lockfile.
use modpkg_arborist::{Arborist, Error, Node};
use serde_json::json;
use std::{fs, path::Path};

const MANIFEST: &str = r#"{"name":"foo","version":"1.2.3","main":"lib/index.js"}"#;
const SOURCE: &str = "module.exports = 42;\n";
const IGNORE: &[u8] = b"*\r\n!foo/\r\n!foo/**\r\n";

fn payload(path: &Path) {
    fs::create_dir_all(path.join("lib")).unwrap();
    fs::write(path.join("package.json"), MANIFEST).unwrap();
    fs::write(path.join("lib/index.js"), SOURCE).unwrap();
}

fn archive(node: &Node, dest: &Path) -> Result<(), Error> {
    assert_eq!(node.name, "foo");
    payload(dest);
    fs::write(dest.join("README.md"), "usage").unwrap();
    fs::write(dest.join("lib/index.d.ts"), "declare const value: number;").unwrap();
    Ok(())
}

fn checkout() -> (tempfile::TempDir, Arborist) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"dependencies":{"foo":"*"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":manifest,
        "node_modules/foo":{"version":"1.2.3","resolved":"https://registry.npmjs.org/foo/-/foo-1.2.3.tgz","integrity":"sha512-fixture"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let modules = root.join("node_modules");
    payload(&modules.join("foo"));
    fs::write(modules.join(".gitignore"), IGNORE).unwrap();
    assert!(!modules.join(".package-lock.json").exists());
    let arb = Arborist::new(root);
    (tmp, arb)
}

fn incremental(arb: &Arborist) -> bool {
    arb.reify_incremental(arb.load_virtual().unwrap(), Default::default(), archive)
        .unwrap()
        .1
}

fn check_package(path: &Path, full: bool) {
    assert_eq!(
        fs::read_to_string(path.join("package.json")).unwrap(),
        MANIFEST
    );
    assert_eq!(
        fs::read_to_string(path.join("lib/index.js")).unwrap(),
        SOURCE
    );
    for (file, contents) in [
        ("README.md", "usage"),
        ("lib/index.d.ts", "declare const value: number;"),
    ] {
        if full {
            assert_eq!(fs::read_to_string(path.join(file)).unwrap(), contents);
        } else {
            assert!(path
                .join(file)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        }
    }
}

#[test]
fn preserve_trimmed_checkout_and_gitignore_only_on_incremental_install() {
    let (_tmp, arb) = checkout();
    let modules = arb.path.join("node_modules");
    let dir = modules.join("foo");
    assert!(!incremental(&arb));
    check_package(&dir, false);
    assert_eq!(fs::read(modules.join(".gitignore")).unwrap(), IGNORE);
    assert!(modules.join(".package-lock.json").is_file());
    assert!(incremental(&arb));
    check_package(&dir, false);
    arb.reify(archive).unwrap();
    check_package(&dir, true);
    assert!(!modules.join(".gitignore").exists());
}

#[test]
fn clean_install_of_checkout_always_extracts_complete_archive() {
    let (_tmp, arb) = checkout();
    arb.reify(archive).unwrap();
    check_package(&arb.path.join("node_modules/foo"), true);
    assert!(!arb.path.join("node_modules/.gitignore").exists());
}

#[test]
fn changed_payload_or_manifest_requires_full_replacement() {
    for (file, changed) in [
        ("lib/index.js", "module.exports = 43;\n"),
        (
            "package.json",
            r#"{"name":"foo","version":"1.2.3","main":"lib/other.js"}"#,
        ),
        ("lib/extra.js", "not in archive"),
    ] {
        let (_tmp, arb) = checkout();
        let dir = arb.path.join("node_modules/foo");
        fs::write(dir.join(file), changed).unwrap();
        assert!(!incremental(&arb));
        check_package(&dir, true);
        assert!(!dir.join("lib/extra.js").exists());
    }
}

#[cfg(unix)]
#[test]
fn symlinked_checkout_entries_are_never_retained() {
    use std::os::unix::fs::symlink;
    for entry in ["foo/lib/index.js", "foo/lib", "foo/package.json", "foo"] {
        let (tmp, arb) = checkout();
        let modules = arb.path.join("node_modules");
        let outside = tmp.path().join("outside");
        fs::rename(modules.join(entry), &outside).unwrap();
        symlink(&outside, modules.join(entry)).unwrap();
        let ignore = tmp.path().join("ignore");
        fs::rename(modules.join(".gitignore"), &ignore).unwrap();
        symlink(&ignore, modules.join(".gitignore")).unwrap();
        assert!(!incremental(&arb));
        assert!(!modules.join(entry).is_symlink());
        check_package(&modules.join("foo"), true);
        assert!(modules
            .join(".gitignore")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        assert_eq!(fs::read(&ignore).unwrap(), IGNORE);
        assert!(outside.exists());
    }
}

// npm/cli workspaces/arborist/test/diff.js:466.
#[test]
fn version_change_without_integrity_or_resolved() {
    let (_tmp, arb) = checkout();
    let dir = arb.path.join("node_modules/foo");
    fs::write(dir.join("package.json"), MANIFEST.replace("1.2.3", "1.0.0")).unwrap();
    let sparse = json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"foo":"*"}},"node_modules/foo":{"version":"1.2.3"}
    }});
    fs::write(arb.path.join("package-lock.json"), sparse.to_string()).unwrap();
    assert!(!incremental(&arb));
    check_package(&dir, true);
}

// npm/cli workspaces/arborist/test/diff.js:442.
#[test]
fn removed_patch_requires_reextraction_when_registry_metadata_is_unchanged() {
    let (_tmp, arb) = checkout();
    let original = arb.load_virtual().unwrap();
    let root = json!({"dependencies":{"foo":"*"},"patchedDependencies":{"foo@1.2.3":"foo.patch"}});
    fs::write(arb.path.join("package.json"), root.to_string()).unwrap();
    fs::write(arb.path.join("foo.patch"),"--- a/lib/index.js\n+++ b/lib/index.js\n@@ -1 +1 @@\n-module.exports = 42;\n+module.exports = 43;\n").unwrap();
    let patched = arb
        .build_ideal_tree_at(root, Some(&original), &[], |_| panic!("locked version"))
        .unwrap();
    let dir = arb.path.join("node_modules/foo");
    let file = dir.join("lib/index.js");
    arb.reify_tree(patched, Default::default(), archive)
        .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "module.exports = 43;\n");
    fs::write(
        arb.path.join("package.json"),
        r#"{"dependencies":{"foo":"*"}}"#,
    )
    .unwrap();
    assert!(!incremental(&arb));
    check_package(&dir, true);
    assert!(incremental(&arb));
}

#[test]
fn unreadable_cache_is_not_a_trimmed_checkout() {
    let (_tmp, arb) = checkout();
    let modules = arb.path.join("node_modules");
    fs::write(modules.join(".package-lock.json"), "{").unwrap();
    assert!(!incremental(&arb));
    check_package(&modules.join("foo"), true);
    assert_eq!(fs::read(modules.join(".gitignore")).unwrap(), IGNORE);
}

#[test]
fn incomplete_entry_point_is_repaired() {
    let (tmp, arb) = checkout();
    let path = tmp.path().join("node_modules/foo");
    fs::remove_file(path.join("lib/index.js")).unwrap();
    incremental(&arb);
    check_package(&path, true);
}

#[test]
fn missing_bin_link_forces_a_complete_payload() {
    let (tmp, arb) = checkout();
    let path = tmp.path().join("node_modules/foo");
    let manifest = r#"{"name":"foo","version":"1.2.3","bin":{"foo":"lib/index.js"}}"#;
    fs::write(path.join("package.json"), manifest).unwrap();
    arb.reify_incremental(
        arb.load_virtual().unwrap(),
        Default::default(),
        |node, dest| {
            archive(node, dest)?;
            fs::write(dest.join("package.json"), manifest).unwrap();
            Ok(())
        },
    )
    .unwrap();
    assert!(path.join("README.md").is_file());
    assert!(tmp.path().join("node_modules/.bin/foo").is_file());
}

#[test]
fn repair_indirect_entry_points_before_trimming() {
    for fields in [
        json!({"main":"lib/index"}),
        json!({"main":"lib"}),
        json!({"exports":{".":{"require":"./lib/index.js"}}}),
        json!({"exports":[{"default":"./lib/index.js"}]}),
        json!({"directories":{"bin":"lib"}}),
        // Sparse lock metadata can omit hasInstallScript. No lifecycle
        // script is authorized to run in this fixture.
        json!({"scripts":{"install":"node lib/index.js"}}),
    ] {
        let (_tmp, arb) = checkout();
        let dir = arb.path.join("node_modules/foo");
        let mut manifest = fields;
        manifest["name"] = json!("foo");
        manifest["version"] = json!("1.2.3");
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        fs::remove_file(dir.join("lib/index.js")).unwrap();
        arb.reify_incremental(
            arb.load_virtual().unwrap(),
            Default::default(),
            |node, dest| {
                archive(node, dest)?;
                fs::write(dest.join("package.json"), manifest.to_string()).unwrap();
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("lib/index.js")).unwrap(),
            SOURCE,
            "{manifest}"
        );
        assert!(dir.join("README.md").is_file(), "{manifest}");
    }
}

// npm 12.2.3 keeps build cache files during dependency changes but cleans
// them during ci. Installed shims and lock metadata belong to the new tree.
#[test]
fn incremental_preserves_unmanaged_dotfiles_and_caches_until_ci() {
    let (_tmp, arb) = checkout();
    let modules = arb.path.join("node_modules");
    fs::create_dir_all(modules.join(".cache/tool/empty")).unwrap();
    fs::write(modules.join(".cache/tool/asset"), b"cached\0asset").unwrap();
    fs::write(modules.join(".marker"), "ready").unwrap();
    fs::create_dir(modules.join(".bin")).unwrap();
    fs::write(modules.join(".bin/obsolete"), "obsolete").unwrap();
    fs::write(modules.join(".package-lock.json"), "invalid").unwrap();
    assert!(!incremental(&arb));
    assert_eq!(
        fs::read(modules.join(".cache/tool/asset")).unwrap(),
        b"cached\0asset"
    );
    assert!(modules.join(".cache/tool/empty").is_dir());
    assert_eq!(
        fs::read_to_string(modules.join(".marker")).unwrap(),
        "ready"
    );
    assert!(modules.join(".bin").is_dir());
    assert!(!modules.join(".bin/obsolete").exists());
    assert_ne!(
        fs::read_to_string(modules.join(".package-lock.json")).unwrap(),
        "invalid"
    );
    arb.reify(archive).unwrap();
    for path in [".marker", ".cache", ".gitignore", ".bin"] {
        assert!(!modules.join(path).exists());
    }
}

#[cfg(unix)]
#[test]
fn incremental_does_not_follow_cache_links() {
    use std::os::unix::fs::symlink;
    let (tmp, arb) = checkout();
    let modules = arb.path.join("node_modules");
    let outside = tmp.path().join("elsewhere");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("source"), "original").unwrap();
    fs::create_dir(modules.join(".cache")).unwrap();
    symlink(&outside, modules.join(".linked")).unwrap();
    symlink(&outside, modules.join(".bin")).unwrap();
    symlink(&outside, modules.join(".cache/sub")).unwrap();
    symlink(outside.join("source"), modules.join(".cache/asset")).unwrap();
    symlink(".", modules.join(".cache/loop")).unwrap();
    assert!(!incremental(&arb));
    assert!(modules.join(".linked").symlink_metadata().is_err());
    assert!(modules.join(".bin").symlink_metadata().is_err());
    assert_eq!(fs::read_dir(modules.join(".cache")).unwrap().count(), 0);
    assert_eq!(
        fs::read_to_string(outside.join("source")).unwrap(),
        "original"
    );
}

#[cfg(unix)]
#[test]
fn incremental_preserves_private_cache_modes() {
    use std::os::unix::fs::PermissionsExt;
    let (_tmp, arb) = checkout();
    let modules = arb.path.join("node_modules");
    fs::create_dir_all(modules.join(".cache/tool")).unwrap();
    fs::write(modules.join(".cache/tool/file"), "private").unwrap();
    fs::write(modules.join(".marker"), "ready").unwrap();
    let modes = [
        (".cache", 0o700),
        (".cache/tool", 0o750),
        (".cache/tool/file", 0o600),
        (".marker", 0o640),
    ];
    for (path, mode) in modes {
        fs::set_permissions(modules.join(path), fs::Permissions::from_mode(mode)).unwrap();
    }
    assert!(!incremental(&arb));
    for (path, mode) in modes {
        assert_eq!(
            fs::metadata(modules.join(path))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            mode,
            "{path}"
        );
    }
}

#[test]
fn wide_checkout_keeps_verified_files_and_preserves_only_real_omissions() {
    let (_tmp, arb) = checkout();
    let folder = arb.path.join("node_modules/foo/lib");
    for i in 0..520 {
        fs::write(folder.join(format!("part-{i}")), i.to_string()).unwrap();
    }
    let wide = |node: &Node, dest: &Path| {
        archive(node, dest)?;
        for i in 0..521 {
            fs::write(dest.join(format!("lib/part-{i}")), i.to_string()).unwrap();
        }
        Ok(())
    };
    let run = || {
        arb.reify_incremental(arb.load_virtual().unwrap(), Default::default(), wide)
            .unwrap()
            .1
    };
    assert!(!run());
    for i in 0..520 {
        assert_eq!(
            fs::read_to_string(folder.join(format!("part-{i}"))).unwrap(),
            i.to_string()
        );
    }
    assert!(!folder.join("part-520").exists());
    assert!(run());

    // A same-length mismatch still requires the entire verified archive.
    fs::remove_file(arb.path.join("node_modules/.package-lock.json")).unwrap();
    fs::write(folder.join("part-519"), "cor").unwrap();
    assert!(!run());
    assert_eq!(fs::read(folder.join("part-519")).unwrap(), b"519");
    assert_eq!(fs::read(folder.join("part-520")).unwrap(), b"520");
}
