//! Frozen installation failures from npm/cli test/lib/commands/ci.js.
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg =
        json!({"name":"@npmcli/test-package","version":"1.0.0","dependencies":{"abbrev":"1.0.0"}});
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::write(root.join("node_modules/test-file"), "should not be removed").unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/abbrev":{"version":"1.0.0"}}})
            .to_string(),
    )
    .unwrap();
    temp
}

fn failure(root: &Path, args: &[&str], message: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ci", "--offline", "--ignore-scripts"])
        .args(args)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(message),
        "{out:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("node_modules/test-file")).unwrap(),
        "should not be removed"
    );
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn missing_lock_or_changed_dependency_keeps_modules() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"notabbrev":"1.0.0"}}"#,
    )
    .unwrap();
    // A missing manifest must be resolvable before npm can compare versions.
    for (name, version) in [("notabbrev", "1.0.0"), ("abbrev", "2.0.0")] {
        write_packument(
            root,
            name,
            &json!({
                "name":name, "dist-tags":{"latest":version},
                "versions":{(version):{"name":name,"version":version,
                    "dist":{"tarball":format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz"),"integrity":modpkg_ssri::from_data(b"fixture","sha512").unwrap().to_string()}}}
            }),
        );
    }
    let error = failure(
        root,
        &["--cache", "cache", "--registry=https://registry.npmjs.org/"],
        "Missing: notabbrev@1.0.0 from lock file",
    );
    assert!(
        error.contains("EUSAGE") && error.contains("in sync"),
        "{error}"
    );
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"2.0.0"}}"#,
    )
    .unwrap();
    failure(
        root,
        &["--cache", "cache", "--registry=https://registry.npmjs.org/"],
        "Invalid: lock file's abbrev@1.0.0 does not satisfy abbrev@2.0.0",
    );
    fs::remove_file(root.join("package-lock.json")).unwrap();
    failure(
        root,
        &[],
        "The `mod ci` command can only install with an existing",
    );
}

#[test]
fn rejects_global_and_patch_relaxation_flags() {
    let tmp = fixture();
    for flag in [
        "--allow-unused-patches",
        "--ignore-patch-failures",
        "--ignore-patch-failures=false",
    ] {
        failure(tmp.path(), &[flag], "ECIPATCHFLAG");
    }
    failure(tmp.path(), &["--global"], "ECIGLOBAL");
}

// npm/cli 7acc3775 test/lib/commands/ci.js "rejects the patch relax flags".
// CI.exec checks both CLI sources before even trying to load the lock.
#[test]
fn missing_ci_prefix_checks_cli_patch_options_before_the_lock() {
    let tmp = fixture();
    let root = tmp.path();
    for flag in ["--no-allow-unused-patches", "--ignore-patch-failures=false"] {
        failure(root, &["--prefix", "absent", flag], "ECIPATCHFLAG");
    }
    failure(
        root,
        &[
            "--prefix",
            "absent",
            "--ignore-patch-failures",
            "--allow-unused-patches",
        ],
        "The --allow-unused-patches flag is not allowed",
    );
    failure(
        root,
        &["--prefix", "absent", "--", "--allow-unused-patches"],
        "The `mod ci` command can only install with an existing",
    );
    assert!(!root.join("absent").exists());
}

// npm/cli 7acc3775 lib/commands/ci.js resolves allow-scripts after
// the global and patch checks, but before reading the virtual tree.
#[test]
fn ci_rejects_cli_script_policy_before_a_missing_lock() {
    let tmp = fixture();
    let root = tmp.path();
    fs::remove_file(root.join("package-lock.json")).unwrap();
    for extra in [&[][..], &["--prefix", "absent"]] {
        let mut flags = vec!["--allow-scripts", "native"];
        flags.extend_from_slice(extra);
        failure(root, &flags, "EALLOWSCRIPTS");
        flags.push("--ignore-patch-failures");
        failure(root, &flags, "ECIPATCHFLAG");
    }
    failure(
        root,
        &["--prefix", "absent", "--", "--allow-scripts=native"],
        "The `mod ci` command can only install with an existing",
    );
    assert!(!root.join("absent").exists());
}

// npm/cli 7acc3775 lib/npm.js checks devEngines before CI.exec, while
// lib/commands/ci.js loads the virtual tree before checking engines.
#[test]
fn ci_distinguishes_developer_and_install_engine_precedence() {
    let tmp = fixture();
    let root = tmp.path();
    let manifest = root.join("package.json");
    fs::remove_file(root.join("package-lock.json")).unwrap();
    fs::write(
        &manifest,
        r#"{"name":"demo","devEngines":{"runtime":{"name":"node","version":"0.0.1"}}}"#,
    )
    .unwrap();
    for args in [
        &["--ignore-patch-failures"][..],
        &["--allow-scripts=native"],
        &[],
    ] {
        failure(root, args, "EBADDEVENGINES");
    }
    failure(
        root,
        &["--prefix", "absent", "--ignore-patch-failures"],
        "ECIPATCHFLAG",
    );
    fs::write(&manifest, r#"{"name":"demo","engines":{"node":"0.0.1"}}"#).unwrap();
    failure(
        root,
        &["--engine-strict"],
        "The `mod ci` command can only install with an existing",
    );
    assert!(!root.join("absent").exists());
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/ci.js "reifies, but doesn't remove
// node_modules because --dry-run". Config path operands use the caller's cwd
// (workspaces/config/lib/parse-field.js), even with a different --prefix.
#[test]
fn ci_resolves_config_paths_before_moving_to_the_prefix() {
    for args in [
        &["--userconfig", "caller settings", "ci"][..],
        &["ci", "--userconfig=caller settings"],
        &["ci", "--globalconfig", "caller settings"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = root.join("app");
        let modules = app.join("node_modules");
        fs::create_dir_all(&modules).unwrap();
        fs::write(modules.join("marker"), "original").unwrap();
        fs::write(root.join("caller settings"), "dry-run=true\n").unwrap();
        fs::write(app.join("caller settings"), "dry-run=false\n").unwrap();
        fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
        fs::write(
            app.join("package-lock.json"),
            r#"{"lockfileVersion":3,"packages":{"":{"name":"app"}}}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_dry_run")
            .env_remove("NPM_CONFIG_DRY_RUN")
            .args(args)
            .args(["--prefix", "app", "--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let marker = fs::read_to_string(modules.join("marker")).unwrap();
        assert_eq!(marker, "original");
    }
}

#[test]
fn checks_extensions_without_execution() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"1.0.0"},"packageExtensions":{}}"#,
    )
    .unwrap();
    failure(root, &[], "Missing: packageExtensions state from lock file");
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        root.join(".npm-extension.cjs"),
        "require('fs').writeFileSync('ran', '')",
    )
    .unwrap();
    failure(root, &[], "Missing: .npm-extension state from lock file");
    fs::write(
        root.join(".npm-extension.mjs"),
        "export function transformManifest(p) { return p }",
    )
    .unwrap();
    failure(root, &[], "keep only one");
    assert!(!root.join("ran").exists());
}

fn invoke(root: &Path, args: &[&str]) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .args(["--ignore-scripts", "--json"])
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_offline", "true")
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn read(root: &Path, path: &str) -> serde_json::Value {
    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
}

// npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js, "lockfile version".
#[test]
fn install_resets_an_explicit_lockfile_version_before_writing_a_new_lock() {
    for (flag, expected) in [
        ("--lockfile-version=2", 2),
        ("--lockfile-version=null", 3),
        ("--lockfile-version=false", 3),
        ("--no-lockfile-version", 3),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"demo"}"#).unwrap();
        fs::write(root.join(".npmrc"), "lockfile-version=2\n").unwrap();
        invoke(
            root,
            &["install", "--package-lock-only", "--no-audit", flag],
        );
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["lockfileVersion"], expected, "{flag}");
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js,
// "lockfile version", extended through nopt's negated choice handling.
#[test]
fn explicit_lockfile_choice_after_negation_is_not_a_package() {
    for args in [
        &["install", "--no-lockfile-version", "2"][..],
        &["--no-lockfile-version", "2", "install"],
        &["install", "--no-lockfile-version=2"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"demo"}"#).unwrap();
        let mut flags = args.to_vec();
        flags.extend(["--package-lock-only", "--no-audit"]);
        invoke(root, &flags);
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["lockfileVersion"], 2, "{args:?}");
        assert!(lock["packages"][""]["dependencies"].is_null());
        assert!(!root.join("node_modules").exists());
    }
}

// Reduced from webpack/webpack-cli. Verified against npm 12.2.3.
#[test]
fn frozen_workspace_reports_lock_version_and_install_refreshes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    let members = [
        ("webpack-cli", "7.3.4", "8.0.0"),
        ("create-webpack-app", "2.2.3", "3.0.0"),
    ];
    for (name, locked, actual) in members {
        let dir = format!("packages/{name}");
        fs::create_dir_all(root.join(&dir)).unwrap();
        fs::write(
            root.join(&dir).join("package.json"),
            json!({"name":name,"version":actual}).to_string(),
        )
        .unwrap();
        lock["packages"][&dir] = json!({"version":locked});
        lock["packages"][format!("node_modules/{name}")] = json!({"resolved":dir,"link":true});
    }
    let bytes = lock.to_string();
    fs::write(root.join("package-lock.json"), &bytes).unwrap();
    for args in [vec!["ci", "--dry-run"], vec!["ci"]] {
        let report = invoke(root, &args);
        assert_eq!(report["added"], 2);
        for (name, locked, actual) in members {
            assert!(
                report["add"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["name"] == name && entry["version"] == locked),
                "{report}"
            );
            if args.len() == 1 {
                let target = fs::read_link(root.join("node_modules").join(name)).unwrap();
                let expected = Path::new("..").join("packages").join(name);
                assert_eq!(target.as_os_str(), expected.as_os_str());
                let hidden = read(root, "node_modules/.package-lock.json");
                assert_eq!(
                    hidden["packages"][format!("packages/{name}")]["version"],
                    actual
                );
                assert_eq!(
                    hidden["packages"][format!("node_modules/{name}")]["link"],
                    true
                );
                assert_eq!(
                    read(root, &format!("node_modules/{name}/package.json"))["version"],
                    actual
                );
            }
        }
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            bytes
        );
    }
    invoke(root, &["install", "--package-lock-only"]);
    let updated = read(root, "package-lock.json");
    for (name, _, actual) in members {
        assert_eq!(
            updated["packages"][format!("packages/{name}")]["version"],
            actual
        );
    }
}

// Replace registry mocks with the same synthetic tarballs in the isolated
// content cache, so the test exercises real extraction without network I/O.
fn cached_package(root: &Path, name: &str, mut meta: serde_json::Value) -> serde_json::Value {
    let version = meta["version"].as_str().unwrap().to_owned();
    let dir = root.join("tarballs").join(format!("{name}-{version}"));
    fs::create_dir_all(&dir).unwrap();
    let mut pkg = meta.clone();
    pkg["name"] = json!(name);
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    fs::write(dir.join("test"), "test file").unwrap();
    invoke(root, &["pack", &format!("./tarballs/{name}-{version}")]);
    let base = name.trim_start_matches('@').replace('/', "-");
    let file = format!("{base}-{version}.tgz");
    let bytes = fs::read(root.join(&file)).unwrap();
    let digest = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    let sri = modpkg_ssri::Integrity::parse(&digest).unwrap();
    modpkg_cacache::write(&root.join("cache/_cacache"), &sri, &bytes).unwrap();
    meta["integrity"] = json!(digest);
    meta["resolved"] = json!(format!("https://registry.npmjs.org/{name}/-/{file}"));
    meta
}

// PERF-008: npm/cli 7acc3775 install --include=dev after ci --omit=dev.
// The root and the restored subtree require incompatible versions of leaf.
#[test]
fn nested_dev_restore_is_atomic_when_the_child_archive_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"project","version":"1.0.0",
        "dependencies":{"leaf":"1.0.0"},
        "devDependencies":{"parent":"1.0.0"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let leaf = cached_package(root, "leaf", json!({"version":"1.0.0"}));
    let mut parent = cached_package(
        root,
        "parent",
        json!({"version":"1.0.0","dependencies":{"leaf":"2.0.0"}}),
    );
    let mut child = cached_package(root, "leaf", json!({"version":"2.0.0"}));
    parent["dev"] = json!(true);
    child["dev"] = json!(true);
    let sri = modpkg_ssri::Integrity::parse(child["integrity"].as_str().unwrap()).unwrap();
    let nested = "node_modules/parent/node_modules/leaf";
    let lock = json!({
        "name":"project","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":pkg,"node_modules/leaf":leaf,"node_modules/parent":parent,(nested):child}
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    invoke(root, &["ci", "--omit=dev", "--no-audit"]);
    assert!(!root.join("node_modules/parent").exists());

    let cache = root.join("cache/_cacache");
    let archive = fs::read(root.join("leaf-2.0.0.tgz")).unwrap();
    assert!(modpkg_cacache::remove_content(&cache, &sri).unwrap());
    let snapshot = || {
        [
            "package.json",
            "package-lock.json",
            "node_modules/.package-lock.json",
            "node_modules/leaf/package.json",
            "node_modules/leaf/test",
        ]
        .map(|path| fs::read(root.join(path)).unwrap())
    };
    let before = snapshot();
    let args = ["install", "--include=dev", "--no-audit"];
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .args(["--offline", "--ignore-scripts", "--cache=cache"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ENOTCACHED"),
        "{out:?}"
    );
    assert_eq!(snapshot(), before);
    assert!(!root.join("node_modules/parent").exists());
    for entry in fs::read_dir(root).unwrap() {
        let name = entry.unwrap().file_name();
        let name = name.to_string_lossy();
        assert!(!name.starts_with(".modpkg-stage-") && !name.starts_with(".modpkg-restore-"));
    }

    modpkg_cacache::write(&cache, &sri, &archive).unwrap();
    #[cfg(target_os = "linux")]
    let identity = || {
        use std::os::unix::fs::MetadataExt;
        let file = fs::metadata(root.join("node_modules/leaf/test")).unwrap();
        (file.dev(), file.ino())
    };
    #[cfg(target_os = "linux")]
    let before = identity();
    invoke(root, &args);
    #[cfg(target_os = "linux")]
    assert_eq!(identity(), before);
    let direct = read(root, "node_modules/leaf/package.json");
    let restored = read(root, &format!("{nested}/package.json"));
    assert_eq!(direct["version"], "1.0.0");
    assert_eq!(restored["version"], "2.0.0");
    for path in ["package-lock.json", "node_modules/.package-lock.json"] {
        assert_eq!(read(root, path)["packages"][nested]["version"], "2.0.0");
    }

    for dirty in [None, Some(nested), Some("node_modules/parent")] {
        if let Some(location) = dirty {
            invoke(root, &args);
            let payload = root.join(location).join("test");
            assert_eq!(fs::read(&payload).unwrap(), b"test file");
            // Same size and mode, different bytes in the retiring subtree.
            fs::write(&payload, b"TEST FILE").unwrap();
        }
        #[cfg(target_os = "linux")]
        let before = identity();
        invoke(root, &["install", "--omit=dev", "--no-audit"]);
        #[cfg(target_os = "linux")]
        assert_eq!(identity() == before, dirty.is_none(), "{dirty:?}");
        assert!(!root.join("node_modules/parent").exists());
        let payload = fs::read(root.join("node_modules/leaf/test")).unwrap();
        assert_eq!(payload, b"test file");
        let public = read(root, "package-lock.json");
        let hidden = read(root, "node_modules/.package-lock.json");
        for location in ["node_modules/parent", nested] {
            assert!(public["packages"].get(location).is_some());
            assert!(hidden["packages"].get(location).is_none());
        }
    }
}

#[test]
fn issue_8726_optional_peer_respects_locked_version() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"test-package","version":"1.0.0","devDependencies":{"linter":"1.0.0","hint":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"name":"test-package","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":pkg}});
    for (name, meta) in [
        (
            "linter",
            json!({"version":"1.0.0","dependencies":{"scanner":"1.0.0"}}),
        ),
        (
            "scanner",
            json!({"version":"1.0.0","peerDependencies":{"fetcher":"1.0.0"},"peerDependenciesMeta":{"fetcher":{"optional":true}}}),
        ),
        (
            "hint",
            json!({"version":"1.0.0","dependencies":{"fetcher":"^1.0.0"}}),
        ),
        ("fetcher", json!({"version":"1.1.0"})),
    ] {
        let mut entry = cached_package(root, name, meta);
        entry["dev"] = json!(true);
        lock["packages"][format!("node_modules/{name}")] = entry;
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    invoke(root, &["ci", "--no-audit"]);
    assert_eq!(
        read(root, "node_modules/fetcher/package.json")["version"],
        "1.1.0"
    );
    assert_eq!(read(root, "package-lock.json"), lock);
}

fn dirty_workspaces(nested: bool, filtered: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","workspaces":["workspace-a","workspace-b"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    let second = if nested { "abbrev" } else { "lodash" };
    let mut paths = vec![];
    for (member, name, version) in [
        ("workspace-a", "abbrev", "1.1.0"),
        ("workspace-b", second, "1.1.1"),
    ] {
        let entry = json!({"name":member,"version":"1.0.0","dependencies":{(name):version}});
        fs::create_dir(root.join(member)).unwrap();
        fs::write(root.join(member).join("package.json"), entry.to_string()).unwrap();
        lock["packages"][member] = entry;
        lock["packages"][format!("node_modules/{member}")] = json!({"resolved":member,"link":true});
        let location = if nested && member == "workspace-b" {
            format!("{member}/node_modules/{name}")
        } else {
            format!("node_modules/{name}")
        };
        lock["packages"][&location] = cached_package(root, name, json!({"version":version}));
        let path = root.join(&location);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":version}).to_string(),
        )
        .unwrap();
        fs::write(path.join("dirty"), "stale").unwrap();
        paths.push((location, version));
    }
    let bytes = lock.to_string();
    fs::write(root.join("package-lock.json"), &bytes).unwrap();
    if filtered {
        for selector in ["--workspace=workspace-b", "-w=workspace-b"] {
            invoke(root, &["ci", "--no-audit", selector]);
            let hidden = read(root, "node_modules/.package-lock.json");
            assert!(!root.join(&paths[0].0).exists());
            assert!(!root.join("node_modules/workspace-a").exists());
            assert!(hidden["packages"].get(&paths[0].0).is_none());
            assert!(hidden["packages"].get("workspace-a").is_none());
            assert_eq!(hidden["packages"][&paths[1].0]["version"], "1.1.1");
            assert_eq!(
                read(&root.join(&paths[1].0), "package.json")["version"],
                "1.1.1"
            );
            assert!(!root.join(&paths[1].0).join("dirty").exists());
            assert_eq!(
                fs::read_to_string(root.join(&paths[1].0).join("test")).unwrap(),
                "test file"
            );
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                bytes
            );
        }
        return;
    }
    for args in [
        vec!["ci", "--no-audit"],
        vec!["ci", "--no-audit"],
        vec!["install", "--no-audit"],
    ] {
        if args[0] == "install" {
            fs::remove_dir_all(root.join("node_modules")).unwrap();
            if nested {
                fs::remove_dir_all(root.join("workspace-b/node_modules")).unwrap();
            }
            for (location, _) in &paths {
                assert!(!root.join(location).exists());
            }
        }
        invoke(root, &args);
        for (location, version) in &paths {
            let path = root.join(location);
            assert!(!path.join("dirty").exists());
            assert_eq!(read(&path, "package.json")["version"], *version);
            assert_eq!(fs::read_to_string(path.join("test")).unwrap(), "test file");
            fs::write(path.join("dirty"), "stale").unwrap();
        }
        if args[0] == "ci" {
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                bytes
            );
        }
    }
}

#[test]
fn ci_removes_dirty_unhoisted_workspace_modules() {
    dirty_workspaces(true, false);
}

#[test]
fn ci_removes_dirty_hoisted_workspace_modules() {
    dirty_workspaces(false, false);
}

// A version-only lock resolves through a packument, then through the HTTP
// tarball cache. Only locks with a pinned digest can start with byDigest.
fn version_only_ci(optional: bool, indexed: bool) {
    use modpkg_cacache::entry_index::record;
    use modpkg_ssri::{Integrity, from_data};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_cacache");
    let section = if optional {
        "optionalDependencies"
    } else {
        "dependencies"
    };
    let pkg = json!({"name":"app","version":"1.0.0",section:{"demo":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut entry = json!({"version":"1.0.0"});
    if optional {
        entry["optional"] = json!(true);
    }
    let lock =
        json!({"lockfileVersion":3,"requires":true,"packages":{"":pkg,"node_modules/demo":entry}})
            .to_string();
    fs::write(root.join("package-lock.json"), &lock).unwrap();

    let meta = cached_package(root, "demo", json!({"version":"1.0.0"}));
    let url = "https://registry.invalid/demo/-/demo-1.0.0.tgz";
    let packument = json!({"name":"demo","dist-tags":{"latest":"1.0.0"},"versions":{
        "1.0.0":{"name":"demo","version":"1.0.0","dist":{"tarball":url,"integrity":meta["integrity"]}}
    }}).to_string();
    let hash = from_data(packument.as_bytes(), "sha512").unwrap();
    let sri = Integrity::parse(&hash.to_string()).unwrap();
    modpkg_cacache::write(&cache, &sri, packument.as_bytes()).unwrap();
    record(
        &cache,
        "https://registry.invalid/demo",
        &sri,
        packument.len(),
    )
    .unwrap();

    // Even a valid index for the same bytes at another URL is insufficient.
    let tarball = Integrity::parse(meta["integrity"].as_str().unwrap()).unwrap();
    let bytes = modpkg_cacache::read(&cache, &tarball).unwrap();
    record(
        &cache,
        "https://registry.invalid/other.tgz",
        &tarball,
        bytes.len(),
    )
    .unwrap();
    if indexed {
        record(&cache, url, &tarball, bytes.len()).unwrap();
    }
    let registry = "--registry=https://registry.invalid/";
    if indexed || optional {
        invoke(root, &["ci", registry, "--no-audit"]);
        let hidden = read(root, "node_modules/.package-lock.json");
        assert_eq!(
            hidden["packages"].get("node_modules/demo").is_some(),
            indexed
        );
    } else {
        fs::create_dir(root.join("node_modules")).unwrap();
        fs::write(root.join("node_modules/test-file"), "should not be removed").unwrap();
        failure(
            root,
            &[registry, "--no-audit", "--cache=cache"],
            "ENOTCACHED",
        );
    }
    assert_eq!(root.join("node_modules/demo").exists(), indexed);
    if indexed {
        assert_eq!(
            read(root, "node_modules/demo/package.json")["version"],
            "1.0.0"
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock
    );
}

#[test]
fn offline_version_only_required_needs_tarball_url_index() {
    version_only_ci(false, false);
}

#[test]
fn offline_version_only_optional_skips_unindexed_tarball() {
    version_only_ci(true, false);
}

#[test]
fn offline_version_only_replays_indexed_tarball() {
    version_only_ci(false, true);
    version_only_ci(true, true);
}

// npm/cli test/lib/commands/ci.js:520. The stale package is not an
// authority for identity, but its build marker must be detected before ci.
#[test]
fn strict_ci_with_unreadable_stale_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","version":"1.0.0","dependencies":{"dep":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"),json!({"name":"project","version":"1.0.0","lockfileVersion":3,"packages":{"":pkg,"node_modules/dep":{"version":"1.0.0","resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz"}}}).to_string()).unwrap();
    let dep = root.join("node_modules/dep");
    fs::create_dir_all(&dep).unwrap();
    fs::write(dep.join("package.json"), "{").unwrap();
    fs::write(dep.join("binding.gyp"), "{}").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "ci",
            "--offline",
            "--strict-allow-scripts",
            "--no-audit",
            "--no-fund",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(
        message.contains("ESTRICTALLOWSCRIPTS")
            && message.contains("dep@1.0.0 (install: node-gyp rebuild)"),
        "{out:?}"
    );
    assert!(dep.join("binding.gyp").is_file());
}

// npm/cli test/lib/commands/ci.js:54
#[test]
fn dry_run_reports_replacement_without_removing_modules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"test-package","version":"1.0.0","dependencies":{"abbrev":"^1.0.0"}});
    let dep = json!({"version":"1.0.0","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.0.0.tgz"});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"),json!({"name":"test-package","version":"1.0.0","lockfileVersion":2,"requires":true,"packages":{"":pkg,"node_modules/abbrev":dep},"dependencies":{"abbrev":dep}}).to_string()).unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::write(modules.join("test"), "test file that will not be removed").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ci", "--dry-run", "--offline"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("added 1 package, and removed 1 package in"),
        "{out:?}"
    );
    let report = invoke(root, &["--verbose", "ci", "-d", "--dry-run"]);
    assert_eq!(report["added"], 1);
    assert_eq!(report["removed"], 1);
    assert_eq!(report["remove"][0]["name"], "test");
    assert!(report["remove"][0].get("version").is_none());
    assert!(modules.join("test").is_file());
    assert!(!modules.join("abbrev").exists());
}

// Reduced from webpack/webpack-cli at 569ec6f5, checked against npm 12.2.3.
#[test]
fn install_normalizes_workspace_bin_maps_in_both_locks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/tool");
    fs::create_dir_all(&member).unwrap();
    let project = json!({"name":"app","version":"1.0.0","workspaces":["packages/*"],"bin":{"app":"./bin/main.js"}});
    let tool = json!({"name":"tool","version":"2.0.0","bin":{"tool":"./bin/cli.js","alias":"./lib/../bin/cli.js"}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(member.join("package.json"), tool.to_string()).unwrap();
    let expected = json!({"alias":"bin/cli.js","tool":"bin/cli.js"});
    for args in [&["install", "--package-lock-only"][..], &["install"]] {
        invoke(root, args);
        let public = read(root, "package-lock.json");
        assert_eq!(public["packages"][""]["bin"], json!({"app":"bin/main.js"}));
        assert_eq!(public["packages"]["packages/tool"]["bin"], expected);
        assert_eq!(read(root, "package.json"), project);
        assert_eq!(read(&member, "package.json"), tool);
    }
    let hidden = read(root, "node_modules/.package-lock.json");
    assert_eq!(hidden["packages"]["packages/tool"]["bin"], expected);
}

#[test]
fn remote_policy_rejects_sibling_before_integrity_validation() {
    let temp = fixture();
    let root = temp.path();
    let pkg = json!({"name":"test-package","version":"1.0.0","dependencies":{"abbrev":"^1.0.0"}});
    let meta =
        json!({"version":"1.0.0","resolved":"https://registry.example.com/evil/abbrev-1.0.0.tgz"});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({
            "name":"test-package","version":"1.0.0","lockfileVersion":2,"requires":true,
            "packages":{"":pkg,"node_modules/abbrev":meta},"dependencies":{"abbrev":meta}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "//registry.example.com/npm/:_authToken=test-path-token\n",
    )
    .unwrap();
    failure(
        root,
        &[
            "--allow-remote=none",
            "--registry=https://registry.example.com/npm/",
        ],
        "EALLOWREMOTE",
    );
    assert!(!root.join("node_modules/abbrev").exists());
}

#[test]
fn ci_with_workspace_filter_cleans_unselected_packages() {
    dirty_workspaces(false, true);
    dirty_workspaces(true, true);
}

fn audit_fixture() -> tempfile::TempDir {
    let tmp = fixture();
    let root = tmp.path();
    let mut pkg = read(root, "package.json");
    pkg["scripts"] = json!({"install":"echo SHOULD_NOT_RUN && exit 1"});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let dep = cached_package(root, "abbrev", json!({"version":"1.0.0"}));
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/abbrev":dep}}).to_string(),
    )
    .unwrap();
    tmp
}

#[test]
fn no_audit_and_ignore_scripts() {
    let tmp = audit_fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args([
            "ci",
            "--no-audit",
            "--offline",
            "--ignore-scripts",
            "--cache",
            "cache",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("added 1 package in"));
    assert!(!tmp.path().join("node_modules/test-file").exists());
}

fn audited_ci(runs: usize) {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        time::Duration,
    };
    let tmp = audit_fixture();
    let root = tmp.path();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/", server.local_addr().unwrap());
    server.set_nonblocking(true).unwrap();
    for _ in 0..runs {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(root)
            .args([
                "ci",
                "--audit",
                "--ignore-scripts",
                "--cache",
                "cache",
                "--registry",
                &registry,
            ])
            .env("npm_config_offline", "false");
        let child = std::thread::spawn(move || command.output().unwrap());
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let stream = loop {
            match server.accept() {
                Ok((stream, _)) => break stream,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline
                        && !child.is_finished() =>
                {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => panic!("expected audit request"),
            }
        };
        // On macOS an accepted socket inherits the listener mode.
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(
            line.starts_with("POST /-/npm/v1/security/advisories/bulk "),
            "{line}"
        );
        let mut size = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some(len) = line.to_lowercase().strip_prefix("content-length: ") {
                size = Some(len.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; size.unwrap()];
        reader.read_exact(&mut body).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            json!({"abbrev":["1.0.0"]})
        );
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .unwrap();
        drop(reader);
        let result = child.join().unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(
            String::from_utf8_lossy(&result.stdout)
                .contains("added 1 package, and audited 2 packages in"),
            "{result:?}"
        );
        assert!(!root.join("node_modules/test-file").exists());
        assert!(root.join("node_modules/abbrev/test").is_file());
        fs::write(root.join("node_modules/test-file"), "stale").unwrap();
    }
}

#[test]
fn reifies_audits_and_cleans() {
    audited_ci(1);
}

#[test]
fn repeat_reifies_audits_and_cleans() {
    audited_ci(2);
}

#[test]
fn nested_member_ci_uses_root_lock_and_includes_workspace_dependencies() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    for name in ["a", "b", "c"] {
        let location = format!("packages/{name}");
        let member = root.join(&location);
        fs::create_dir_all(member.join("src")).unwrap();
        let mut manifest = json!({"name":name,"version":"1.0.0"});
        if name == "b" {
            manifest["dependencies"] = json!({"c":"*"});
        }
        fs::write(member.join("package.json"), manifest.to_string()).unwrap();
        lock["packages"][&location] = manifest;
        lock["packages"][format!("node_modules/{name}")] = json!({"link":true,"resolved":location});
    }
    let bytes = lock.to_string();
    fs::write(root.join("package-lock.json"), &bytes).unwrap();
    invoke(&root.join("packages/b/src"), &["ci"]);
    let hidden = read(root, "node_modules/.package-lock.json");
    for member in ["b", "c"] {
        assert!(
            root.join(format!("node_modules/{member}/package.json"))
                .is_file()
        );
        assert_eq!(
            hidden["packages"][format!("node_modules/{member}")]["resolved"],
            format!("packages/{member}")
        );
    }
    assert!(hidden["packages"].get("packages/a").is_none());
    assert!(!root.join("node_modules/a").exists());
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        bytes
    );
    assert!(
        !root
            .join("packages/b/node_modules/.package-lock.json")
            .exists()
    );
}

#[test]
fn registry_tarball_is_allowed_with_remote_disabled() {
    let tmp = audit_fixture();
    invoke(
        tmp.path(),
        &["install", "--allow-remote=none", "--no-audit"],
    );
    assert_eq!(
        read(tmp.path(), "node_modules/abbrev/package.json")["name"],
        "abbrev"
    );
}

// npm/cli test/lib/commands/ci.js and test/fixtures/allow-scripts-orphan.js.
// A missing intermediate package leaves this script-bearing lock entry
// unreachable from both workspace links and file dependencies.
fn lock_only_orphan(workspace: bool, denied: bool, strict: bool, json_output: bool) {
    orphan_install("ci", workspace, denied, strict, json_output, false);
}

fn orphan_install(
    cmd: &str,
    workspace: bool,
    denied: bool,
    strict: bool,
    json_output: bool,
    required_scripts: bool,
) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"abbrev":"1.0.0"}});
    let mut pkg = if workspace {
        json!({"name":"project","version":"1.0.0","workspaces":["app"]})
    } else {
        json!({"name":"project","version":"1.0.0","dependencies":{"app":"file:app"}})
    };
    if required_scripts {
        pkg["scripts"] = json!({"preinstall":"echo root-preinstall > events"});
    }
    let lock_root = pkg.clone();
    if denied {
        pkg["allowScripts"] = json!({"orphan":false});
    }
    fs::create_dir(root.join("app")).unwrap();
    fs::write(root.join("app/package.json"), app.to_string()).unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut meta = cached_package(root, "abbrev", json!({"version":"1.0.0"}));
    if required_scripts {
        meta["hasInstallScript"] = true.into();
    }
    let orphan = "app/node_modules/abbrev/node_modules/orphan";
    let bytes=json!({"lockfileVersion":3,"packages":{
        "":lock_root,"app":app,"node_modules/app":{"resolved":"app","link":true},
        "node_modules/abbrev":meta,
        (orphan):{"version":"1.0.0","resolved":"https://registry.npmjs.org/orphan/-/orphan-1.0.0.tgz","hasInstallScript":true,"extraneous":true}
    }}).to_string();
    fs::write(root.join("package-lock.json"), &bytes).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(root)
        .args([
            cmd,
            "--offline",
            "--cache",
            "cache",
            "--no-fund",
            "--no-audit",
        ])
        .arg(format!("--strict-allow-scripts={strict}"));
    if json_output {
        command.arg("--json");
    }
    let out = command.output().unwrap();
    if required_scripts {
        assert!(!out.status.success(), "{out:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(
            err.contains(concat!(
                "mod error code ESTRICTALLOWSCRIPTS\n",
                "mod error --strict-allow-scripts: 1 package(s) have install scripts not covered by allowScripts:\n",
                "mod error   abbrev@1.0.0 (install: (install scripts present))\n"
            )),
            "{err}"
        );
        assert!(!err.contains("orphan@"), "{err}");
        assert_eq!(
            fs::read_to_string(root.join("events")).unwrap().trim(),
            "root-preinstall"
        );
        assert!(!root.join("node_modules/abbrev").exists());
        return;
    }
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("install-scripts"));
    assert_eq!(
        read(root, "node_modules/abbrev/package.json")["version"],
        "1.0.0"
    );
    assert_eq!(
        fs::read_to_string(root.join("node_modules/abbrev/test")).unwrap(),
        "test file"
    );
    assert!(!root.join(orphan).exists());
    if cmd == "ci" {
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            bytes
        );
    }
    if json_output {
        let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(result.get("unreviewedScripts").is_none());
    } else {
        let listed = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["install-scripts", "ls"])
            .env("npm_config_offline", "true")
            .env("npm_config_cache", root.join("cache"))
            .output()
            .unwrap();
        assert!(listed.status.success(), "{listed:?}");
        assert!(
            String::from_utf8_lossy(&listed.stdout)
                .contains("No packages with unreviewed install scripts"),
            "{listed:?}"
        );
    }
}

#[test]
fn ci_orphan_workspace_unreviewed() {
    lock_only_orphan(true, false, false, false);
}

#[test]
fn ci_orphan_workspace_unreviewed_strict() {
    lock_only_orphan(true, false, true, false);
}

#[test]
fn ci_orphan_workspace_denied() {
    lock_only_orphan(true, true, false, false);
}

#[test]
fn ci_orphan_workspace_denied_strict() {
    lock_only_orphan(true, true, true, false);
}

#[test]
fn ci_orphan_file_link_unreviewed() {
    lock_only_orphan(false, false, false, false);
}

#[test]
fn ci_orphan_file_link_unreviewed_strict() {
    lock_only_orphan(false, false, true, false);
}

#[test]
fn ci_orphan_file_link_denied() {
    lock_only_orphan(false, true, false, false);
}

#[test]
fn ci_orphan_file_link_denied_strict() {
    lock_only_orphan(false, true, true, false);
}

#[test]
fn strict_ci_json_excludes_lock_only_orphan() {
    lock_only_orphan(true, false, true, true);
}

#[test]
fn strict_ci_rejects_gyp_discovered_after_extraction() {
    let temp = fixture();
    let root = temp.path();
    let mut pkg = read(root, "package.json");
    pkg["scripts"] = json!({"preinstall":"node check.cjs","install":"echo install >> events"});
    fs::write(
        root.join("check.cjs"),
        r#"const fs = require('node:fs')
if (fs.existsSync('node_modules/test-file')) process.exit(7)
fs.appendFileSync('events', 'preinstall')
"#,
    )
    .unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let dir = root.join("tarballs/abbrev-1.0.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("binding.gyp"), "{}").unwrap();
    let meta = cached_package(root, "abbrev", json!({"version":"1.0.0"}));
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/abbrev":meta}}).to_string(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "ci",
            "--strict-allow-scripts",
            "--no-audit",
            "--offline",
            "--cache",
            "cache",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(
        message.contains("ESTRICTALLOWSCRIPTS")
            && message.contains("abbrev@1.0.0 (install: node-gyp rebuild)"),
        "{out:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("events")).unwrap(),
        "preinstall"
    );
    assert!(!root.join("node_modules/abbrev").exists());
    assert!(!root.join("node_modules/test-file").exists());
}

// npm/cli test/lib/commands/install.js, issue #8726. Keep the offline
// packuments separate from the tarballs to exercise actual version selection.
fn seed_peer_packument(root: &Path, name: &str, entries: &[serde_json::Value]) {
    let mut data = json!({"name":name,"dist-tags":{"latest":entries.last().unwrap()["version"]},"versions":{}});
    for entry in entries {
        let version = entry["version"].as_str().unwrap();
        let mut pkg = entry.clone();
        pkg["name"] = json!(name);
        pkg["dist"] = json!({"tarball":entry["resolved"],"integrity":entry["integrity"]});
        data["versions"][version] = pkg;
    }
    write_packument(root, name, &data);
}

fn write_packument(root: &Path, name: &str, data: &serde_json::Value) {
    let bytes = data.to_string();
    let cache = root.join("cache/_cacache");
    let sri = modpkg_ssri::from_data(bytes.as_bytes(), "sha512").unwrap();
    let digest = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
    modpkg_cacache::write(&cache, &digest, bytes.as_bytes()).unwrap();
    modpkg_cacache::entry_index::record(
        &cache,
        &format!("https://registry.npmjs.org/{name}"),
        &digest,
        bytes.len(),
    )
    .unwrap();
}

fn install_8726(locked: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (linter, scanner, hint, fetcher) = if locked {
        ("linter", "scanner", "hint", "fetcher")
    } else {
        (
            "addons-linter",
            "addons-scanner",
            "htmlhint",
            "node-fetcher",
        )
    };
    let pkg = json!({"name":"test-package","version":"1.0.0","devDependencies":{(linter):"1.0.0",(hint):"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"name":"test-package","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":pkg}});
    for (name, meta) in [
        (
            linter,
            json!({"version":"1.0.0","dependencies":{(scanner):"1.0.0"}}),
        ),
        (
            scanner,
            json!({"version":"1.0.0","peerDependencies":{(fetcher):"1.0.0"},"peerDependenciesMeta":{(fetcher):{"optional":true}}}),
        ),
        (
            hint,
            json!({"version":"1.0.0","dependencies":{(fetcher):"^1.0.0"}}),
        ),
        (fetcher, json!({"version":"1.1.0"})),
    ] {
        let mut entry = cached_package(root, name, meta);
        if name == fetcher {
            seed_peer_packument(
                root,
                name,
                &[
                    cached_package(root, name, json!({"version":"1.0.0"})),
                    entry.clone(),
                ],
            );
        } else if !locked {
            seed_peer_packument(root, name, std::slice::from_ref(&entry));
        }
        entry["dev"] = json!(true);
        lock["packages"][format!("node_modules/{name}")] = entry;
    }
    if locked {
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    }
    for command in ["install", "ci", "install"] {
        invoke(
            root,
            &[
                command,
                "--no-audit",
                "--registry=https://registry.npmjs.org/",
            ],
        );
        assert_eq!(
            read(root, "package-lock.json")["packages"][format!("node_modules/{fetcher}")]["version"],
            "1.0.0"
        );
        assert_eq!(
            read(root, &format!("node_modules/{fetcher}/package.json"))["version"],
            "1.0.0"
        );
    }
}

#[test]
fn locked_install_replaces_optional_peer_provider() {
    install_8726(true);
}
#[test]
fn fresh_install_requeues_scanner() {
    install_8726(false);
}

#[test]
fn no_save_install_preserves_invalid_optional_peer() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"app","dependencies":{"alpha":"1.0.0","beta":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock=json!({"lockfileVersion":3,"packages":{
        "":pkg,
        "node_modules/alpha":cached_package(root,"alpha",json!({"version":"1.0.0","peerDependencies":{"shared":"1.0.0"},"peerDependenciesMeta":{"shared":{"optional":true}}})),
        "node_modules/beta":cached_package(root,"beta",json!({"version":"1.0.0","dependencies":{"shared":"^1.0.0"}})),
        "node_modules/shared":cached_package(root,"shared",json!({"version":"1.1.0"}))
    }}).to_string();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    invoke(root, &["install", "--no-save", "--no-audit"]);
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock
    );
    assert_eq!(
        read(root, "node_modules/shared/package.json")["version"],
        "1.1.0"
    );
}

// npm/cli #9342. A proxy has a version key but no manifest version.
// The optional package must never enter public or hidden lock metadata.
#[test]
fn incomplete_optional_proxy_manifest_is_not_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"test-incomplete-manifest","version":"1.0.0","devDependencies":{"esbuild":"^0.27.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let parent = cached_package(
        root,
        "esbuild",
        json!({"version":"0.27.7","optionalDependencies":{"aix-ppc64":"0.27.7"}}),
    );
    seed_peer_packument(root, "esbuild", &[parent]);
    write_packument(
        root,
        "aix-ppc64",
        &json!({
            "name":"aix-ppc64","dist-tags":{"latest":"0.27.7"},
            "versions":{"0.27.7":{
                "_id":"aix-ppc64@0.27.7","name":"aix-ppc64",
                "dist":{"tarball":"https://registry.npmjs.org/aix-ppc64/-/aix-ppc64-0.27.7.tgz"}
            }}
        }),
    );
    for cmd in ["install", "ci"] {
        invoke(
            root,
            &[cmd, "--no-audit", "--registry=https://registry.npmjs.org/"],
        );
        assert_eq!(
            read(root, "node_modules/esbuild/package.json")["version"],
            "0.27.7"
        );
        assert!(!root.join("node_modules/aix-ppc64").exists());
        for file in ["package-lock.json", "node_modules/.package-lock.json"] {
            let lock = read(root, file);
            assert_eq!(
                lock["packages"]["node_modules/esbuild"]["optionalDependencies"]["aix-ppc64"],
                "0.27.7"
            );
            assert!(lock["packages"].get("node_modules/aix-ppc64").is_none());
        }
    }
}

fn node_gyp_probe_path(root: &Path) -> std::ffi::OsString {
    let bin = root.join("stub");
    fs::create_dir(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shim = bin.join("node-gyp");
        fs::write(
            &shim,
            "#!/bin/sh\nprintf '%s %s %s\\n' \"$npm_lifecycle_event\" \"$npm_lifecycle_script\" \"$*\" >> \"$MOD_GYP_LOG\"\n",
        )
        .unwrap();
        fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(
        bin.join("node-gyp.cmd"),
        "@>>\"%MOD_GYP_LOG%\" echo %npm_lifecycle_event% %npm_lifecycle_script% %*\r\n",
    )
    .unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(bin).chain(std::env::split_paths(&path));
    std::env::join_paths(paths).unwrap()
}

enum NativeInstall {
    Local,
    Linked,
    Global,
    Optional,
    Upgrade,
}

// npm/cli test/lib/commands/install.js:611 uses a mock registry to conceal
// binding.gyp until extraction. Seed the real cache with a local archive.
fn strict_native_install(mode: NativeInstall) {
    let optional = matches!(mode, NativeInstall::Optional);
    let upgrade = matches!(mode, NativeInstall::Upgrade);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut project = json!({"name":"project","version":"1.0.0","scripts":{"preinstall":"echo preinstall >> events","install":"echo install >> events"}});
    if optional {
        project["optionalDependencies"] = json!({"native-addon":"1.0.0"});
    }
    if upgrade {
        project["dependencies"] = json!({"native-addon":"1.0.0"});
    }
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let prefix = root.join("global-prefix");
    let target = if matches!(mode, NativeInstall::Global) {
        fs::create_dir(&prefix).unwrap();
        if cfg!(windows) {
            prefix.clone()
        } else {
            prefix.join("lib")
        }
    } else {
        root.to_path_buf()
    };
    let installed = target.join("node_modules/native-addon");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    fs::write(root.join("node_modules/keep.txt"), "keep").unwrap();
    let lock = json!({"name":"project","version":"1.0.0","lockfileVersion":3,"packages":{
        "":project,
        "node_modules/native-addon":{"version":"1.0.0","resolved":"https://registry.npmjs.org/native-addon/-/native-addon-1.0.0.tgz"}
    }});
    if upgrade {
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        fs::create_dir(&installed).unwrap();
        fs::write(
            installed.join("package.json"),
            r#"{"name":"native-addon","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(installed.join("old.txt"), "keep").unwrap();
    }
    let version = if upgrade { "2.0.0" } else { "1.0.0" };
    let package = root.join(format!("tarballs/native-addon-{version}"));
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("binding.gyp"), "{}").unwrap();
    let meta = cached_package(root, "native-addon", json!({"version":version}));
    seed_peer_packument(root, "native-addon", &[meta]);
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(root)
        .args([
            "install",
            "--offline",
            "--strict-allow-scripts",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ])
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PATH", node_gyp_probe_path(root))
        .env("MOD_GYP_LOG", root.join("events"));
    match mode {
        NativeInstall::Global => {
            command.args(["--global", "--prefix"]).arg(&prefix);
        }
        NativeInstall::Linked => {
            command.arg("--install-strategy=linked");
        }
        _ => {}
    }
    if !optional {
        command.arg(if upgrade {
            "native-addon@2.0.0"
        } else {
            "native-addon"
        });
    }
    assert!(!installed.join("binding.gyp").exists());
    let out = command.output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("ESTRICTALLOWSCRIPTS")
            && error.contains(&format!(
                "native-addon@{version} (install: node-gyp rebuild)"
            )),
        "{error}"
    );
    assert!(!installed.join("binding.gyp").exists());
    assert_eq!(
        fs::read_to_string(root.join("node_modules/keep.txt")).unwrap(),
        "keep"
    );
    assert_eq!(read(root, "package.json"), project);
    if upgrade {
        assert_eq!(read(root, "package-lock.json"), lock);
        assert_eq!(
            fs::read_to_string(installed.join("old.txt")).unwrap(),
            "keep"
        );
    } else {
        assert_eq!(
            installed.symlink_metadata().unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(!root.join("package-lock.json").exists());
    }
    if optional {
        assert_eq!(
            fs::read_to_string(root.join("events")).unwrap().trim(),
            "preinstall"
        );
    } else {
        assert!(!root.join("events").exists());
    }
}
#[test]
fn strict_rejects_native_addition() {
    strict_native_install(NativeInstall::Local);
}
#[test]
fn strict_rejects_native_linked_addition() {
    strict_native_install(NativeInstall::Linked);
}
#[test]
fn strict_rejects_native_global_addition() {
    strict_native_install(NativeInstall::Global);
}
#[test]
fn strict_rejects_native_optional_dependency() {
    strict_native_install(NativeInstall::Optional);
}
#[test]
fn strict_native_upgrade_preserves_previous_package() {
    strict_native_install(NativeInstall::Upgrade);
}

#[test]
fn install_orphan_workspace_unreviewed() {
    orphan_install("install", true, false, false, false, false);
}

#[test]
fn install_orphan_workspace_unreviewed_strict() {
    orphan_install("install", true, false, true, false, false);
}

#[test]
fn install_orphan_workspace_denied() {
    orphan_install("install", true, true, false, false, false);
}

#[test]
fn install_orphan_workspace_denied_strict() {
    orphan_install("install", true, true, true, false, false);
}

#[test]
fn install_orphan_file_link_unreviewed() {
    orphan_install("install", false, false, false, false, false);
}

#[test]
fn install_orphan_file_link_unreviewed_strict() {
    orphan_install("install", false, false, true, false, false);
}

#[test]
fn install_orphan_file_link_denied() {
    orphan_install("install", false, true, false, false, false);
}

#[test]
fn install_orphan_file_link_denied_strict() {
    orphan_install("install", false, true, true, false, false);
}

#[test]
fn install_json_excludes_orphan() {
    orphan_install("install", true, false, true, true, false);
}

#[test]
fn install_required_unreviewed_sibling_rejected() {
    orphan_install("install", true, false, true, false, true);
}

// npm/cli install.js --workspace cases. Only the selected tarballs are
// in the cache, so fetching the other member's lock entry must fail.
fn filtered_install(nested: bool, dirty: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"app","workspaces":["workspace-a","workspace-b"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    let second = if nested { "abbrev" } else { "lodash" };
    for (name, dep, version) in [
        ("workspace-a", "abbrev", "1.1.0"),
        ("workspace-b", second, "1.1.1"),
    ] {
        let entry = json!({"name":name,"version":"1.0.0","dependencies":{(dep):version}});
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("package.json"), entry.to_string()).unwrap();
        lock["packages"][name] = entry;
        lock["packages"][format!("node_modules/{name}")] = json!({"link":true,"resolved":name});
    }
    lock["packages"]["node_modules/abbrev"] = json!({"version":"1.1.0","resolved":"https://registry.npmjs.org/abbrev/-/abbrev-1.1.0.tgz"});
    let target = if nested {
        "workspace-b/node_modules/abbrev"
    } else {
        "node_modules/lodash"
    };
    lock["packages"][target] = cached_package(root, second, json!({"version":"1.1.1"}));
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let other = root.join("node_modules/abbrev");
    if dirty {
        fs::create_dir_all(&other).unwrap();
        fs::write(
            other.join("package.json"),
            r#"{"name":"abbrev","version":"1.1.0"}"#,
        )
        .unwrap();
        fs::write(other.join("dirty"), "keep me").unwrap();
        fs::create_dir_all(root.join("workspace-a/node_modules")).unwrap();
        fs::write(root.join("workspace-a/node_modules/untouched"), "keep me").unwrap();
    }
    for selector in ["--workspace=workspace-b", "-w=workspace-b"] {
        let out = invoke(root, &["install", "--no-audit", selector]);
        assert_eq!(out["removed"], 0);
        assert_eq!(
            read(root, &format!("{target}/package.json"))["version"],
            "1.1.1"
        );
        assert!(!root.join("node_modules/workspace-a").exists());
        let hidden = read(root, "node_modules/.package-lock.json");
        assert_eq!(hidden["packages"][target]["version"], "1.1.1");
        if dirty {
            assert_eq!(fs::read_to_string(other.join("dirty")).unwrap(), "keep me");
            assert_eq!(
                fs::read_to_string(root.join("workspace-a/node_modules/untouched")).unwrap(),
                "keep me"
            );
            assert_eq!(
                hidden["packages"]["node_modules/abbrev"]["version"],
                "1.1.0"
            );
        } else {
            assert!(!other.exists());
            assert!(hidden["packages"].get("node_modules/abbrev").is_none());
        }
        let public = read(root, "package-lock.json");
        assert_eq!(
            public["packages"]["node_modules/abbrev"]["version"],
            "1.1.0"
        );
    }
}

#[test]
fn selected_workspace_installs_only_nested_package() {
    filtered_install(true, false);
}
#[test]
fn selected_workspace_installs_only_hoisted_package() {
    filtered_install(false, false);
}
#[test]
fn selected_workspace_preserves_dirty_unselected_package() {
    filtered_install(false, true);
}

#[test]
fn selected_workspace_installs_shared_dependencies_and_optional_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"app","workspaces":["a","b"],"dependencies":{"root-only":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    for name in ["a", "b"] {
        let entry = json!({"name":name,"version":"1.0.0","dependencies":{"shared":"1.0.0"}});
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("package.json"), entry.to_string()).unwrap();
        lock["packages"][name] = entry;
        lock["packages"][format!("node_modules/{name}")] = json!({"link":true,"resolved":name});
    }
    for name in ["shared", "root-only"] {
        lock["packages"][format!("node_modules/{name}")] =
            cached_package(root, name, json!({"version":"1.0.0"}));
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let out = invoke(root, &["install", "-w", "b", "--no-audit"]);
    assert_eq!(out["added"], 2);
    assert!(root.join("node_modules/shared/package.json").is_file());
    assert!(root.join("node_modules/b/package.json").is_file());
    assert!(!root.join("node_modules/a").exists());
    assert!(!root.join("node_modules/root-only").exists());
    let out = invoke(
        root,
        &[
            "install",
            "--workspace=b",
            "--include-workspace-root",
            "--no-audit",
        ],
    );
    assert_eq!(out["added"], 1);
    assert!(root.join("node_modules/root-only/package.json").is_file());
    assert!(!root.join("node_modules/a").exists());
    let out = invoke(root, &["install", "--workspace=a", "--no-audit"]);
    assert_eq!(out["added"], 1);
    assert!(root.join("node_modules/a/package.json").is_file());
    assert!(root.join("node_modules/b/package.json").is_file());
    assert!(root.join("node_modules/root-only/package.json").is_file());
}

#[test]
fn selected_workspace_failure_rolls_back_and_does_not_rebuild_siblings() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = json!({"name":"project","workspaces":["a","b"]});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for (name, script) in [
        ("a", "echo unrelated > ran"),
        ("b", "node -e \"process.exit(7)\""),
    ] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(
            root.join(name).join("package.json"),
            json!({"name":name,"version":"1.0.0","scripts":{"install":script}}).to_string(),
        )
        .unwrap();
    }
    let old = root.join("node_modules/unselected");
    fs::create_dir_all(&old).unwrap();
    fs::write(
        old.join("package.json"),
        r#"{"name":"unselected","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(old.join("dirty"), "original").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--workspace=b",
            "--offline",
            "--no-audit",
            "--no-fund",
        ])
        .env("npm_config_cache", root.join("cache"))
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ELIFECYCLE"),
        "{out:?}"
    );
    assert!(!root.join("a/ran").exists());
    assert!(!root.join("node_modules/b").is_symlink());
    assert!(!root.join("package-lock.json").exists());
    assert_eq!(fs::read_to_string(old.join("dirty")).unwrap(), "original");
}

#[cfg(unix)]
#[test]
fn selected_workspace_never_copies_via_escaping_symlink() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("package.json"), r#"{"workspaces":["b"]}"#).unwrap();
    fs::create_dir(root.join("b")).unwrap();
    fs::write(
        root.join("b/package.json"),
        r#"{"name":"b","version":"1.0.0"}"#,
    )
    .unwrap();
    let old = root.join("node_modules/unselected");
    fs::create_dir_all(&old).unwrap();
    fs::write(
        old.join("package.json"),
        r#"{"name":"unselected","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join("untouched"), "original").unwrap();
    std::os::unix::fs::symlink("../../untouched", old.join("outside")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--workspace=b",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
        ])
        .env("npm_config_cache", root.join("cache"))
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCATION"),
        "{out:?}"
    );
    assert!(old.join("outside").is_symlink());
    assert_eq!(
        fs::read_to_string(root.join("untouched")).unwrap(),
        "original"
    );
}

fn editable_members() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    for name in ["a", "b", "c"] {
        let member = root.join("packages").join(name);
        fs::create_dir_all(&member).unwrap();
        fs::write(
            member.join("package.json"),
            json!({"name":name,"version":"1.2.3"}).to_string(),
        )
        .unwrap();
    }
    tmp
}

#[test]
fn workspace_directory_argument_is_saved_relative_to_consumer() {
    let tmp = editable_members();
    let root = tmp.path();
    let untouched = fs::read(root.join("packages/b/package.json")).unwrap();
    invoke(
        root,
        &["install", "./packages/a", "--workspace=c", "--no-audit"],
    );
    assert_eq!(
        read(root, "packages/c/package.json")["dependencies"]["a"],
        "file:../a"
    );
    assert_eq!(
        read(root, "package-lock.json")["packages"]["packages/c"]["dependencies"]["a"],
        "file:../a"
    );
    assert!(root.join("node_modules/a/package.json").is_file());
    assert!(root.join("node_modules/c/package.json").is_file());
    assert!(!root.join("node_modules/b").exists());
    invoke(root, &["remove", "a", "--workspace=c", "--no-audit"]);
    assert!(
        read(root, "packages/c/package.json")
            .get("dependencies")
            .is_none()
    );
    assert_eq!(
        fs::read(root.join("packages/b/package.json")).unwrap(),
        untouched
    );
    assert!(root.join("node_modules/a/package.json").is_file());
    assert!(!root.join("node_modules/b").exists());
}

#[test]
fn workspace_mutations_preserve_unselected_and_remove_only_orphans() {
    let tmp = editable_members();
    let root = tmp.path();
    let first = cached_package(root, "demo", json!({"version":"1.0.0"}));
    seed_peer_packument(root, "demo", std::slice::from_ref(&first));
    let mut original = Vec::new();
    for file in [
        "package.json",
        "packages/b/package.json",
        "packages/c/package.json",
    ] {
        original.push((file, fs::read(root.join(file)).unwrap()));
    }
    let other = root.join("node_modules/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(
        other.join("package.json"),
        r#"{"name":"other","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(other.join("dirty"), "keep").unwrap();
    let run = |cmd: &str| {
        let report = invoke(
            root,
            &[
                cmd,
                "demo",
                "--workspace=a",
                "--registry=https://registry.npmjs.org/",
                "--no-audit",
            ],
        );
        assert_eq!(fs::read_to_string(other.join("dirty")).unwrap(), "keep");
        for (file, bytes) in &original {
            assert_eq!(&fs::read(root.join(file)).unwrap(), bytes);
        }
        assert!(!root.join("node_modules/b").exists());
        assert!(!root.join("node_modules/c").exists());
        report
    };
    run("install");
    assert_eq!(
        read(root, "packages/a/package.json")["dependencies"]["demo"],
        "^1.0.0"
    );
    assert_eq!(
        read(root, "node_modules/demo/package.json")["version"],
        "1.0.0"
    );
    let second = cached_package(root, "demo", json!({"version":"1.1.0"}));
    seed_peer_packument(root, "demo", &[first, second]);
    run("update");
    assert_eq!(
        read(root, "packages/a/package.json")["dependencies"]["demo"],
        "^1.0.0"
    );
    assert_eq!(
        read(root, "node_modules/demo/package.json")["version"],
        "1.1.0"
    );
    let report = run("remove");
    assert_eq!(report["removed"], 1);
    assert!(!root.join("node_modules/demo").exists());
    assert!(
        read(root, "packages/a/package.json")
            .get("dependencies")
            .is_none()
    );
    assert!(
        read(root, "package-lock.json")["packages"]
            .get("node_modules/demo")
            .is_none()
    );
}

#[test]
fn workspace_remove_keeps_a_shared_provider() {
    let tmp = editable_members();
    let root = tmp.path();
    let pkg = cached_package(root, "demo", json!({"version":"1.0.0"}));
    seed_peer_packument(root, "demo", &[pkg]);
    invoke(
        root,
        &[
            "install",
            "demo",
            "-w",
            "a",
            "-w",
            "c",
            "--registry=https://registry.npmjs.org/",
            "--no-audit",
        ],
    );
    fs::write(root.join("node_modules/demo/dirty"), "shared").unwrap();
    invoke(root, &["remove", "demo", "--workspace=a", "--no-audit"]);
    assert_eq!(
        fs::read_to_string(root.join("node_modules/demo/dirty")).unwrap(),
        "shared"
    );
    assert!(
        read(root, "packages/a/package.json")
            .get("dependencies")
            .is_none()
    );
    assert_eq!(
        read(root, "packages/c/package.json")["dependencies"]["demo"],
        "^1.0.0"
    );
    assert!(root.join("node_modules/c/package.json").is_file());
    assert!(!root.join("node_modules/b").exists());
}

// npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js, adding
// an existing dependency and explicitly installing optional peers.
#[test]
fn bare_add_uses_existing_range_until_an_explicit_tag_replaces_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"devDependencies":{"lodash":"^3.9.1"}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("node_modules/lodash")).unwrap();
    fs::write(
        root.join("node_modules/lodash/package.json"),
        r#"{"version":"3.9.1"}"#,
    )
    .unwrap();
    let entries = ["3.9.1", "3.10.1", "4.17.21"]
        .map(|version| cached_package(root, "lodash", json!({"version":version})));
    seed_peer_packument(root, "lodash", &entries);
    for (spec, version) in [
        ("lodash", "3.10.1"),
        ("lodash@*", "3.10.1"),
        ("lodash@latest", "4.17.21"),
    ] {
        invoke(
            root,
            &[
                "install",
                spec,
                "--no-audit",
                "--registry=https://registry.npmjs.org/",
            ],
        );
        let pkg = read(root, "package.json");
        assert_eq!(pkg["devDependencies"]["lodash"], format!("^{version}"));
        assert!(pkg.get("dependencies").is_none());
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"]["node_modules/lodash"]["version"], version);
        assert_eq!(
            read(root, "node_modules/lodash/package.json")["version"],
            version
        );
    }
    // A narrower saved range still constrains both selection and the
    // persisted prefix, even if the requested version is already installed.
    fs::write(
        root.join("package.json"),
        r#"{"devDependencies": {"lodash": "~3.9.1"}}"#,
    )
    .unwrap();
    invoke(
        root,
        &[
            "install",
            "lodash",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ],
    );
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        r#"{"devDependencies":{"lodash":"~3.9.1"}}"#
    );
    assert_eq!(
        read(root, "node_modules/lodash/package.json")["version"],
        "3.9.1"
    );
}

#[test]
fn optional_peers_as_dev_or_explicit_requests() {
    for (arg, flag) in [
        ("abbrev", None),
        ("wrappy", Some("-D")),
        ("abbrev", Some("--save-peer")),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let manifest = json!({"peerDependencies":{"abbrev":"","wrappy":""},"devDependencies":{"wrappy":""},"peerDependenciesMeta":{"wrappy":{"optional":true},"abbrev":{"optional":true}}});
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        for (name, version) in [("abbrev", "1.1.1"), ("wrappy", "1.0.2")] {
            seed_peer_packument(
                root,
                name,
                &[cached_package(root, name, json!({"version":version}))],
            );
        }
        let mut args = vec![
            "install",
            arg,
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ];
        args.extend(flag);
        invoke(root, &args);
        let pkg = read(root, "package.json");
        assert_eq!(
            pkg["peerDependenciesMeta"],
            manifest["peerDependenciesMeta"]
        );
        assert_eq!(pkg["peerDependencies"]["wrappy"], "");
        let lock = read(root, "package-lock.json");
        if arg == "abbrev" {
            assert_eq!(pkg["peerDependencies"]["abbrev"], "^1.1.1");
            assert!(root.join("node_modules/abbrev/package.json").is_file());
            assert_eq!(
                lock["packages"][""]["peerDependenciesMeta"]["abbrev"]["optional"],
                flag.is_none()
            );
        } else {
            assert_eq!(pkg["devDependencies"]["wrappy"], "^1.0.2");
            assert!(root.join("node_modules/wrappy/package.json").is_file());
        }
        if flag == Some("--save-peer") {
            assert_eq!(lock["packages"]["node_modules/abbrev"]["peer"], true);
            invoke(root, &["ci", "--no-audit"]);
            assert!(!root.join("node_modules/abbrev").exists());
            assert!(root.join("node_modules/wrappy/package.json").is_file());
            assert_eq!(read(root, "package-lock.json"), lock);
        }
    }
}

#[test]
fn bare_add_preserves_existing_alias_and_local_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"tool":"npm:actual@1","local":"file:./local"}}"#,
    )
    .unwrap();
    fs::create_dir(root.join("local")).unwrap();
    fs::write(
        root.join("local/package.json"),
        r#"{"name":"local","version":"1.0.0"}"#,
    )
    .unwrap();
    let entries = ["1.2.3", "2.0.0"]
        .map(|version| cached_package(root, "actual", json!({"version":version})));
    seed_peer_packument(root, "actual", &entries);
    invoke(
        root,
        &[
            "install",
            "tool",
            "local",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ],
    );
    let pkg = read(root, "package.json");
    assert_eq!(pkg["dependencies"]["tool"], "npm:actual@^1.2.3");
    assert_eq!(pkg["dependencies"]["local"], "file:local");
    let lock = read(root, "package-lock.json");
    assert_eq!(lock["packages"]["node_modules/tool"]["name"], "actual");
    assert_eq!(lock["packages"]["node_modules/tool"]["version"], "1.2.3");
    assert_eq!(lock["packages"]["node_modules/local"]["link"], true);
}

// npm/cli 7acc3775 workspaces/config/test/index.js "exclusive options
// conflict". Even false values participate before ci cleans node_modules.
#[test]
fn ci_rejects_conflicting_save_types_before_cleanup() {
    let both = "save-peer=false\nsave-dev=true\n";
    for (config, flags, first, second) in [
        ("save-peer=false\n", &["-D"][..], "save-dev", "save-peer"),
        (both, &[], "save-peer", "save-dev"),
    ] {
        let tmp = fixture();
        let root = tmp.path();
        fs::write(root.join(".npmrc"), config).unwrap();
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["ci", "--offline", "--ignore-scripts"])
            .args(flags)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let msg = format!("--{second} cannot be provided when using --{first}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(&msg), "{out:?}");
        let marker = root.join("node_modules/test-file");
        let marker = fs::read_to_string(marker).unwrap();
        assert_eq!(marker, "should not be removed");
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    }
}

#[test]
fn mutually_exclusive_save_flags_fail_before_editing() {
    let tmp = fixture();
    let root = tmp.path();
    let pkg = fs::read(root.join("package.json")).unwrap();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let flags = [
        ("-D", "save-dev"),
        ("-P", "save-prod"),
        ("--save-peer", "save-peer"),
        ("--save-optional=false", "save-optional"),
    ];
    for (first, a) in flags {
        for (second, b) in flags {
            if a == b {
                continue;
            }
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args([
                    "install",
                    "abbrev",
                    "--offline",
                    "--ignore-scripts",
                    first,
                    second,
                ])
                .output()
                .unwrap();
            assert!(!out.status.success());
            assert!(
                String::from_utf8_lossy(&out.stderr)
                    .contains(&format!("--{b} cannot be provided when using --{a}")),
                "{out:?}"
            );
            assert_eq!(fs::read(root.join("package.json")).unwrap(), pkg);
            assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
        }
    }
}

#[test]
fn coexisting_dev_optional_and_peer_save_types() {
    for (old, flags, expected, copy) in [
        (
            "devDependencies",
            vec!["-O"],
            json!({"devDependencies":{"abbrev":"^1.0.0"},"optionalDependencies":{"abbrev":"^1.1.1"}}),
            Some("*"),
        ),
        (
            "optionalDependencies",
            vec!["-D", "--save-dev"],
            json!({"optionalDependencies":{"abbrev":"^1.0.0"},"devDependencies":{"abbrev":"^1.1.1"}}),
            None,
        ),
        (
            "devDependencies",
            vec!["--save-peer"],
            json!({"devDependencies":{"abbrev":"*"},"peerDependencies":{"abbrev":"^1.1.1"}}),
            None,
        ),
        (
            "optionalDependencies",
            vec!["--save-dev", "false"],
            json!({"optionalDependencies":{"abbrev":"^1.1.1"}}),
            Some("^1.1.1"),
        ),
        (
            "dependencies",
            vec!["-D", "--no-save-dev"],
            json!({"dependencies":{"abbrev":"^1.1.1"}}),
            None,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            json!({(old):{"abbrev":"^1.0.0"}}).to_string(),
        )
        .unwrap();
        seed_peer_packument(
            root,
            "abbrev",
            &[cached_package(root, "abbrev", json!({"version":"1.1.1"}))],
        );
        let mut args = vec![
            "install",
            "abbrev",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ];
        args.extend(flags);
        invoke(root, &args);
        assert_eq!(read(root, "package.json"), expected);
        let mut metadata = expected.clone();
        if let Some(copy) = copy {
            metadata["dependencies"]["abbrev"] = copy.into();
        }
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"][""], metadata);
        let installed = &lock["packages"]["node_modules/abbrev"];
        assert_eq!(
            installed["dev"] == true,
            expected.get("devDependencies").is_some()
        );
        assert_eq!(
            installed["optional"] == true,
            expected.get("optionalDependencies").is_some()
                && expected.get("devDependencies").is_none()
        );
        invoke(root, &["ci", "--no-audit"]);
        assert_eq!(read(root, "package-lock.json"), lock);
    }
}

#[test]
fn save_bundle_marks_hoisted_dependencies_and_uninstall_clears_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"leaf":"1"}}"#,
    )
    .unwrap();
    for (name, manifest) in [
        (
            "parent",
            json!({"version":"1.0.0","dependencies":{"leaf":"1"}}),
        ),
        ("leaf", json!({"version":"1.0.0"})),
    ] {
        seed_peer_packument(root, name, &[cached_package(root, name, manifest)]);
    }
    let registry = "--registry=https://registry.npmjs.org/";
    invoke(root, &["install", "-B", "parent", "--no-audit", registry]);
    assert_eq!(
        read(root, "package.json")["bundleDependencies"],
        json!(["parent"])
    );
    let lock = read(root, "package-lock.json");
    assert_eq!(
        lock["packages"][""]["bundleDependencies"],
        json!(["parent"])
    );
    for location in ["node_modules/parent", "node_modules/leaf"] {
        assert_eq!(lock["packages"][location]["inBundle"], true);
        assert!(lock["packages"][location]["integrity"].is_string());
        assert!(root.join(location).join("package.json").is_file());
    }
    invoke(root, &["ci", "--no-audit", registry]);
    assert_eq!(read(root, "package-lock.json"), lock);
    assert!(root.join("node_modules/leaf/package.json").is_file());
    invoke(root, &["uninstall", "parent", "--no-audit", registry]);
    let lock = read(root, "package-lock.json");
    assert!(
        lock["packages"]["node_modules/leaf"]
            .get("inBundle")
            .is_none()
    );
    assert!(root.join("node_modules/leaf/package.json").is_file());
    assert!(
        read(root, "package.json")
            .get("bundleDependencies")
            .is_none()
    );
    assert!(!root.join("node_modules/parent").exists());
}

#[test]
fn save_bundle_sorts_deduplicates_and_skips_peer_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for name in ["foo", "bar", "peer"] {
        seed_peer_packument(
            root,
            name,
            &[cached_package(root, name, json!({"version":"1.0.0"}))],
        );
    }
    let registry = "--registry=https://registry.npmjs.org/";
    invoke(
        root,
        &[
            "install",
            "--save-bundle",
            "-D",
            "foo",
            "bar",
            "foo",
            "--no-audit",
            registry,
        ],
    );
    invoke(
        root,
        &[
            "install",
            "--save-bundle",
            "--save-peer",
            "peer",
            "--no-audit",
            registry,
        ],
    );
    assert_eq!(
        read(root, "package.json")["bundleDependencies"],
        json!(["bar", "foo"])
    );
    let lock = read(root, "package-lock.json");
    for location in ["node_modules/foo", "node_modules/bar"] {
        assert_eq!(lock["packages"][location]["inBundle"], true);
        assert_eq!(lock["packages"][location]["dev"], true);
    }
    assert!(
        lock["packages"]["node_modules/peer"]
            .get("inBundle")
            .is_none()
    );
    assert_eq!(lock["packages"]["node_modules/peer"]["peer"], true);
}

// Port of npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
// The local cache substitutes for the upstream pacote.extract spy. With
// allow-remote=none, only an effective registry URL may use these bytes.
fn partial_bundle_fixture(url: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","version":"1.0.0","dependencies":{"remote-bundle":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let child = root.join("tarballs/remote-bundle-1.0.0/node_modules/bundled");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"bundled","version":"1.0.0"}"#,
    )
    .unwrap();
    let mut entry = cached_package(
        root,
        "remote-bundle",
        json!({"version":"1.0.0","dependencies":{"bundled":"1.0.0"},"bundleDependencies":["bundled"]}),
    );
    entry["resolved"] = url.into();
    fs::write(root.join("package-lock.json"),json!({"name":"root","version":"1.0.0","requires":true,"lockfileVersion":3,"packages":{"":pkg,"node_modules/remote-bundle":entry}}).to_string()).unwrap();
    tmp
}

fn replay_partial_bundle(root: &Path, registry: &str, replace: &str) {
    let args = ["--no-audit", "--allow-remote=none", registry, replace];
    let mut install = vec!["install"];
    install.extend(args);
    invoke(root, &install);
    let child = "node_modules/remote-bundle/node_modules/bundled";
    assert_eq!(
        read(root, "package-lock.json")["packages"][child],
        json!({"version":"1.0.0","inBundle":true})
    );
    let mut ci = vec!["ci"];
    ci.extend(args);
    invoke(root, &ci);
    assert!(root.join(child).join("package.json").is_file());
}

#[test]
fn complete_build_allows_registry_tarballs() {
    let tmp = partial_bundle_fixture(
        "https://registry.npmjs.org/remote-bundle/-/remote-bundle-1.0.0.tgz",
    );
    replay_partial_bundle(
        tmp.path(),
        "--registry=https://registry.npmjs.org/",
        "--replace-registry-host=never",
    );
}

#[test]
fn complete_build_uses_rewritten_registry_url() {
    let tmp = partial_bundle_fixture(
        "https://registry.npmjs.org/npm/b/remote-bundle/-/remote-bundle-1.0.0.tgz",
    );
    replay_partial_bundle(
        tmp.path(),
        "--registry=https://mirror.example.com/npm/a/",
        "--replace-registry-host=https://registry.npmjs.org/npm/b",
    );
}

#[test]
fn complete_build_does_not_exempt_remote_tarballs() {
    let tmp = partial_bundle_fixture("https://remote.example.com/remote-bundle-1.0.0.tgz");
    let before = fs::read(tmp.path().join("package-lock.json")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args([
            "install",
            "--ignore-scripts",
            "--no-audit",
            "--offline",
            "--registry=https://registry.npmjs.org/",
            "--replace-registry-host=never",
            "--allow-remote=none",
            "--cache=cache",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EALLOWREMOTE"),
        "{out:?}"
    );
    assert_eq!(
        before,
        fs::read(tmp.path().join("package-lock.json")).unwrap()
    );
}

#[test]
fn platform_options_apply_to_install_and_ci_without_rewriting_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","optionalDependencies":{"target":"1"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let target = cached_package(
        root,
        "target",
        json!({"version":"1.0.0","cpu":["target-cpu"],"os":["target-os"],"libc":["target-libc"]}),
    );
    seed_peer_packument(root, "target", &[target]);
    let registry = "--registry=https://registry.npmjs.org/";
    invoke(
        root,
        &[
            "install",
            "--os",
            "target-os",
            "--cpu",
            "target-cpu",
            "--libc",
            "target-libc",
            "--no-audit",
            registry,
        ],
    );
    let installed = root.join("node_modules/target/package.json");
    assert!(installed.is_file());
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    // npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js:
    // os, cpu and libc bind independently of their position before an alias.
    for (command, cpu, selected) in [("ci", "other", false), ("i", "target-cpu", true)] {
        invoke(
            root,
            &[
                "--os",
                "target-os",
                "--cpu",
                cpu,
                "--libc",
                "target-libc",
                command,
                "--no-audit",
                registry,
            ],
        );
        assert_eq!(installed.is_file(), selected, "{command} {cpu}");
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    }
    for (cmd, libc, expected) in [
        ("ci", "--libc=other", false),
        ("ci", "--libc=target-libc", true),
        ("install", "--libc=other", false),
        ("install", "--libc=target-libc", true),
    ] {
        invoke(
            root,
            &[
                cmd,
                "--os=target-os",
                "--cpu=target-cpu",
                libc,
                "--no-audit",
                registry,
            ],
        );
        assert_eq!(installed.is_file(), expected, "{cmd} {libc}");
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    }
}

// npm/cli Arborist dedupe-tests, with two cached candidates for the same
// dependency. ci should respect the lock even if the preference changes.
#[test]
fn install_prefers_shared_version_only_when_requested() {
    for (args, shared) in [
        (vec!["--prefer-dedupe"], true),
        (vec!["--no-prefer-dedupe"], false),
        (
            vec!["--prefer-dedupe=true", "--install-strategy=nested"],
            false,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            json!({"name":"test-dedupe","version":"1.0.0","dependencies":{"a":"1.0.1","b":"1||2"}})
                .to_string(),
        )
        .unwrap();
        let a = cached_package(
            root,
            "a",
            json!({"version":"1.0.1","dependencies":{"b":"1"}}),
        );
        seed_peer_packument(root, "a", &[a]);
        let low = cached_package(root, "b", json!({"version":"1.0.0"}));
        let high = cached_package(root, "b", json!({"version":"2.0.0"}));
        seed_peer_packument(root, "b", &[low, high]);
        let mut flags = vec![
            "install",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ];
        flags.extend(args);
        invoke(root, &flags);
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        let installed = || {
            assert_eq!(
                read(root, "node_modules/b/package.json")["version"],
                if shared { "1.0.0" } else { "2.0.0" }
            );
            assert_eq!(
                root.join("node_modules/a/node_modules/b/package.json")
                    .is_file(),
                !shared
            );
        };
        installed();
        invoke(
            root,
            &[
                "ci",
                "--no-audit",
                "--registry=https://registry.npmjs.org/",
                if shared {
                    "--no-prefer-dedupe"
                } else {
                    "--prefer-dedupe"
                },
            ],
        );
        installed();
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    }
}

// npm/cli test/lib/commands/install.js:778. Use shell built-ins so the
// recording hooks require no binaries, registry or network access.
#[test]
fn linked_strict_root_lifecycle() {
    for explicit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let project = json!({
            "name":"project","version":"1.0.0",
            "scripts":{
                "preinstall":"echo preinstall >> events",
                "install":"echo install >> events",
                "postinstall":"echo postinstall >> events"
            }
        });
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        fs::create_dir(root.join("dep")).unwrap();
        fs::write(
            root.join("dep/package.json"),
            r#"{"name":"dep","version":"1.0.0"}"#,
        )
        .unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .args([
                "install",
                "--strict-allow-scripts",
                "--install-strategy=linked",
                "--offline",
                "--no-audit",
                "--no-fund",
            ]);
        if explicit {
            cmd.arg("./dep");
        }
        let result = cmd.output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let events = root.join("events");
        if explicit {
            assert!(!events.exists());
        } else {
            let rows = fs::read_to_string(events).unwrap();
            assert_eq!(
                rows.lines().map(str::trim).collect::<Vec<_>>(),
                ["preinstall", "install", "postinstall"]
            );
        }
    }
}

// workspaces/arborist/test/arborist/build-ideal-tree.js:606. Resolve a
// partial bundle with cached bytes, so rejecting a URL tests the policy
// before a cache hit rather than relying on the registry being unreachable.
fn scoped_partial_bundle(name: &str, package: &str, url: &str, replace: &str, allow: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let spec = if name == package {
        "1.0.0"
    } else {
        "npm:@private/pkg@1"
    };
    let pkg = json!({"name":"root","version":"1.0.0","dependencies":{(name):spec}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let child = root.join(format!("tarballs/{package}-1.0.0/node_modules/bundled"));
    fs::create_dir_all(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"bundled","version":"1.0.0"}"#,
    )
    .unwrap();
    let mut entry = cached_package(
        root,
        package,
        json!({"version":"1.0.0","dependencies":{"bundled":"1.0.0"},"bundleDependencies":["bundled"]}),
    );
    entry["resolved"] = url.into();
    entry["name"] = package.into();
    let loc = format!("node_modules/{name}");
    let lock = json!({
        "name":"root","version":"1.0.0","requires":true,"lockfileVersion":3,
        "packages":{"":pkg,(loc.clone()):entry}
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let default = if name == "pkg" {
        "https://mirror.example.com/npm/"
    } else {
        "https://default.example.com/"
    };
    let registry = match package {
        "@scope/pkg" => "https://scope.example.com:8443/",
        "@private/pkg" => "https://private.example.com/",
        _ => default,
    };
    assert_eq!(
        modpkg_pacote::remote::registry_resolved(url, registry, replace).as_deref(),
        Some(url)
    );
    fs::write(
        root.join(".npmrc"),
        format!(
            "registry={default}\n@private:registry=https://private.example.com/\n\
             @scope:registry=https://scope.example.com:8443/\n\
             replace-registry-host={replace}\n"
        ),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--ignore-scripts",
            "--no-audit",
            "--offline",
            "--cache=cache",
        ])
        .arg(format!("--allow-remote={allow}"))
        .output()
        .unwrap();
    if url.starts_with("https://default.example.com/") {
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("EALLOWREMOTE"),
            "{out:?}"
        );
        assert_eq!(read(root, "package-lock.json"), lock);
        assert!(!root.join(loc).exists());
    } else {
        assert!(out.status.success(), "{out:?}");
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"][&loc]["resolved"], url);
        let bundled = format!("{loc}/node_modules/bundled");
        assert_eq!(lock["packages"][&bundled]["inBundle"], true);
        assert_eq!(
            read(root, &format!("{bundled}/package.json"))["name"],
            "bundled"
        );
    }
}

#[test]
fn scoped_bundle_host() {
    scoped_partial_bundle(
        "@scope/pkg",
        "@scope/pkg",
        "https://scope.example.com:8443/pkg-1.0.0.tgz",
        "scope.example.com:8443",
        "none",
    );
}

#[test]
fn scoped_alias_bundle_allowed() {
    scoped_partial_bundle(
        "alias",
        "@private/pkg",
        "https://private.example.com/pkg-1.0.0.tgz",
        "never",
        "none",
    );
}

#[test]
fn scoped_alias_bundle_denied() {
    scoped_partial_bundle(
        "alias",
        "@private/pkg",
        "https://default.example.com/pkg-1.0.0.tgz",
        "never",
        "none",
    );
}

#[test]
fn bundle_registry_replacement_matches_port() {
    scoped_partial_bundle(
        "pkg",
        "pkg",
        "https://old.example.com:9443/npm/pkg-1.0.0.tgz",
        "https://old.example.com:8443/npm",
        "all",
    );
}

// As in npm's pacote.extract spy, the callback supplies the nested files
// without contacting Git or invoking lifecycle scripts. The file request
// stays relative to the isolated project, with its own content pin.
fn direct_partial_bundle(url: &str, pinned: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({
        "name":"root","version":"1.0.0","dependencies":{"local-bundle":url}
    });
    let mut entry = json!({
        "name":"local-bundle","version":"1.0.0","resolved":url,
        "dependencies":{"bundled":"1.0.0"},"bundleDependencies":["bundled"]
    });
    if url.starts_with("file:") {
        let bytes = b"mock archive";
        fs::write(root.join("local-bundle.tgz"), bytes).unwrap();
        if pinned {
            entry["integrity"] = modpkg_ssri::from_data(bytes, "sha512")
                .unwrap()
                .to_string()
                .into();
        }
    }
    let lock = json!({
        "name":"root","version":"1.0.0","requires":true,"lockfileVersion":3,
        "packages":{"":manifest,"node_modules/local-bundle":entry}
    });
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = modpkg_arborist::Arborist::new(root);
    let locked = arb.load_virtual().unwrap();
    let mut extracted = 0;
    let result = arb.build_ideal_tree_with_bundles(
        manifest,
        Some(&locked),
        &[],
        |_| Err(modpkg_arborist::Error::new("ENOTCACHED", "no registry")),
        |node, dest| {
            extracted += 1;
            assert_eq!(node.package["resolved"], url);
            assert!(node.registry_names.is_empty());
            let resolved = modpkg_pacote::remote::registry_resolved(
                node.package["resolved"].as_str().unwrap(),
                "https://mirror.example.com/npm/",
                "always",
            );
            assert_eq!(resolved.as_deref(), Some(url));
            let child = dest.join("node_modules/bundled");
            fs::create_dir_all(&child).unwrap();
            fs::write(dest.join("package.json"), entry.to_string()).unwrap();
            fs::write(
                child.join("package.json"),
                r#"{"name":"bundled","version":"1.0.0"}"#,
            )
            .unwrap();
            Ok(())
        },
    );
    if pinned {
        let tree = result.unwrap();
        assert_eq!(extracted, 1);
        let child = tree
            .inventory
            .get("node_modules/local-bundle/node_modules/bundled")
            .unwrap();
        assert_eq!(child.package["inBundle"], true);
    } else {
        assert_eq!(extracted, 0);
        assert!(result.is_err());
    }
}

#[test]
fn local_bundle_not_rewritten() {
    direct_partial_bundle("file:local-bundle.tgz", true);
}

#[test]
fn git_bundle_not_rewritten() {
    direct_partial_bundle(
        "git+https://git.example.com/local-bundle.git#0123456789012345678901234567890123456789",
        true,
    );
}

#[test]
fn partial_bundle_requires_a_pin() {
    direct_partial_bundle("file:local-bundle.tgz", false);
    direct_partial_bundle("git+https://git.example.com/local-bundle.git#main", false);
}

// npm/cli test/lib/commands/install.js:717. The registry may omit a
// gypfile opt-out present in the archive. Record only the synthetic build.
fn native_approval(strategy: &str, approved: bool, registry_opt_out: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut project = json!({"name":"project","version":"1.0.0"});
    if approved {
        project["allowScripts"] = json!({"native-addon":true});
    }
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let package = root.join("tarballs/native-addon-1.0.0");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("binding.gyp"), "{}").unwrap();
    let mut meta = cached_package(
        root,
        "native-addon",
        json!({"version":"1.0.0","gypfile":false}),
    );
    if !registry_opt_out {
        meta.as_object_mut().unwrap().shift_remove("gypfile");
    }
    seed_peer_packument(root, "native-addon", &[meta]);

    let path = node_gyp_probe_path(root);
    let events = root.join("events");
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--offline",
            "--strict-allow-scripts",
            "--no-audit",
            "--registry=https://registry.npmjs.org/",
        ])
        .arg(format!("--install-strategy={strategy}"))
        .arg("native-addon")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PATH", path)
        .env("MOD_GYP_LOG", &events)
        .output()
        .unwrap();
    if !approved {
        assert!(!out.status.success(), "{out:?}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("ESTRICTALLOWSCRIPTS")
                && error.contains("native-addon@1.0.0 (install: node-gyp rebuild)"),
            "{error}"
        );
        assert!(!events.exists());
        assert_eq!(read(root, "package.json"), project);
        assert!(!root.join("package-lock.json").exists());
        let installed = root.join("node_modules/native-addon");
        assert!(installed.symlink_metadata().is_err());
        return;
    }
    assert!(out.status.success(), "{out:?}");
    let pkg = read(root, "node_modules/native-addon/package.json");
    assert_eq!(pkg["gypfile"], false);
    if registry_opt_out {
        assert!(!events.exists());
    } else {
        let log = fs::read_to_string(events).unwrap();
        let runs = log.lines().collect::<Vec<_>>();
        assert_eq!(runs, ["install node-gyp rebuild rebuild"]);
    }
}

#[test]
fn strict_native_hoisted_unreviewed() {
    native_approval("hoisted", false, false);
}

#[test]
fn strict_native_hoisted_approved() {
    native_approval("hoisted", true, false);
}

#[test]
fn strict_native_linked_unreviewed() {
    native_approval("linked", false, false);
}

#[test]
fn strict_native_linked_approved() {
    native_approval("linked", true, false);
}

#[test]
fn explicit_registry_native_opt_out() {
    native_approval("hoisted", true, true);
}

// npm/cli workspaces/arborist/test/arborist/reify.js:2741.
#[test]
fn collide_case_variant_dep_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"dependencies":{"ABBREV":"file:target","abbrev":"1"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let original = json!({"name":"ABBREV","version":"1.0.0"});
    let target = root.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("package.json"), original.to_string()).unwrap();
    let sentinel = "do not delete me please";
    fs::write(target.join("file"), sentinel).unwrap();
    let meta = cached_package(root, "abbrev", json!({"version":"1.1.1"}));
    seed_peer_packument(root, "abbrev", &[meta]);
    let modules = root.join("node_modules");
    fs::create_dir_all(&modules).unwrap();
    let link = modules.join("ABBREV");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../target", &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&target, &link).unwrap();
    let arb = modpkg_arborist::Arborist::new(root);
    for (args, spec) in [
        (&["install"][..], "1"),
        (&["install", "abbrev@latest"][..], "^1.1.1"),
    ] {
        invoke(root, args);
        let path = modules.join("abbrev");
        assert!(path.symlink_metadata().unwrap().is_dir());
        assert!(!link.is_symlink());
        let names: Vec<_> = fs::read_dir(&modules)
            .unwrap()
            .map(|item| item.unwrap().file_name())
            .filter(|name| name.to_string_lossy().eq_ignore_ascii_case("abbrev"))
            .collect();
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].to_str(), Some("abbrev"));
        assert_eq!(fs::read_to_string(target.join("file")).unwrap(), sentinel);
        assert_eq!(read(root, "target/package.json"), original);
        let installed = read(root, "node_modules/abbrev/package.json");
        assert_eq!(installed["name"], "abbrev");
        assert_eq!(installed["version"], "1.1.1");
        let tree = arb.load_actual().unwrap();
        let owner = tree.root().unwrap();
        assert_eq!(owner.edges_out.len(), 1);
        let edge = &owner.edges_out["abbrev"];
        assert_eq!(edge.spec, spec);
        assert_eq!(edge.to.as_deref(), Some("node_modules/abbrev"));
        assert!(tree.edge_valid(edge));
        let dep = tree.inventory.get("node_modules/abbrev").unwrap();
        assert_eq!(dep.edges_in.len(), 1);
        assert_eq!(dep.version(), "1.1.1");
        assert_eq!(
            dep.package["resolved"],
            "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"
        );
    }
}

// npm/cli workspaces/arborist/test/arborist/reify.js:2789
#[cfg(unix)]
#[test]
fn reify_replaces_root_modules_symlink_without_touching_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"dependencies":{"abbrev":""}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let dep = cached_package(root, "abbrev", json!({"version":"1.1.1"}));
    let lock = json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/abbrev":dep}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let target = root.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), "unchanged").unwrap();
    let modules = root.canonicalize().unwrap().join("node_modules");
    std::os::unix::fs::symlink("target", &modules).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ci", "--ignore-scripts", "--offline", "--no-audit"])
        .env("npm_config_cache", root.join("cache"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warning = format!("reify Removing non-directory {}", modules.display());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains(&warning), "{stderr}");
    assert!(modules.symlink_metadata().unwrap().is_dir());
    let manifest = read(root, "node_modules/abbrev/package.json");
    assert_eq!(manifest["name"], "abbrev");
    assert_eq!(manifest["version"], "1.1.1");
    let hidden = read(root, "node_modules/.package-lock.json");
    assert_eq!(hidden["packages"]["node_modules/abbrev"], dep);
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(target.join("keep")).unwrap(),
        "unchanged"
    );
}

#[test]
fn missing_lock_usage_precedes_cleaning_or_running_owner_scripts() {
    let tmp = fixture();
    let root = tmp.path();
    fs::remove_file(root.join("package-lock.json")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","scripts":{"preinstall":"echo pre > ran","test":"echo test > ran"}}"#,
    )
    .unwrap();
    for action in ["ci", "ic", "cit", "clean-install-test"] {
        for args in [&[][..], &["--prefix", "absent"][..]] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args([action, "--offline", "--json", "--silent"])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{action} {args:?} {out:?}");
            assert!(out.stderr.is_empty());
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], "EUSAGE");
            let summary = report["error"]["summary"].as_str().unwrap();
            assert!(summary.contains("package-lock.json with lockfileVersion >= 1."));
            assert!(summary.contains("\n\nUsage:\nmod ci\n"));
            assert!(summary.ends_with("Run \"mod help ci\" for more info"));
            assert!(!root.join("ran").exists());
            assert!(!root.join("absent").exists());
            assert_eq!(
                fs::read_to_string(root.join("node_modules/test-file")).unwrap(),
                "should not be removed"
            );
        }
    }
}

#[test]
fn local_lock_diagnostics_count_the_link_and_its_target_before_cleaning() {
    let tmp = fixture();
    let root = tmp.path();
    fs::create_dir(root.join("local")).unwrap();
    fs::write(
        root.join("local/package.json"),
        r#"{"name":"local","version":"1.0.0","scripts":{"prepare":"echo unexpected > ran"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"local":"file:local"}}"#,
    )
    .unwrap();
    let lock = root.join("package-lock.json");
    let stale =
        r#"{"name":"app","lockfileVersion":3,"packages":{"":{"name":"app","version":"1.0.0"}}}"#;
    fs::write(&lock, stale).unwrap();
    for (option, count) in [("--no-install-links", 2), ("--install-links", 1)] {
        let error = failure(root, &[option], "Missing: local@1.0.0 from lock file");
        assert_eq!(
            error.matches("Missing: local@1.0.0 from lock file").count(),
            count
        );
        assert!(error.contains("Please update your lock file"));
        assert_eq!(fs::read_to_string(&lock).unwrap(), stale);
        assert!(!root.join("local/ran").exists());
    }
    fs::write(root.join("local/package.json"), r#"{"name":"local"}"#).unwrap();
    for (option, count) in [("--no-install-links", 2), ("--install-links", 1)] {
        let message = "Missing: local@ from lock file";
        let error = failure(root, &[option], message);
        assert_eq!(error.matches(message).count(), count);
        assert_eq!(fs::read_to_string(&lock).unwrap(), stale);
    }
    fs::write(&lock, "{").unwrap();
    failure(root, &[], "package-lock.json with lockfileVersion >= 1");
    assert_eq!(fs::read_to_string(&lock).unwrap(), "{");
}

#[test]
fn stale_lock_without_offline_metadata_reports_the_missing_request() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"@demo/new":"^1.0.0"}}"#,
    )
    .unwrap();
    let before = fs::read(root.join("package-lock.json")).unwrap();
    let error = failure(
        root,
        &["--cache", "empty", "--registry=https://registry.invalid/"],
        "ENOTCACHED",
    );
    assert!(error.contains("request to https://registry.invalid/@demo%2fnew failed: cache mode is 'only-if-cached' but no cached response is available."), "{error}");
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), before);
}

#[test]
fn clean_install_wraps_virtual_lock_loading_failures() {
    let tmp = fixture();
    let lock = tmp.path().join("package-lock.json");
    for invalid in [
        json!({"lockfileVersion":99,"packages":{"":{}}}),
        json!({"lockfileVersion":3,"packages":{"":{},"node_modules/demo":null}}),
        json!({"lockfileVersion":3,"packages":42}),
    ] {
        let content = invalid.to_string();
        fs::write(&lock, &content).unwrap();
        let stderr = failure(
            tmp.path(),
            &[],
            "package-lock.json with lockfileVersion >= 1",
        );
        assert!(stderr.contains("code EUSAGE"), "{stderr}");
        assert_eq!(fs::read_to_string(&lock).unwrap(), content);
    }
}

#[test]
fn absent_owner_manifest_still_checks_the_lock_before_cleanup() {
    let tmp = fixture();
    let root = tmp.path();
    fs::remove_file(root.join("package.json")).unwrap();
    let lock = root.join("package-lock.json");
    let folder = root.file_name().unwrap().to_str().unwrap();
    failure(
        root,
        &[],
        &format!("Invalid: lock file's {folder}@1.0.0 does not satisfy {folder}@"),
    );
    fs::rename(&lock, root.join("npm-shrinkwrap.json")).unwrap();
    failure(root, &[], "package-lock.json with lockfileVersion >= 1");
    fs::write(&lock, "{").unwrap();
    failure(root, &[], "package-lock.json with lockfileVersion >= 1");
    let content =
        r#"{"lockfileVersion":3,"packages":{"":{"scripts":{"preinstall":"echo fail > ran"}}}}"#;
    fs::write(&lock, content).unwrap();
    failure(root, &[], "Could not read package.json");
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ci", "--offline", "--dry-run", "--ignore-scripts"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!root.join("package.json").exists());
    assert!(!root.join("ran").exists());
    assert_eq!(fs::read_to_string(&lock).unwrap(), content);
    assert_eq!(
        fs::read_to_string(root.join("node_modules/test-file")).unwrap(),
        "should not be removed"
    );
}

#[test]
fn lock_only_validates_before_cleanup_without_fetching_packages() {
    let tmp = fixture();
    let root = tmp.path();
    let lock = root.join("package-lock.json");
    let modules = root.join("node_modules");
    let original = fs::read(&lock).unwrap();
    fs::write(&lock, "{").unwrap();
    failure(root, &["--package-lock-only"], "code EUSAGE");
    fs::write(&lock, &original).unwrap();
    fs::write(modules.join(".package-lock.json"), "old").unwrap();
    for flags in [
        &["ci", "--offline", "--package-lock-only", "--dry-run"][..],
        &[
            "ci",
            "--offline",
            "--package-lock-only",
            "--no-package-lock",
        ][..],
    ] {
        let report = invoke(root, flags);
        for key in ["added", "removed", "changed"] {
            assert_eq!(report[key], 0);
        }
        assert!(!modules.join("abbrev").exists());
        assert_eq!(fs::read(&lock).unwrap(), original);
        if flags.contains(&"--dry-run") {
            assert!(modules.join("test-file").is_file());
            assert_eq!(
                fs::read_to_string(modules.join(".package-lock.json")).unwrap(),
                "old"
            );
        }
    }
    assert!(!modules.join("test-file").exists());
    let hidden = read(root, "node_modules/.package-lock.json");
    assert_eq!(
        hidden["packages"]["node_modules/abbrev"]["version"],
        "1.0.0"
    );
    fs::remove_dir_all(&modules).unwrap();
    invoke(root, &["ci", "--offline", "--package-lock-only"]);
    assert!(!modules.exists());
    assert_eq!(fs::read(&lock).unwrap(), original);
}

#[test]
fn ci_json_matches_indented_reify_report_and_entry_key_order() {
    let tmp = fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args([
            "ci",
            "--dry-run",
            "--offline",
            "--ignore-scripts",
            "--json",
            "--no-audit",
            "--no-fund",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["added"], 1);
    let entry = report["add"][0].as_object().unwrap();
    assert_eq!(
        entry.keys().map(String::as_str).collect::<Vec<_>>(),
        ["name", "version", "path"]
    );
    assert_eq!(out.stdout, format!("{report:#}\n").as_bytes());
}

#[test]
fn local_install_orders_workspace_and_directory_additions_by_request_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","workspaces":["packages/*"],
        "dependencies":{"zebra":"file:zebra","alpha":"file:alpha","Zed":"file:Zed","cat":"file:cat"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for name in ["zebra", "alpha", "Zed", "cat", "kilo", "delta"] {
        let local = if matches!(name, "kilo" | "delta") {
            root.join("packages").join(name)
        } else {
            root.join(name)
        };
        fs::create_dir_all(&local).unwrap();
        fs::write(
            local.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    let preview = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--dry-run",
            "--ignore-scripts",
            "--offline",
            "--no-color",
            "--no-fund",
            "--no-audit",
        ])
        .output()
        .unwrap();
    assert!(preview.status.success(), "{preview:?}");
    let output = String::from_utf8(preview.stdout).unwrap();
    assert!(output.starts_with("add Zed 1.0.0\nadd zebra 1.0.0\nadd kilo 1.0.0\nadd delta 1.0.0\nadd cat 1.0.0\nadd alpha 1.0.0\n\nadded 6 packages in "), "{output}");
    for args in [&["install", "--dry-run"][..], &["install"][..]] {
        let report = invoke(root, args);
        let names = report["add"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Zed", "zebra", "kilo", "delta", "cat", "alpha"]);
    }
}

#[test]
fn ci_color_operands_style_only_the_diff_labels() {
    let tmp = fixture();
    for (args, color) in [
        (&["--color", "always", "ci"][..], true),
        (&["ci", "--color=always"][..], true),
        (&["ci", "--color", "true"][..], false),
        (&["ci", "--color=always", "--no-color"][..], false),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(args)
            .args([
                "--dry-run",
                "--offline",
                "--no-audit",
                "--no-fund",
                "--ignore-scripts",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let (add, remove) = if color {
            ("\x1b[32madd\x1b[39m", "\x1b[34mremove\x1b[39m")
        } else {
            ("add", "remove")
        };
        assert!(stdout.starts_with(&format!("{add} abbrev 1.0.0\n{remove} test-file undefined\n\nadded 1 package, and removed 1 package in ")), "{stdout:?}");
    }
}

#[test]
fn install_switches_do_not_become_package_operands_or_override_ignore_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest =
        r#"{"name":"demo","version":"1.0.0","scripts":{"preinstall":"echo failed > ran"}}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    for args in [
        &[
            "--unicode",
            "true",
            "install",
            "--progress",
            "false",
            "--yes",
        ][..],
        &["--yes", "false", "install", "--no-progress", "--no-unicode"][..],
        &["--no", "false", "install", "--no-progress"][..],
        &["install", "-n", "--progress=true", "--unicode=false"][..],
        // npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js:
        // yes is nullable. Its null operand is not a request for a package.
        &["install", "--yes", "null"][..],
        &["install", "-n", "null"][..],
        &["install", "--no-yes=null"][..],
        &["--yes", "null", "install"][..],
        &["-n", "null", "install"][..],
    ] {
        let result = invoke(root, args);
        assert_eq!(result["added"], 0);
        assert_eq!(
            fs::read_to_string(root.join("package.json")).unwrap(),
            manifest
        );
        assert!(!root.join("ran").exists());
    }
}

#[test]
fn audit_threshold_is_a_scalar_install_option() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    for (args, warn) in [
        (&["--audit-level", "moderate", "install"][..], false),
        (
            &["install", "--audit-level=bad", "--audit-level", "low"][..],
            false,
        ),
        (
            &["install", "--audit-level=low", "--audit-level", "bad"][..],
            true,
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args([
                "--dry-run",
                "--no-audit",
                "--no-fund",
                "--ignore-scripts",
                "--offline",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["added"],
            0
        );
        let expected = if warn {
            "mod warn invalid config audit-level=\"bad\" set in command line options\nmod warn invalid config Must be one of: null, info, low, moderate, high, critical, none\n"
        } else {
            ""
        };
        assert_eq!(out.stderr, expected.as_bytes(), "{args:?}");
    }
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn invalid_omit_members_warn_without_losing_valid_siblings() {
    let tmp = fixture();
    let root = tmp.path();
    let pkg = json!({"name":"demo","devDependencies":{"abbrev":"1.0.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"),json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/abbrev":{"version":"1.0.0","dev":true}}}).to_string()).unwrap();
    fs::write(root.join(".npmrc"), "omit[]=dev\n").unwrap();
    for (extra, added) in [(&[][..], 1), (&["--omit=dev"][..], 0)] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([
                "ci",
                "--dry-run",
                "--offline",
                "--ignore-scripts",
                "--no-fund",
                "--no-audit",
                "--json",
                "--omit=prod",
                "--include=invalid",
                "--omit=other",
            ])
            .args(extra)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], added);
        let warnings = String::from_utf8(out.stderr).unwrap();
        assert_eq!(warnings.lines().count(), 6, "{warnings}");
        let order = warnings
            .lines()
            .step_by(2)
            .map(|line| line.split_whitespace().nth(4).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            ["omit=\"prod\"", "omit=\"other\"", "include=\"invalid\""]
        );
    }
}

#[test]
fn numeric_fetch_warnings_use_the_final_value_and_protect_arbitrary_input() {
    let dir = fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args([
            "ci",
            "--offline",
            "--dry-run",
            "--ignore-scripts",
            "--no-fund",
            "--no-audit",
            "--fetch-retries=0",
            "--fetch-retries=bad",
            "--fetch-timeout=private-value",
            "--maxsockets=wrong",
            "--maxsockets=8",
            "--loglevel=warn",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        concat!(
            "mod warn invalid config fetch-retries=\"bad\" set in command line options\n",
            "mod warn invalid config Must be numeric value\n",
            "mod warn invalid config fetch-timeout=(protected) set in command line options\n",
            "mod warn invalid config Must be numeric value\n"
        )
    );
}

#[test]
fn bare_choices_warn_and_keep_the_install_read_only_on_dry_run() {
    let dir = fixture();
    for action in ["install", "ci"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args([
                action,
                "--offline",
                "--dry-run",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--loglevel=warn",
                "--no-save",
                "--omit",
                "--",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            concat!(
                "mod warn invalid config omit=true set in command line options\n",
                "mod warn invalid config Must be one or more of: dev, optional, peer\n"
            )
        );
        assert!(dir.path().join("node_modules/test-file").exists());
    }
}

#[test]
fn bare_owner_string_options_leave_ignore_scripts_in_effect() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"demo","scripts":{"preinstall":"echo ran > marker"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("package-lock.json"),
        r#"{"lockfileVersion":3,"packages":{"":{"name":"demo","hasInstallScript":true}}}"#,
    )
    .unwrap();
    for action in ["ci", "install"] {
        for key in ["--tag", "--scope"] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(dir.path())
                .args([
                    action,
                    "--offline",
                    "--dry-run",
                    "--no-audit",
                    "--no-fund",
                    key,
                    "--ignore-scripts",
                ])
                .output()
                .unwrap();
            assert!(out.status.success(), "{action} {key} {out:?}");
            assert!(!dir.path().join("marker").exists(), "{action} {key}");
        }
    }
}

#[test]
fn named_local_adds_preserve_the_alias_and_real_package_after_ci() {
    for (name, source, flags) in [
        ("alias", "local", &[][..]),
        ("@group/alias", "demo-2.1.0.tgz", &[][..]),
        ("alias", "local", &["--install-links"][..]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::create_dir(root.join("local")).unwrap();
        let package = br#"{"name":"demo","version":"2.1.0"}"#;
        fs::write(root.join("local/package.json"), package).unwrap();
        if source.ends_with(".tgz") {
            invoke(root, &["pack", "./local"]);
        }
        let spec = format!("{name}@file:./{source}");
        let location = format!("node_modules/{name}");
        let read = |path: &str| fs::read(root.join(path)).unwrap();
        for mut action in [vec!["install", &spec], vec!["ci"]] {
            action.extend_from_slice(flags);
            invoke(root, &action);
            let manifest: serde_json::Value =
                serde_json::from_slice(&read("package.json")).unwrap();
            assert_eq!(
                manifest["dependencies"],
                json!({(name): format!("file:{source}")})
            );
            assert_eq!(read(&format!("{location}/package.json")), package);
            assert!(!root.join("node_modules/demo").exists());
            for path in ["package-lock.json", "node_modules/.package-lock.json"] {
                let lock: serde_json::Value = serde_json::from_slice(&read(path)).unwrap();
                let packages = &lock["packages"];
                let entry = &packages[&location];
                let metadata = if source == "local" && flags.is_empty() {
                    assert_eq!(entry, &json!({"resolved":"local","link":true}));
                    &packages["local"]
                } else {
                    entry
                };
                assert_eq!(metadata["name"], "demo");
                assert_eq!(metadata["version"], "2.1.0");
            }
        }
    }
}

#[test]
fn explicit_local_request_names_do_not_rewrite_unnamed_manifests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let local = root.join("local");
    fs::create_dir(&local).unwrap();
    let package = br#"{"version":"2.1.0"}"#;
    fs::write(local.join("package.json"), package).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
    assert!(modpkg_libnpmpack::Package::load(&local).is_err());
    assert!(modpkg_libnpmpack::Package::archive_for_install(&local, None).is_err());
    let bytes = modpkg_libnpmpack::Package::archive_for_install(&local, Some("alias")).unwrap();
    fs::write(root.join("sample.tgz"), bytes).unwrap();
    assert!(modpkg_pacote::file::manifest(root, "file:sample.tgz").is_err());
    for action in [
        &["install", "alias@file:./sample.tgz", "other@file:./local"][..],
        &["ci"][..],
    ] {
        invoke(root, action);
        for name in ["alias", "other"] {
            assert_eq!(
                fs::read(root.join("node_modules").join(name).join("package.json")).unwrap(),
                package
            );
        }
        for path in ["package-lock.json", "node_modules/.package-lock.json"] {
            let lock: serde_json::Value =
                serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap();
            for key in ["local", "node_modules/alias"] {
                assert_eq!(lock["packages"][key]["version"], "2.1.0");
                assert!(lock["packages"][key].get("name").is_none(), "{path} {key}");
            }
        }
    }
}

#[test]
fn native_lifecycle_uses_node_version_only_for_executed_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let run = |command: &str| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("CI", "false")
            .env_remove("MODPKG_LAUNCHER_NODE_VERSION")
            .env_remove("npm_config_user_agent")
            .args([command, "--silent", "--offline", "--no-audit"]);
        cmd
    };
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0"}"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let node = root.join("node");
        fs::write(&node, "#!/bin/sh\ntouch unexpected-probe\nexit 1\n").unwrap();
        fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", root.display(), std::env::var("PATH").unwrap());
        let out = run("install").env("PATH", path).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(!root.join("unexpected-probe").exists());
        fs::remove_file(node).unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","scripts":{"postinstall":"node agent.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("agent.cjs"),
        "console.log(process.env.npm_config_user_agent.includes(' node/'+process.version+' '))",
    )
    .unwrap();
    for command in ["install", "ci"] {
        let out = run(command).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "true",
            "{out:?}"
        );
    }
}

// npm/cli 7acc3775 lib/commands/ci.js loads the virtual inventory
// before Arborist can warn or fail for incompatible owner engines.
#[test]
fn invalid_package_lock_precedes_both_engine_warnings_and_errors() {
    let tmp = fixture();
    let root = tmp.path();
    let path = root.join("package-lock.json");
    let lock = fs::read(&path).unwrap();
    fs::write(root.join("npm-shrinkwrap.json"), &lock).unwrap();
    let bytes = fs::read(root.join("package.json")).unwrap();
    let mut app: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    app["engines"] = json!({"node":"0.0.1"});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(&path, "{").unwrap();
    for args in [&[][..], &["--engine-strict"]] {
        let stderr = failure(root, args, "package-lock.json with lockfileVersion >= 1");
        assert!(stderr.contains("EUSAGE"), "{stderr}");
        assert!(!stderr.contains("EBADENGINE"), "{stderr}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    }
    fs::write(path, lock).unwrap();
    failure(root, &["--engine-strict"], "EBADENGINE");
}

// npm/cli 7acc3775 workspaces/arborist/lib/shrinkwrap.js #filenameSet
// no longer considers npm-shrinkwrap.json when loading the project lock.
#[test]
fn ci_ignores_a_corrupt_shrinkwrap_with_a_valid_package_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"demo"}}}"#;
    fs::write(root.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    fs::write(root.join("package-lock.json"), lock).unwrap();
    fs::write(root.join("npm-shrinkwrap.json"), "{").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ci", "--offline", "--ignore-scripts", "--no-audit"])
        .env("HOME", root)
        .env("USERPROFILE", root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    for (file, expected) in [("package-lock.json", lock), ("npm-shrinkwrap.json", "{")] {
        assert_eq!(fs::read_to_string(root.join(file)).unwrap(), expected);
    }
}

// npm/cli 7acc3775 lib/commands/ci.js hashes the selected extension even
// under --ignore-scripts, without importing project code.
#[test]
fn ci_checks_the_project_extension_without_importing_it() {
    let tmp = fixture();
    let root = tmp.path();
    let script = "require('fs').writeFileSync('ran', '')";
    fs::create_dir(root.join("tools")).unwrap();
    fs::write(root.join("tools/custom.cjs"), script).unwrap();
    fs::write(root.join(".npmrc"), "extension-file=tools/custom.cjs\n").unwrap();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    failure(root, &[], "Missing: .npm-extension state from lock file");
    fs::remove_file(root.join("tools/custom.cjs")).unwrap();
    failure(root, &[], "was not found");
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(!root.join("ran").exists());
}

// npm/cli 7acc3775 workspaces/config/test/extension-file.js accepts
// an explicit path from the CLI. CI.exec validates its hash without import.
#[test]
fn ci_uses_the_requested_extension_before_default_discovery() {
    let tmp = fixture();
    let root = tmp.path();
    let script = "require('fs').writeFileSync('ran', '')";
    fs::write(root.join("custom.cjs"), script).unwrap();
    for name in [".npm-extension.mjs", ".npm-extension.cjs"] {
        fs::write(root.join(name), script).unwrap();
    }
    fs::write(root.join(".npmrc"), "extension-file=missing.cjs\n").unwrap();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for args in [
        &["--extension-file", "custom.cjs", "ci"][..],
        &["ci", "--extension-file=custom.cjs"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root.join("home"))
            .env("USERPROFILE", root.join("home"))
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let message = "Missing: .npm-extension state from lock file";
        assert!(err.contains(message), "{args:?} {err}");
    }
    for flag in ["--no-extension-file", "--extension-file=false"] {
        failure(root, &[flag], "keep only one");
    }
    let marker = root.join("node_modules/test-file");
    assert_eq!(fs::read_to_string(marker).unwrap(), "should not be removed");
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(!root.join("ran").exists());
}

// npm/cli 7acc3775 CI.exec resolves --extension-file from the invocation
// directory. Only the selected project may supply the extension source.
#[test]
fn ci_binds_extension_paths_before_prefix_and_rejects_external_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let caller = tmp.path();
    let root = caller.join("app");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    let marker = root.join("node_modules/marker");
    fs::write(&marker, "original").unwrap();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"app"}}}"#;
    fs::write(root.join("package-lock.json"), lock).unwrap();
    let script = "require('fs').writeFileSync('ran', '')";
    fs::write(caller.join("example.cjs"), script).unwrap();
    fs::write(root.join("example.cjs"), script).unwrap();
    let missing = "Missing: .npm-extension state from lock file";
    let outside = "must resolve inside the project root";
    for (file, expected) in [("app/example.cjs", missing), ("example.cjs", outside)] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(caller)
            .env("HOME", caller)
            .env("USERPROFILE", caller)
            .args(["ci", "--prefix", "app", "--extension-file", file])
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{file}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "{file}: {err}");
        assert_eq!(fs::read_to_string(&marker).unwrap(), "original");
        let saved = fs::read_to_string(root.join("package-lock.json")).unwrap();
        assert_eq!(saved, lock);
        assert!(!root.join("ran").exists());
        assert!(!caller.join("ran").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/ci.js "fails when both .npm-extension
// files are present" and "fails when packageExtensions are out of sync".
#[test]
fn ci_reports_extension_errors_together_only_after_loading_the_lock() {
    let tmp = fixture();
    let root = tmp.path();
    let pkg = r#"{"dependencies":{"abbrev":"1.0.0"},"packageExtensions":{}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    for file in [".npm-extension.mjs", ".npm-extension.cjs"] {
        fs::write(root.join(file), "throw Error('must not run')").unwrap();
    }
    let err = failure(root, &[], "package.json and package-lock.json are in sync");
    let first = err.find("Missing: packageExtensions state").unwrap();
    let second = err.find("Invalid: found both .npm-extension").unwrap();
    assert!(first < second, "{err}");
    let lock = root.join("package-lock.json");
    fs::write(&lock, "{").unwrap();
    for absent in [false, true] {
        if absent {
            fs::remove_file(&lock).unwrap();
        }
        let err = failure(root, &[], "package-lock.json with lockfileVersion >= 1");
        assert!(!err.contains("keep only one"), "{err}");
        assert!(!err.contains("Missing: packageExtensions"), "{err}");
    }
}

// npm/cli 7acc3775 test/lib/commands/ci.js "lifecycle scripts" and
// workspaces/config/lib/set-envs.js export the caller's display settings.
#[test]
fn owner_hooks_receive_display_switches_without_new_package_operands() {
    let script = r#"const e = process.env
require('fs').writeFileSync(e.npm_lifecycle_event + '.json', JSON.stringify([
  e.npm_config_all, e.npm_config_parseable, e.npm_config_long
]))"#;
    for command in ["ci", "install"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"app","scripts":{
            "preinstall":"node display.cjs","postinstall":"node display.cjs"
        }});
        let lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        fs::write(root.join("display.cjs"), script).unwrap();
        let long = [command, "--all", "true", "--parseable=true", "--long"];
        let reset = [command, "-a", "false", "-p", "false", "-l", "false"];
        for (args, expected) in [
            (&["-a", command, "-p", "-l"][..], "true"),
            (&long, "true"),
            (&reset, ""),
        ] {
            if expected.is_empty() {
                fs::write(root.join(".npmrc"), "all=true\nparseable=true\nlong=true\n").unwrap();
            }
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root.join("home"))
                .env("USERPROFILE", root.join("home"))
                .args(args)
                .args(["--offline", "--no-audit", "--no-fund", "--silent"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} {out:?}");
            for name in ["preinstall.json", "postinstall.json"] {
                let path = root.join(name);
                let values = fs::read_to_string(&path).unwrap();
                assert_eq!(values, json!([expected, expected, expected]).to_string());
                fs::remove_file(path).unwrap();
            }
        }
        assert!(!root.join("node_modules/false").exists());
    }
}

// npm/cli 7acc3775 lib/commands/{install,ci}.js runRootScript and
// node_modules/@npmcli/run-script/lib/run-script.js normalize on each event.
#[test]
fn owner_hooks_export_normalized_bins_and_reload_after_a_script() {
    let script = r#"const fs = require('fs')
const e = process.env
const pkg = JSON.parse(fs.readFileSync('package.json'))
const row = [e.npm_package_bin, e.npm_package_bin_app, e.npm_package_bin_next]
fs.writeFileSync(e.npm_lifecycle_event + '.json', JSON.stringify(row))
if (e.npm_lifecycle_event === 'install') {
  pkg.bin = ['./bin/next']
  fs.writeFileSync('package.json', JSON.stringify(pkg))
}"#;
    for command in ["install", "ci"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"app","version":"1.0.0","bin":"./bin/tool.js","scripts":{
            "preinstall":"node hook.cjs","install":"node hook.cjs","postinstall":"node hook.cjs"
        }});
        let lock = json!({"lockfileVersion":3,"packages":{"":{"name":"app","version":"1.0.0"}}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        fs::write(root.join("hook.cjs"), script).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([command, "--offline", "--silent"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let read = |file: &str| -> serde_json::Value {
            serde_json::from_slice(&fs::read(root.join(file)).unwrap()).unwrap()
        };
        let before = json!([null, "bin/tool.js", null]);
        assert_eq!(read("preinstall.json"), before);
        assert_eq!(read("install.json"), before);
        assert_eq!(read("postinstall.json"), json!([null, null, "bin/next"]));
        assert_eq!(read("package.json")["bin"], json!(["./bin/next"]));
    }
}

// install.js invokes runRootScript('preinstall') even on an absent event.
#[test]
fn invalid_owner_bins_fail_before_install_can_publish_a_lock() {
    for scripts in [json!({}), json!({"preinstall":"echo ran > marker"})] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"app","bin":[1],"scripts":scripts}).to_string();
        fs::write(root.join("package.json"), &pkg).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["install", "--offline", "--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["code"], "ERR_INVALID_ARG_TYPE");
        assert!(!root.join("marker").exists());
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
    }
}

// npm/cli@7acc3775 install.js invokes preinstall before constructing
// Arborist. PackageJson.normalize interpolates pkgId even for a missing hook.
#[test]
fn bare_install_checks_owner_id_before_reify_without_a_preinstall_script() {
    for raw in [r#"{"toString":null}"#, r#"[{"toString":false}]"#] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = format!(r#"{{"name":"app","version":{raw}}}"#);
        fs::write(root.join("package.json"), &pkg).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["install", "--offline", "--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = "Cannot convert object to primitive value";
        assert_eq!(body, json!({"error":{"summary":summary,"detail":""}}));
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
    }
}

// npm/cli 7acc3775 ci.js and install.js runRootScript, config set-envs.js.
// Worker counts are bounded independently of the value exported to scripts.
#[test]
fn numeric_socket_and_log_settings_survive_real_reify_and_reach_owner_hooks() {
    for (command, raw, expected) in [
        ("ci", "0x4", "4"),
        ("install", "1e1", "10"),
        ("ci", "2.5", "2.5"),
        ("install", "-1", "-1"),
        ("ci", "+Infinity", "Infinity"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"app","scripts":{"postinstall":"node sockets.cjs"}});
        let lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let script = r#"
            const fs = require('fs')
            fs.writeFileSync('limit', process.env.npm_config_maxsockets)
            fs.writeFileSync('retention', process.env.npm_config_logs_max)
            fs.writeFileSync('timed', process.env.npm_config_timing)
        "#;
        fs::write(root.join("sockets.cjs"), script).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("npm_config_cache", root.join("cache"))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args([command, "--offline", "--no-audit", "--no-fund", "--silent"])
            .arg(format!("--maxsockets={raw}"))
            .args(["--logs-max", "0", "--timing", "true"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{command} {raw}: {out:?}");
        assert_eq!(fs::read_to_string(root.join("limit")).unwrap(), expected);
        assert_eq!(fs::read_to_string(root.join("retention")).unwrap(), "0");
        assert_eq!(fs::read_to_string(root.join("timed")).unwrap(), "true");
    }
}

// npm/cli@7acc3775 install.js filters the prefix before running preinstall.
// run-script.js normalizes the owner even when no preinstall event exists.
#[test]
fn falsy_owner_is_rejected_before_install_reifies_the_project() {
    for spec in [None, Some(".")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        fs::write(&file, "null").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["install", "--offline", "--silent", "--json"])
            .arg("--ignore-scripts=false")
            .args(spec)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = json!({"summary":"Can not normalize without content","detail":""});
        assert_eq!(body["error"], error);
        assert_eq!(fs::read_to_string(file).unwrap(), "null");
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli@7acc3775 install.js and ci.js carry String options into
// postinstall via @npmcli/config's set-envs.js without adding requests.
#[test]
fn installation_hooks_receive_pack_destination_without_installing_the_operand() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app", "version":"1.0.0",
        "scripts":{"postinstall":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let probe = "console.log(process.env.npm_config_pack_destination)";
    fs::write(root.join("probe.cjs"), probe).unwrap();
    for (args, expected) in [
        (vec!["--pack-destination", "dist", "install"], "dist"),
        (vec!["ci", "--pack-destination=archive"], "archive"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--offline", "--silent", "--ignore-scripts=false"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
        assert!(!root.join(expected).exists());
        let current = fs::read(root.join("package.json")).unwrap();
        let current: serde_json::Value = serde_json::from_slice(&current).unwrap();
        assert_eq!(current, pkg);
    }
}

// npm/cli 7acc3775 lib/commands/ci.js invokes getWorkspaces before
// removing node_modules. A dry run only normalizes the owner for hooks.
#[test]
fn ci_checks_owner_bins_after_lock_validation_before_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"app","bin":[1]});
    let lock = json!({"lockfileVersion":3,"packages":{"":{"name":"app"}}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir_all(root.join("node_modules/keep")).unwrap();
    let marker = root.join("node_modules/keep/file");
    fs::write(&marker, "original").unwrap();
    let ci = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["ci", "--offline", "--silent", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap(), "original");
        out
    };
    let code = |args: &[&str]| {
        let out = ci(args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        body["error"]["code"].clone()
    };
    assert_eq!(code(&["--ignore-scripts"]), "EUSAGE");
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for args in [
        &["--ignore-scripts"][..],
        &["--ignore-scripts", "--package-lock-only"],
        &["--dry-run"],
    ] {
        assert_eq!(code(args), "ERR_INVALID_ARG_TYPE");
    }
    let out = ci(&["--dry-run", "--ignore-scripts"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!root.join("node_modules/.package-lock.json").exists());
}

// npm/cli 7acc3775 load-virtual.js falls back to packages[""] when
// normalization fails. ci.js only asks for workspaces before real cleanup.
#[test]
fn ci_checks_the_lock_before_normalizing_an_empty_owner() {
    let tmp = fixture();
    let root = tmp.path();
    let manifest = root.join("package.json");
    let folder = root.file_name().unwrap().to_str().unwrap();
    // load-virtual.js uses the lock's version when syncSteps fails.
    // build-ideal-tree.js #initTree falls back to an empty owner.
    let invalid_id = r#"{"name":"app","version":{"toString":0},"bin":[1]}"#;
    let invalid_bin = r#"{"name":"app","version":"1.0.0","bin":[1]}"#;
    for raw in ["null", invalid_id, invalid_bin] {
        fs::write(&manifest, raw).unwrap();
        failure(
            root,
            &[],
            &format!("Invalid: lock file's {folder}@1.0.0 does not satisfy {folder}@"),
        );
    }
    let lock = root.join("package-lock.json");
    let empty = r#"{"lockfileVersion":3,"packages":{"":{}}}"#;
    fs::write(&lock, empty).unwrap();
    let empty_owner = "Can not normalize without content";
    for (raw, message) in [
        ("null", empty_owner),
        ("false", empty_owner),
        ("0", empty_owner),
        (r#""""#, empty_owner),
        (invalid_id, "Cannot convert object to primitive value"),
        (invalid_bin, "ERR_INVALID_ARG_TYPE"),
    ] {
        fs::write(&manifest, raw).unwrap();
        failure(root, &[], message);
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["ci", "--offline", "--dry-run", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), raw);
        assert_eq!(fs::read_to_string(&lock).unwrap(), empty);
        assert_eq!(
            fs::read_to_string(root.join("node_modules/test-file")).unwrap(),
            "should not be removed"
        );
    }
}

// npm/cli 7acc3775 ci.js catches loadVirtual failures before buildIdealTree
// reads the project again. The latter still reports malformed owner JSON.
#[test]
fn ci_probes_the_lock_before_reporting_manifest_errors() {
    let tmp = fixture();
    let root = tmp.path();
    let lock = root.join("package-lock.json");
    let valid = fs::read(&lock).unwrap();
    fs::write(root.join("package.json"), "{").unwrap();
    fs::remove_file(&lock).unwrap();
    failure(root, &[], "code EUSAGE");
    fs::write(&lock, "{").unwrap();
    failure(root, &[], "code EUSAGE");
    fs::write(&lock, &valid).unwrap();
    failure(root, &[], "code EJSONPARSE");
    assert_eq!(fs::read(&lock).unwrap(), valid);
    let manifest = root.join("package.json");
    assert_eq!(fs::read_to_string(&manifest).unwrap(), "{");
    fs::remove_file(&manifest).unwrap();
    fs::create_dir(&manifest).unwrap();
    failure(root, &[], "code EISDIR");
    fs::remove_file(&lock).unwrap();
    failure(root, &[], "code EUSAGE");
    assert!(manifest.is_dir());
}

// npm/cli 7acc3775 ci.js and install.js pass only path to runRootScript.
// A later event must observe a failed reload after a successful hook.
#[test]
fn owner_hooks_report_the_reloaded_manifest_error_before_postinstall() {
    let script = r#"const fs = require('fs')
const data = process.env.REPLACEMENT
if (data === 'remove') fs.unlinkSync('package.json')
else fs.writeFileSync('package.json', data === 'blank' ? '' : data)
"#;
    for command in ["ci", "install"] {
        for data in ["null", "blank", "remove"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let pkg = json!({"name":"app","scripts":{
                "install":"node rewrite.cjs","postinstall":"echo ran > marker"
            }});
            let lock = json!({"lockfileVersion":3,"packages":{"":{"name":"app"}}});
            fs::write(root.join("package.json"), pkg.to_string()).unwrap();
            fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
            fs::write(root.join("rewrite.cjs"), script).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("REPLACEMENT", data)
                .args([command, "--offline", "--silent", "--json"])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{out:?}");
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let error = &body["error"];
            match data {
                "remove" => {
                    assert_eq!(error["code"], "ENOENT");
                    assert!(!root.join("package.json").exists());
                }
                "blank" => {
                    assert_eq!(error["code"], "EJSONPARSE");
                    assert_eq!(
                        error["summary"],
                        concat!(
                            "Invalid package.json: JSONParseError: Unexpected end of JSON input ",
                            "while parsing empty string"
                        )
                    );
                }
                _ => {
                    assert_eq!(error["summary"], "Can not normalize without content");
                    assert!(error.get("code").is_none());
                }
            }
            assert!(!root.join("marker").exists());
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js loads directory links through
// PackageJson.normalize. normalize.js expands binDir only for falsy bin.
#[test]
fn workspace_bin_directory_fallback_uses_javascript_truthiness() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = json!({"name":"app","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    let bins = [json!(false), json!(""), json!(0), json!({})];
    for (index, bin) in bins.iter().enumerate() {
        let name = format!("tool-{index}");
        let dir = root.join("packages").join(&name);
        fs::create_dir_all(dir.join("tools")).unwrap();
        let pkg = json!({
            "name":name, "version":"1.0.0", "bin":bin, "directories":{"bin":"tools"}
        });
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        fs::write(dir.join("tools").join(name), "#!/usr/bin/env node\n").unwrap();
    }
    invoke(root, &["install"]);
    for lock in ["package-lock.json", "node_modules/.package-lock.json"] {
        let document = read(root, lock);
        let packages = &document["packages"];
        for (index, bin) in bins.iter().enumerate() {
            let name = format!("tool-{index}");
            let location = format!("packages/{name}");
            let target = &packages[&location]["bin"][&name];
            if bin.is_object() {
                assert!(target.is_null(), "{lock} {name}");
            } else {
                assert_eq!(target, &json!(format!("tools/{name}")), "{lock} {name}");
            }
            assert_eq!(read(root, &format!("{location}/package.json"))["bin"], *bin);
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js and @npmcli/package-json/read-package.js
// use UTF-8 text reads for workspace and explicit file: link targets alike.
#[test]
fn local_link_metadata_uses_utf8_substitution_without_rewriting_the_member() {
    for owner in [
        json!({"name":"app","workspaces":["lib"]}),
        json!({"name":"app","dependencies":{"lib":"file:lib"}}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("lib");
        fs::create_dir(&dir).unwrap();
        fs::write(root.join("package.json"), owner.to_string()).unwrap();
        let member = b"{\"name\":\"lib\",\"version\":\"1.0.0\",\"license\":\"X-\xff\"}";
        fs::write(dir.join("package.json"), member).unwrap();
        invoke(root, &["install", "--package-lock-only"]);
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"]["lib"]["license"], "X-\u{fffd}");
        assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "lib");
        assert_eq!(fs::read(dir.join("package.json")).unwrap(), member.as_slice());
    }
}
