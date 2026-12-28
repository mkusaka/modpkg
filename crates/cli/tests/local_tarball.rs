//! Local archive flow from npm/cli test/lib/commands/install.js.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, args: &[&str], success: bool) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    out
}

fn fixture(root: &Path) {
    fs::create_dir_all(root.join("source")).unwrap();
    fs::create_dir_all(root.join("vendor")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join("source/package.json"),
        r#"{"name":"@test/foo","version":"1.2.3"}"#,
    )
    .unwrap();
    fs::write(root.join("source/test.js"), "fixture").unwrap();
    run(
        root,
        &["pack", "./source", "--pack-destination", "vendor"],
        true,
    );
}

#[test]
fn install_local_scoped_tarball_and_verify_frozen_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let file = "vendor/test-foo-1.2.3.tgz";
    run(
        root,
        &["install", "--offline", "./vendor/test-foo-1.2.3.tgz"],
        true,
    );
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["dependencies"],
        json!({"@test/foo":"file:vendor/test-foo-1.2.3.tgz"})
    );
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let json: Value = serde_json::from_slice(&lock).unwrap();
    let pkg = &json["packages"]["node_modules/@test/foo"];
    assert_eq!(pkg["resolved"], format!("file:{file}"));
    assert_eq!(pkg["version"], "1.2.3");
    assert!(pkg["integrity"].as_str().unwrap().starts_with("sha512-"));
    let installed = root.join("node_modules/@test/foo");
    assert!(!installed.is_symlink());
    assert_eq!(
        fs::read_to_string(installed.join("test.js")).unwrap(),
        "fixture"
    );
    fs::remove_dir_all(root.join("node_modules")).unwrap();
    run(root, &["ci", "--offline"], true);
    assert_eq!(
        fs::read_to_string(installed.join("test.js")).unwrap(),
        "fixture"
    );
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    fs::write(root.join(file), "modified").unwrap();
    let out = run(root, &["ci", "--offline"], false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EINTEGRITY"),
        "{out:?}"
    );
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
}

#[test]
fn install_existing_manifest_and_reject_parent_tarball() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("package.json"), "{}").unwrap();
    run(
        &nested,
        &["install", "--offline", "../vendor/test-foo-1.2.3.tgz"],
        false,
    );
    assert!(!nested.join("package-lock.json").exists());
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","dependencies":{"@test/foo":"file:vendor/test-foo-1.2.3.tgz"}}"#,
    )
    .unwrap();
    run(root, &["install", "--offline"], true);
    assert_eq!(
        fs::read_to_string(root.join("node_modules/@test/foo/test.js")).unwrap(),
        "fixture"
    );
}

#[test]
fn no_save_and_section_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fixture(root);
    let orig = fs::read(root.join("package.json")).unwrap();
    let file = "./vendor/test-foo-1.2.3.tgz";
    run(root, &["--offline", "i", "--no-save", file], true);
    assert!(root.join("node_modules/@test/foo/test.js").is_file());
    assert_eq!(fs::read(root.join("package.json")).unwrap(), orig);
    assert!(!root.join("package-lock.json").exists());
    for (option, key) in [
        ("-O", "optionalDependencies"),
        ("-D", "devDependencies"),
        ("-P", "dependencies"),
    ] {
        run(root, &["instal", "--offline", option, file], true);
        let pkg: Value =
            serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
        assert_eq!(pkg[key]["@test/foo"], "file:vendor/test-foo-1.2.3.tgz");
        // npm 12.2.3 preserves the optional declaration on a subsequent
        // --save-dev. An explicit --save-prod clears both declarations.
        let mut expected = json!({"name":"app","version":"1.0.0"});
        if option == "-D" {
            expected["optionalDependencies"] =
                json!({"@test/foo":"file:vendor/test-foo-1.2.3.tgz"});
        }
        expected[key] = json!({"@test/foo":"file:vendor/test-foo-1.2.3.tgz"});
        assert_eq!(pkg, expected, "{option}");
    }
    run(root, &["clean-install", "--offline"], true);
}

#[test]
fn first_add_creates_manifest_only_after_success() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    fs::remove_file(root.join("package.json")).unwrap();
    run(
        root,
        &["install", "./vendor/missing.tgz", "--offline"],
        false,
    );
    assert!(!root.join("package.json").exists());
    let archive = "./vendor/test-foo-1.2.3.tgz";
    run(root, &["install", archive, "--offline", "--dry-run"], true);
    assert!(!root.join("package.json").exists());
    run(root, &["install", archive, "--offline"], true);
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        manifest,
        json!({"dependencies":{"@test/foo":"file:vendor/test-foo-1.2.3.tgz"}})
    );
    run(root, &["ci", "--offline"], true);
}

#[test]
fn disabled_lock_ignores_invalid_existing_lock_and_describes_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    fs::write(root.join("package-lock.json"), "invalid").unwrap();
    let file = "./vendor/test-foo-1.2.3.tgz";
    let out = run(
        root,
        &["install", file, "--no-package-lock", "--offline", "--json"],
        true,
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["add"][0]["name"], "@test/foo");
    assert_eq!(report["added"], 1);
    assert_eq!(report["change"], json!([]));
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        "invalid"
    );
    assert!(root.join("node_modules/@test/foo/test.js").exists());
    let out = run(
        root,
        &[
            "rm",
            "@test/foo",
            "--no-package-lock",
            "--offline",
            "--json",
        ],
        true,
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["remove"][0]["version"], "1.2.3");
    assert_eq!(report["removed"], 1);
}

#[test]
fn lock_only_skips_tree_and_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let file = "./vendor/test-foo-1.2.3.tgz";
    let out = run(
        root,
        &[
            "install",
            file,
            "--package-lock-only",
            "--offline",
            "--json",
        ],
        true,
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["added"], 0);
    assert!(!root.join("node_modules").exists());
    assert!(root.join("package-lock.json").is_file());
    run(root, &["ci", "--offline"], true);
}

fn transitive_fixture(root: &Path) {
    fixture(root);
    fs::write(root.join("source/package.json"),r#"{"name":"parent","version":"1.0.0","dependencies":{"@test/foo":"file:test-foo-1.2.3.tgz"}}"#).unwrap();
    run(
        root,
        &["pack", "./source", "--pack-destination", "vendor"],
        true,
    );
    fs::write(root.join("package.json"),r#"{"name":"app","version":"1.0.0","dependencies":{"parent":"file:vendor/parent-1.0.0.tgz"}}"#).unwrap();
}

#[test]
fn resolve_transitive_archive_from_parent_and_preserve_raw_request() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    transitive_fixture(root);
    let denied = run(root, &["install", "--offline", "--allow-file=root"], false);
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains(
            "mod error code EALLOWFILE\nmod error Fetching non-root packages of type \"file\" have been disabled\n",
        ),
        "{denied:?}"
    );
    run(root, &["install", "--offline"], true);
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let pkg: Value = serde_json::from_slice(&lock).unwrap();
    assert_eq!(
        pkg["packages"]["node_modules/parent"]["dependencies"]["@test/foo"],
        "file:test-foo-1.2.3.tgz"
    );
    assert_eq!(
        pkg["packages"]["node_modules/@test/foo"]["resolved"],
        "file:vendor/test-foo-1.2.3.tgz"
    );
    let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    fs::remove_dir_all(root.join("node_modules")).unwrap();
    run(root, &["ci", "--offline", "--allow-file=root"], false);
    run(root, &["ci", "--offline"], true);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert_eq!(
        fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
        hidden
    );
    assert_eq!(
        fs::read(root.join("node_modules/@test/foo/test.js")).unwrap(),
        b"fixture"
    );
    let mut bad = pkg;
    bad["packages"]["node_modules/@test/foo"]["resolved"] = json!("file:vendor/parent-1.0.0.tgz");
    fs::write(root.join("package-lock.json"), bad.to_string()).unwrap();
    run(root, &["ci", "--offline"], false);
}

#[test]
fn incremental_install_preserves_archive_relative_edges_when_leaf_becomes_direct() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    transitive_fixture(root);
    let install = ["install", "--offline", "--ignore-scripts"];
    run(root, &install, true);
    let manifest = root.join("package.json");
    let mut pkg: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let leaf = "file:vendor/test-foo-1.2.3.tgz";
    pkg["dependencies"]["@test/foo"] = json!(leaf);
    fs::write(manifest, pkg.to_string()).unwrap();
    run(root, &install, true);
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let tree: Value = serde_json::from_slice(&lock).unwrap();
    let packages = &tree["packages"];
    assert_eq!(packages[""]["dependencies"]["@test/foo"], leaf);
    assert_eq!(
        packages["node_modules/parent"]["dependencies"]["@test/foo"],
        "file:test-foo-1.2.3.tgz"
    );
    assert_eq!(packages["node_modules/@test/foo"]["resolved"], leaf);
    assert!(
        packages
            .get("node_modules/parent/node_modules/@test/foo")
            .is_none()
    );
    for args in [install, ["ci", "--offline", "--ignore-scripts"]] {
        run(root, &args, true);
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
        assert_eq!(
            fs::read(root.join("node_modules/@test/foo/test.js")).unwrap(),
            b"fixture"
        );
    }
}

#[test]
fn missing_bin_is_a_change_despite_matching_locks_and_manifests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("source")).unwrap();
    fs::write(
        root.join("source/package.json"),
        r#"{"name":"tool","version":"1.0.0","bin":{"tool":"cli.js"}}"#,
    )
    .unwrap();
    fs::write(root.join("source/cli.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"tool":"file:tool-1.0.0.tgz"}}"#,
    )
    .unwrap();
    run(root, &["pack", "./source", "--ignore-scripts"], true);
    let install = |flags: &[&str]| {
        let mut args = vec![
            "install",
            "--json",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
        ];
        args.extend_from_slice(flags);
        let output = run(root, &args, true);
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    assert_eq!(install(&[])["added"], 1);
    let locks = || {
        ["package-lock.json", "node_modules/.package-lock.json"]
            .map(|path| fs::read(root.join(path)).unwrap())
    };
    let original = locks();
    let extra = root.join("node_modules/tool/extra");
    fs::write(&extra, "unchanged").unwrap();
    assert_eq!(install(&[])["changed"], 0);
    let bin = root.join("node_modules/.bin/tool");
    assert_eq!(install(&["--no-bin-links"])["changed"], 0);
    assert!(extra.is_file() && bin.is_file());

    fs::remove_file(&bin).unwrap();
    let preview = install(&["--dry-run"]);
    assert_eq!(preview["changed"], 1);
    assert!(extra.is_file() && !bin.exists());
    let report = install(&[]);
    assert_eq!(report["changed"], 1);
    assert_eq!(report["change"], preview["change"]);
    assert_eq!(report["change"][0]["from"], report["change"][0]["to"]);
    assert!(!extra.exists() && bin.is_file());
    assert_eq!(locks(), original);

    fs::remove_file(&bin).unwrap();
    assert_eq!(install(&["--no-bin-links"])["changed"], 1);
    assert!(!bin.exists());
    assert_eq!(locks(), original);
}

#[test]
fn named_unversioned_tarballs_require_matching_locked_bytes() {
    for (package, request) in [
        (r#"{"name":"demo"}"#, "@group/alias@file:./source.tgz"),
        ("{}", "@group/alias@file:./source.tgz"),
        (r#"{"name":"@group/alias"}"#, "./source.tgz"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","version":"1.0.0"}"#,
        )
        .unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("package.json"), package).unwrap();
        let archive =
            modpkg_libnpmpack::Package::archive_for_install(&source, Some("alias")).unwrap();
        fs::write(root.join("source.tgz"), &archive).unwrap();
        assert!(modpkg_pacote::file::manifest(root, "file:source.tgz").is_err());
        for args in [
            &[
                "install",
                request,
                "--offline",
                "--ignore-scripts",
                "--no-audit",
            ][..],
            &["ci", "--offline", "--ignore-scripts", "--no-audit"][..],
        ] {
            run(root, args, true);
            let installed = root.join("node_modules/@group/alias/package.json");
            assert_eq!(fs::read_to_string(installed).unwrap(), package);
            for path in ["package-lock.json", "node_modules/.package-lock.json"] {
                let lock: Value =
                    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap();
                let entry = &lock["packages"]["node_modules/@group/alias"];
                assert_eq!(entry["resolved"], "file:source.tgz");
                assert!(entry.get("version").is_none());
                assert!(entry["integrity"].as_str().unwrap().starts_with("sha512-"));
            }
        }
        let public = root.join("package-lock.json");
        let before = fs::read(&public).unwrap();
        fs::write(root.join("source.tgz"), b"changed").unwrap();
        run(
            root,
            &["ci", "--offline", "--ignore-scripts", "--no-audit"],
            false,
        );
        assert_eq!(fs::read(&public).unwrap(), before);
        fs::write(root.join("source.tgz"), &archive).unwrap();
        let mut lock: Value = serde_json::from_slice(&before).unwrap();
        lock["packages"]["node_modules/@group/alias"]
            .as_object_mut()
            .unwrap()
            .shift_remove("integrity");
        fs::write(&public, lock.to_string()).unwrap();
        run(
            root,
            &["ci", "--offline", "--ignore-scripts", "--no-audit"],
            false,
        );
    }
}

#[test]
fn unversioned_workspace_archive_matches_the_member_relative_request() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let source = root.join("source");
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(member.join("package.json"), r#"{"name":"member"}"#).unwrap();
    fs::write(source.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let archive = modpkg_libnpmpack::Package::archive_for_install(&source, Some("alias")).unwrap();
    fs::write(root.join("source.tgz"), &archive).unwrap();
    run(
        root,
        &[
            "install",
            "-w",
            "member",
            "alias@file:./source.tgz",
            "--offline",
            "--no-audit",
            "--ignore-scripts",
        ],
        true,
    );
    let ci = ["ci", "--offline", "--no-audit", "--ignore-scripts"];
    run(root, &ci, true);
    let public = root.join("package-lock.json");
    let mut lock: Value = serde_json::from_slice(&fs::read(&public).unwrap()).unwrap();
    assert_eq!(
        lock["packages"]["member"]["dependencies"]["alias"],
        "file:../source.tgz"
    );
    let entry = &mut lock["packages"]["node_modules/alias"];
    assert_eq!(entry["resolved"], "file:source.tgz");
    assert!(entry.get("version").is_none());
    // A different archive path with the very same digest is not declared.
    fs::write(root.join("other.tgz"), archive).unwrap();
    entry["resolved"] = "file:other.tgz".into();
    fs::write(public, lock.to_string()).unwrap();
    run(root, &ci, false);
}
