//! Explicit file: arguments grant access for one install, never for a lock alone.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn command(project: &Path, args: &[&str], copy: bool) -> std::process::Output {
    let option = if copy {
        "--install-links"
    } else {
        "--no-install-links"
    };
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(project)
        .args(args)
        .args([option, "--ignore-scripts", "--offline", "--no-audit"])
        .env("npm_config_cache", project.join(".cache"))
        .env("npm_config_userconfig", project.join("user.npmrc"))
        .output()
        .unwrap()
}

fn run(project: &Path, args: &[&str], copy: bool) {
    let result = command(project, args, copy);
    assert!(result.status.success(), "{args:?}: {result:?}");
}

fn denied(project: &Path, args: &[&str], copy: bool) {
    let result = command(project, args, copy);
    assert!(!result.status.success(), "{args:?}: {result:?}");
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("EINVALIDLOCATION"), "{args:?}: {result:?}");
}

fn fixture(project: &Path, lib: &Path) {
    fs::create_dir_all(project).unwrap();
    fs::create_dir_all(lib).unwrap();
    fs::write(
        project.join("package.json"),
        json!({"name":"project","version":"1.0.0"}).to_string(),
    )
    .unwrap();
    fs::write(
        lib.join("package.json"),
        json!({"name":"lib","version":"1.0.0","files":["index.js"]}).to_string(),
    )
    .unwrap();
    fs::write(lib.join("index.js"), "version one").unwrap();
    fs::write(lib.join("private.txt"), "not in packlist").unwrap();
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn explicit_internal_directory_follows_install_links_on_clean_replay() {
    for copy in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        run(&project, &["install", "file:./lib"], copy);
        let target = project.join("node_modules/lib");
        assert_eq!(target.is_symlink(), !copy);
        assert_eq!(
            target.canonicalize().unwrap() == lib.canonicalize().unwrap(),
            !copy
        );
        assert_eq!(target.join("private.txt").exists(), !copy);
        let lockfile = project.join("package-lock.json");
        let lock = json_file(&lockfile);
        let expected = if copy {
            json!({"version":"1.0.0","resolved":"file:lib"})
        } else {
            json!({"link":true,"resolved":"lib"})
        };
        assert_eq!(lock["packages"]["node_modules/lib"], expected);
        let bytes = fs::read(&lockfile).unwrap();
        fs::write(lib.join("index.js"), "version two").unwrap();
        run(&project, &["ci"], copy);
        assert_eq!(target.is_symlink(), !copy);
        assert_eq!(target.join("private.txt").exists(), !copy);
        assert_eq!(
            fs::read_to_string(target.join("index.js")).unwrap(),
            "version two"
        );
        assert_eq!(fs::read(&lockfile).unwrap(), bytes);
    }
}

#[test]
fn explicit_sibling_authorization_expires_after_each_install() {
    for copy in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = tmp.path().join("lib");
        fixture(&project, &lib);
        let args = ["install", "file:../lib"];
        run(&project, &args, copy);
        let target = project.join("node_modules/lib");
        let lockfile = project.join("package-lock.json");
        let manifest = json_file(&project.join("package.json"));
        assert_eq!(manifest["dependencies"]["lib"], "file:../lib");
        let lock = json_file(&lockfile);
        let record = &lock["packages"]["node_modules/lib"];
        assert_eq!(target.is_symlink(), !copy);
        assert_eq!(target.join("private.txt").exists(), !copy);
        if copy {
            assert_eq!(record["resolved"], "file:../lib");
            assert_ne!(record["link"], true);
        } else {
            assert_eq!(record["link"], true);
            assert_eq!(record["resolved"], "../lib");
            assert_eq!(target.canonicalize().unwrap(), lib.canonicalize().unwrap());
        }
        let bytes = fs::read(&lockfile).unwrap();
        let hidden = project.join("node_modules/.package-lock.json");
        let cache = fs::read(&hidden).unwrap();
        for cmd in ["ci", "install"] {
            denied(&project, &[cmd], copy);
            assert_eq!(fs::read(&lockfile).unwrap(), bytes);
            assert_eq!(fs::read(&hidden).unwrap(), cache);
            assert_eq!(
                fs::read_to_string(target.join("index.js")).unwrap(),
                "version one"
            );
        }
        run(&project, &args, copy);
        assert_eq!(target.is_symlink(), !copy);
        assert_eq!(
            fs::read_to_string(lib.join("index.js")).unwrap(),
            "version one"
        );
    }
}

#[test]
fn an_explicit_argument_cannot_authorize_an_unrelated_lock_record() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fixture(&project, &tmp.path().join("lib"));
    let args = ["install", "file:../lib"];
    run(&project, &args, false);
    let lockfile = project.join("package-lock.json");
    let mut lock = json_file(&lockfile);
    fs::create_dir(tmp.path().join("other")).unwrap();
    lock["packages"]["../other"] = json!({"version":"1.0.0"});
    fs::write(&lockfile, lock.to_string()).unwrap();
    denied(&project, &args, false);
    assert_eq!(json_file(&lockfile), lock);
    assert!(project.join("node_modules/lib").is_symlink());
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a
// workspaces/arborist/test/isolated-mode.js and lib/arborist/rebuild.js.
// An explicit sibling is a link even when its executable must not be linked.
#[test]
fn linked_sibling_keeps_bin_metadata_without_modifying_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let lib = tmp.path().join("lib");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(
        project.join("package.json"),
        r#"{"name":"project","version":"1.0.0"}"#,
    )
    .unwrap();
    let manifest = r#"{"name":"lib","version":"1.0.0","bin":{"probe":"cli.js"}}"#;
    fs::write(lib.join("package.json"), manifest).unwrap();
    let script = lib.join("cli.js");
    let bytes = b"#!/usr/bin/env node\r\n";
    fs::write(&script, bytes).unwrap();
    let permissions = fs::metadata(&script).unwrap().permissions();
    let modules = project.join("node_modules");
    let target = modules.join("lib");
    let public = project.join("package-lock.json");
    let hidden = modules.join(".package-lock.json");
    let strategy = "--install-strategy=linked";
    let check = || {
        assert!(target.is_symlink());
        assert_eq!(target.canonicalize().unwrap(), lib.canonicalize().unwrap());
        assert!(modules.join(".bin").symlink_metadata().is_err());
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 2);
        assert_eq!(
            fs::read_to_string(lib.join("package.json")).unwrap(),
            manifest
        );
        assert_eq!(fs::read(&script).unwrap(), bytes);
        assert_eq!(fs::metadata(&script).unwrap().permissions(), permissions);
        for file in [&public, &hidden] {
            let lock = json_file(file);
            let packages = &lock["packages"];
            assert_eq!(packages["../lib"]["bin"], json!({"probe":"cli.js"}));
            assert_eq!(
                packages["node_modules/lib"],
                json!({"resolved":"../lib","link":true})
            );
        }
    };
    for _ in 0..2 {
        let args = ["install", strategy, "--no-bin-links", "file:../lib"];
        run(&project, &args, false);
        check();
    }
    // The flag controls executable creation only. It does not authorize
    // the sibling from a lockfile on a subsequent invocation.
    denied(&project, &["install", strategy, "--no-bin-links"], false);
    check();
}

#[test]
fn frozen_install_links_can_pack_a_locked_link_without_rewriting_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let lib = project.join("lib");
    fixture(&project, &lib);
    run(&project, &["install", "file:./lib"], false);
    let target = project.join("node_modules/lib");
    let public = project.join("package-lock.json");
    let hidden = project.join("node_modules/.package-lock.json");
    let bytes = fs::read(&public).unwrap();
    let linked = fs::read(&hidden).unwrap();
    assert!(target.is_symlink());
    run(&project, &["ci"], true);
    assert!(!target.is_symlink());
    assert!(!target.join("private.txt").exists());
    assert_eq!(
        fs::read_to_string(target.join("index.js")).unwrap(),
        "version one"
    );
    assert_eq!(
        json_file(&hidden)["packages"],
        json!({
            "node_modules/lib": {"version":"1.0.0", "resolved":"file:lib"}
        })
    );
    assert_eq!(fs::read(&public).unwrap(), bytes);
    run(&project, &["ci"], false);
    assert!(target.is_symlink());
    assert_eq!(fs::read(&hidden).unwrap(), linked);
    assert_eq!(fs::read(&public).unwrap(), bytes);
}

#[test]
fn optional_and_peer_file_aliases_keep_their_save_sections_and_lock_metadata() {
    for (flag, field, copy) in [
        ("--save-peer", "peerDependencies", true),
        ("--save-optional", "optionalDependencies", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        run(&project, &["install", "alias@file:./lib", flag], copy);
        let manifest = json_file(&project.join("package.json"));
        assert_eq!(manifest[field]["alias"], "file:lib");
        assert!(manifest["dependencies"].get("alias").is_none());
        let public = project.join("package-lock.json");
        let bytes = fs::read(&public).unwrap();
        let lock = json_file(&public);
        let root = &lock["packages"][""];
        assert_eq!(root[field]["alias"], "file:lib");
        if copy {
            assert_eq!(lock["packages"]["node_modules/alias"]["peer"], true);
        } else {
            assert_eq!(root["dependencies"]["alias"], "file:lib");
            assert_eq!(lock["packages"]["lib"]["name"], "lib");
        }
        run(&project, &["ci"], copy);
        assert_eq!(fs::read(&public).unwrap(), bytes);
        let hidden = json_file(&project.join("node_modules/.package-lock.json"));
        let installed = project.join("node_modules/alias");
        assert_eq!(installed.is_symlink(), !copy);
        assert_eq!(installed.join("private.txt").exists(), !copy);
        if copy {
            assert_eq!(hidden["packages"]["node_modules/alias"]["name"], "lib");
            assert_eq!(hidden["packages"]["node_modules/alias"]["peer"], true);
        } else {
            assert_eq!(
                hidden["packages"]["lib"],
                json!({"version":"1.0.0","optional":true})
            );
        }
    }
}

#[test]
fn bare_optional_alias_and_wildcard_inherit_the_normalized_file_request() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let lib = project.join("lib");
    fixture(&project, &lib);
    let manifest = project.join("package.json");
    let mut pkg = json_file(&manifest);
    pkg["optionalDependencies"] = json!({"alias":"file:./lib"});
    fs::write(&manifest, pkg.to_string()).unwrap();
    for request in ["alias", "alias@*"] {
        run(&project, &["install", request], false);
        let saved = json_file(&manifest);
        assert_eq!(saved["optionalDependencies"]["alias"], "file:lib");
        assert!(saved["dependencies"].get("alias").is_none());
        let lock = json_file(&project.join("package-lock.json"));
        let root = &lock["packages"][""];
        assert_eq!(root["dependencies"]["alias"], "file:lib");
        assert_eq!(root["optionalDependencies"]["alias"], "file:lib");
    }
}

#[test]
fn root_bundled_directory_copies_are_materialized_on_clean_install() {
    for copy in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        run(
            &project,
            &["install", "alias@file:./lib", "--save-bundle"],
            copy,
        );
        let public = project.join("package-lock.json");
        let bytes = fs::read(&public).unwrap();
        assert_eq!(
            json_file(&project.join("package.json"))["bundleDependencies"],
            json!(["alias"])
        );
        let meta = &json_file(&public)["packages"]["node_modules/alias"];
        if copy {
            assert_eq!(meta["inBundle"], true);
        } else {
            assert_eq!(meta["link"], true);
        }
        run(&project, &["ci"], true);
        assert_eq!(fs::read(public).unwrap(), bytes);
        let target = project.join("node_modules/alias");
        assert!(target.symlink_metadata().unwrap().is_dir());
        assert!(target.join("index.js").is_file());
        assert!(!target.join("private.txt").exists());
        let hidden = json_file(&project.join("node_modules/.package-lock.json"));
        assert_eq!(
            hidden["packages"]["node_modules/alias"],
            json!({"name":"lib","version":"1.0.0","resolved":"file:lib","inBundle":true})
        );
    }
}

#[test]
fn unnamed_local_alias_does_not_supply_a_binary_name() {
    for explicit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        let bin = if explicit {
            json!({"tool":"./index.js"})
        } else {
            json!("./index.js")
        };
        let raw = json!({"version":"1.0.0","bin":bin,"files":["other.js"]}).to_string();
        fs::write(lib.join("package.json"), &raw).unwrap();
        fs::write(lib.join("other.js"), "included").unwrap();
        fs::write(lib.join("index.js"), "#!/usr/bin/env node\n").unwrap();
        for action in [&["install", "@group/alias@file:./lib"][..], &["ci"][..]] {
            run(&project, action, true);
            let target = project.join("node_modules/@group/alias");
            assert_eq!(
                fs::read_to_string(target.join("package.json")).unwrap(),
                raw
            );
            assert_eq!(target.join("index.js").exists(), explicit);
            assert!(target.join("other.js").is_file());
            assert!(!project.join("node_modules/.bin/alias").exists());
            assert_eq!(project.join("node_modules/.bin/tool").exists(), explicit);
            for path in ["package-lock.json", "node_modules/.package-lock.json"] {
                let lock = json_file(&project.join(path));
                let meta = &lock["packages"]["node_modules/@group/alias"];
                if explicit {
                    assert_eq!(meta["bin"], json!({"tool":"index.js"}));
                } else {
                    assert!(meta.get("bin").is_none());
                }
            }
        }
    }
}

#[test]
fn directory_bin_entries_are_packed_and_recorded_without_editing_the_manifest() {
    for copy in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        let package =
            r#"{"name":"demo","version":"1.0.0","directories":{"bin":"cmd"},"files":["index.js"]}"#;
        fs::write(lib.join("package.json"), package).unwrap();
        fs::create_dir(lib.join("cmd")).unwrap();
        fs::write(lib.join("cmd/run"), "#!/usr/bin/env node\n").unwrap();
        fs::write(lib.join("cmd/.skip"), "not a command").unwrap();
        for action in [&["install", "alias@file:./lib"][..], &["ci"][..]] {
            run(&project, action, copy);
            let target = project.join("node_modules/alias");
            assert_eq!(
                fs::read_to_string(target.join("package.json")).unwrap(),
                package
            );
            assert!(target.join("cmd/run").is_file());
            assert!(project.join("node_modules/.bin/run").exists());
            assert!(!project.join("node_modules/.bin/.skip").exists());
            let location = if copy { "node_modules/alias" } else { "lib" };
            for path in ["package-lock.json", "node_modules/.package-lock.json"] {
                let lock = json_file(&project.join(path));
                assert_eq!(lock["packages"][location]["bin"], json!({"run":"cmd/run"}));
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn directory_bin_does_not_follow_a_symlink_into_a_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let lib = project.join("lib");
    fixture(&project, &lib);
    let sibling = tmp.path().join("sibling");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("private"), "outside the package").unwrap();
    std::os::unix::fs::symlink(&sibling, lib.join("cmd")).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","directories":{"bin":"cmd"},"files":["index.js"]}"#,
    )
    .unwrap();
    let err = modpkg_libnpmpack::Package::archive_for_install(&lib, None).unwrap_err();
    assert!(
        err.to_string()
            .contains("Refusing symlinked directories.bin")
    );
    for copy in [false, true] {
        let out = command(&project, &["install", "alias@file:./lib"], copy);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Refusing symlinked directories.bin"),
            "{out:?}"
        );
        assert!(!project.join("node_modules/alias").exists());
        assert!(!project.join("package-lock.json").exists());
    }
}

#[test]
fn project_and_workspace_binary_directories_are_recorded_on_their_owners() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("member");
    let project_json = r#"{"name":"project","version":"1.0.0","workspaces":["member"],"directories":{"bin":"cmd"}}"#;
    let member_json = r#"{"name":"@group/demo","version":"2.0.0","directories":{"bin":"cmd"}}"#;
    for (path, manifest, name) in [
        (root, project_json, "root-tool"),
        (&member, member_json, "member-tool"),
    ] {
        fs::create_dir_all(path.join("cmd")).unwrap();
        fs::write(path.join("package.json"), manifest).unwrap();
        fs::write(path.join("cmd").join(name), "#!/usr/bin/env node\n").unwrap();
    }
    for action in ["install", "ci"] {
        run(root, &[action], false);
        assert_eq!(
            fs::read_to_string(root.join("package.json")).unwrap(),
            project_json
        );
        assert_eq!(
            fs::read_to_string(member.join("package.json")).unwrap(),
            member_json
        );
        let public = json_file(&root.join("package-lock.json"));
        let hidden = json_file(&root.join("node_modules/.package-lock.json"));
        assert_eq!(
            public["packages"][""]["bin"],
            json!({"root-tool":"cmd/root-tool"})
        );
        assert!(hidden["packages"].get("").is_none());
        for lock in [public, hidden] {
            assert_eq!(
                lock["packages"]["member"]["bin"],
                json!({"member-tool":"cmd/member-tool"})
            );
        }
        assert!(root.join("node_modules/.bin/member-tool").exists());
        assert!(!root.join("node_modules/.bin/root-tool").exists());
    }
}

#[test]
fn directory_copies_do_not_require_or_invent_a_release_version() {
    use modpkg_libnpmpack::Package;
    for package in [r#"{"name":"demo"}"#, "{}"] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        fs::write(lib.join("package.json"), package).unwrap();
        assert!(Package::load(&lib).is_err());
        assert!(Package::archive_for_install(&lib, None).is_err());
        for args in [&["install", "alias@file:./lib"][..], &["ci"][..]] {
            run(&project, args, true);
            let installed = project.join("node_modules/alias");
            assert!(installed.symlink_metadata().unwrap().is_dir());
            assert_eq!(
                fs::read_to_string(installed.join("package.json")).unwrap(),
                package
            );
            for path in ["package-lock.json", "node_modules/.package-lock.json"] {
                let lock = json_file(&project.join(path));
                let entry = &lock["packages"]["node_modules/alias"];
                assert_eq!(entry["resolved"], "file:lib");
                assert!(entry.get("version").is_none());
                assert_eq!(
                    entry.get("name"),
                    json_file(&lib.join("package.json")).get("name")
                );
            }
        }
        for invalid in [json!(null), json!(""), json!("not-a-release")] {
            fs::write(
                lib.join("package.json"),
                json!({"name":"demo","version":invalid}).to_string(),
            )
            .unwrap();
            assert!(Package::archive_for_install(&lib, Some("alias")).is_err());
        }
    }
}
