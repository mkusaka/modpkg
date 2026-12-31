//! Port of npm/cli test/lib/commands/{install,update,uninstall}.js. All fixtures are disposable.
use serde_json::json;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, args: &[&str], ok: bool) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_cache", root.join("cache"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    out
}

fn cache(root: &Path, url: &str, data: &[u8]) -> String {
    let path = root.join("cache/_cacache");
    let sri = modpkg_ssri::from_data(data, "sha512").unwrap();
    let digest = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
    modpkg_cacache::write(&path, &digest, data).unwrap();
    modpkg_cacache::entry_index::record(&path, url, &digest, data.len()).unwrap();
    digest.to_string()
}

fn manifest(root: &Path, data: serde_json::Value) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("package.json"), data.to_string()).unwrap();
}
fn read(root: &Path, path: &str) -> serde_json::Value {
    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
}
fn removal(with_manifest: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "test-rm-single-lib";
    if with_manifest {
        manifest(
            root,
            json!({"name":name,"version":"1.0.0","dependencies":{"a":"*","b":"*"}}),
        );
    }
    for package in ["a", "b"] {
        manifest(
            &root.join("node_modules").join(package),
            json!({"name":package,"version":"1.0.0"}),
        );
    }
    fs::write(root.join("package-lock.json"),json!({
        "name":name,"version":"1.0.0","lockfileVersion":2,"requires":true,
        "packages":{"":{"name":name,"version":"1.0.0","dependencies":{"a":"*"}},"node_modules/a":{"version":"1.0.0"},"node_modules/b":{"version":"1.0.0"}},
        "dependencies":{"a":{"version":"1.0.0"},"b":{"version":"1.0.0"}}
    }).to_string()).unwrap();
    tmp
}
#[test]
fn remove_single_library() {
    let tmp = removal(true);
    let root = tmp.path();
    run(root, &["uninstall", "b"], true);
    assert!(!root.join("node_modules/b").exists());
    assert!(root.join("node_modules/a/package.json").is_file());
    assert_eq!(read(root, "package.json")["dependencies"], json!({"a":"*"}));
}
#[test]
fn remove_multiple_libraries_without_manifest() {
    let tmp = removal(false);
    let root = tmp.path();
    run(root, &["uninstall", "b"], true);
    for name in ["a", "b"] {
        assert!(!root.join("node_modules").join(name).exists());
    }
    // npm/cli 7acc3775 Arborist saves an empty owner manifest even
    // when the removed package was present only in node_modules.
    assert_eq!(read(root, "package.json"), json!({}));
}
#[test]
fn reject_versioned_edit_args_before_removing_any_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        json!({"name":"test-rm-version-spec","version":"1.0.0","dependencies":{"foo":"*"}}),
    );
    manifest(
        &root.join("node_modules/foo"),
        json!({"name":"foo","version":"1.0.0"}),
    );
    for (cmd, code, hint) in [
        ("uninstall", "ERMARGS", "mod rm foo"),
        ("update", "EUPDATEARGS", "mod update foo"),
    ] {
        for args in [vec![cmd, "foo@1"], vec![cmd, "foo", "foo@latest"]] {
            let out = run(root, &args, false);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains(code) && err.contains(hint), "{err}");
            assert!(root.join("node_modules/foo").is_dir());
            assert_eq!(read(root, "package.json")["dependencies"]["foo"], "*");
        }
    }
}
#[test]
fn local_removal_requires_name() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), &["uninstall"], false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Must provide a package name to remove"),
        "{out:?}"
    );
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js "no args local"
// follows workspaces/config/test/index.js "exclusive options conflict".
#[test]
fn local_uninstall_loads_config_before_reporting_a_missing_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"app"}));
    fs::write(root.join(".npmrc"), "save-peer=false\n").unwrap();
    let out = run(root, &["uninstall", "--save-dev", "--json"], false);
    let conflict = "--save-peer cannot be provided when using --save-dev";
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(conflict), "{err}");
    assert!(!err.contains("Must provide a package name"), "{err}");
    assert!(out.stdout.is_empty(), "{out:?}");

    let out = run(root, &["rm", "--lockfile-version=4", "--json"], false);
    let err = String::from_utf8_lossy(&out.stderr);
    let message = "Must provide a package name to remove";
    let (warnings, _) = err.split_once(message).unwrap();
    assert!(
        warnings.contains("invalid config lockfile-version"),
        "{err}"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report, json!({"error":{"summary":message,"detail":""}}));
    assert_eq!(read(root, "package.json"), json!({"name":"app"}));
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/index.js rejects
// unsupported configured versions before constructing the virtual tree.
#[test]
fn loaded_lockfile_version_errors_preserve_the_tree_and_json_shape() {
    for (command, value, rendered) in [("install", "4", "4"), ("ci", "bad", "NaN")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        manifest(root, json!({"name":"app"}));
        let settings = format!("lockfile-version={value}\n");
        fs::write(root.join(".npmrc"), settings).unwrap();
        let marker = root.join("node_modules/installed");
        fs::create_dir(root.join("node_modules")).unwrap();
        fs::write(&marker, "retained").unwrap();
        let args = [command, "--json", "--ignore-scripts"];
        let out = run(root, &args, false);
        let err = String::from_utf8_lossy(&out.stderr);
        let reason = format!("Invalid lockfileVersion config: {rendered}");
        assert!(err.contains("invalid config lockfile-version"), "{err}");
        assert!(err.contains(&reason), "{err}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report, json!({"error":{"summary":reason,"detail":""}}));
        assert_eq!(fs::read_to_string(marker).unwrap(), "retained");
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 workspaces/config/lib/index.js loadProjectConfig
// skips the project layer in global mode. The global file follows prefix.
#[test]
fn global_edits_use_the_prefix_config_and_skip_project_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let prefix = tmp.path().join("prefix");
    manifest(&project, json!({"name":"app","version":"1.0.0"}));
    fs::create_dir_all(global_modules(&prefix)).unwrap();
    fs::create_dir_all(prefix.join("etc")).unwrap();
    let setting = "package-lock-only=true\n";
    fs::write(project.join(".npmrc"), setting).unwrap();
    for configured in [false, true] {
        if configured {
            fs::write(prefix.join("etc/npmrc"), setting).unwrap();
        }
        for args in [
            &["install", "-g"][..],
            &["up", "--location=global"],
            &["uninstall", "-g", "app"],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(&project)
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .args(args)
                .arg("--prefix")
                .arg(&prefix)
                .args(["--offline", "--dry-run", "--ignore-scripts"])
                .output()
                .unwrap();
            assert_eq!(out.status.success(), !configured, "{args:?} {out:?}");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(stderr.contains("ESHRINKWRAPGLOBAL"), configured, "{stderr}");
        }
    }
    assert!(!global_modules(&prefix).join("app").exists());
    assert!(!project.join("package-lock.json").exists());
}

fn global(root: &Path, ok: bool) -> Output {
    let prefix = root.join("global");
    fs::create_dir_all(&prefix).unwrap();
    // An inherited store keeps localPrefix rooted in the caller's project.
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", &prefix)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", &prefix)
        .args(["uninstall", "-g", "--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{out:?}");
    out
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js "no args global" and
// "no args global but no package.json", with an explicit CLI localPrefix.
#[test]
fn global_uninstall_infers_the_name_from_an_explicit_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    manifest(root, json!({"name":"caller"}));
    for name in ["caller", "selected"] {
        let data = json!({"name":name,"version":"1.0.0"});
        manifest(&modules.join(name), data);
    }
    let args = ["uninstall", "-g", "--prefix", prefix.to_str().unwrap()];
    let missing = run(root, &args, false);
    let err = String::from_utf8_lossy(&missing.stderr);
    assert!(err.contains("mod uninstall"), "{err}");
    assert!(modules.join("caller/package.json").is_file());
    assert!(modules.join("selected/package.json").is_file());

    manifest(&prefix, json!({"name":"selected"}));
    run(root, &args, true);
    assert!(!modules.join("selected").exists());
    assert!(modules.join("caller/package.json").is_file());
    assert_eq!(read(root, "package.json")["name"], "caller");
    assert_eq!(read(&prefix, "package.json")["name"], "selected");
}

#[test]
fn global_removal_infers_local_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"a","version":"1.0.0"}));
    let modules = root.join(if cfg!(windows) {
        "global/node_modules"
    } else {
        "global/lib/node_modules"
    });
    fs::create_dir_all(&modules).unwrap();
    let link = modules.join("a");
    #[cfg(unix)]
    std::os::unix::fs::symlink(root, &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(root, &link).unwrap();
    assert!(link.is_symlink());
    global(root, true);
    assert!(link.symlink_metadata().is_err());
    assert!(root.join("package.json").is_file());
}
#[test]
fn missing_global_project_reports_usage() {
    let tmp = tempfile::tempdir().unwrap();
    let out = global(tmp.path(), false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("mod uninstall"),
        "{out:?}"
    );
}
#[test]
fn malformed_global_project_reports_parse_error() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "not[json]").unwrap();
    let out = global(tmp.path(), false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EJSONPARSE"),
        "{out:?}"
    );
}
fn complete(root: &Path, cmd: &str) -> Vec<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["completion", "--", "mod", cmd, ""])
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", root.join("global"))
        .env_remove("PREFIX")
        .env("COMP_CWORD", "2")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}
#[test]
fn uninstall_completion_lists_installed_directories() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["foo", "bar", ".bin"] {
        fs::create_dir_all(tmp.path().join("node_modules").join(name)).unwrap();
    }
    assert_eq!(complete(tmp.path(), "uninstall"), ["bar", "foo"]);
}
#[test]
fn update_completion_lists_installed_packages() {
    let tmp = tempfile::tempdir().unwrap();
    manifest(tmp.path(), json!({"name":"project","version":"1.0.0"}));
    manifest(
        &tmp.path().join("node_modules/foo"),
        json!({"name":"foo","version":"1.0.0"}),
    );
    assert_eq!(complete(tmp.path(), "update"), ["foo"]);
    manifest(
        &tmp.path().join("node_modules/foo/node_modules/bar"),
        json!({"name":"bar","version":"1.0.0"}),
    );
    assert_eq!(complete(tmp.path(), "update"), ["bar", "foo"]);
    assert_eq!(complete(tmp.path(), "uninstall"), ["foo"]);
}

fn registry(root: &Path, name: &str) {
    seed_registry(root, name, json!({}));
}
fn seed_registry(root: &Path, name: &str, fields: serde_json::Value) {
    let mut packument = json!({"name":name,"dist-tags":{"latest":"1.1.0"},"versions":{}});
    for version in ["1.0.0", "1.1.0"] {
        let src = root.join("src").join(name).join(version);
        let mut pkg = fields.clone();
        pkg["name"] = json!(name);
        pkg["version"] = json!(version);
        if name == "canvas" {
            pkg["scripts"] = json!({"postinstall":"node hook.js"});
        }
        manifest(&src, pkg.clone());
        fs::write(
            src.join("hook.js"),
            "require('fs').writeFileSync('ran','yes')",
        )
        .unwrap();
        let tgz = modpkg_libnpmpack::Package::load(&src)
            .unwrap()
            .archive(
                &modpkg_libnpmpack::Options {
                    dry_run: true,
                    destination: src.clone(),
                    ignore_scripts: true,
                    foreground: false,
                    workspace_prefix: None,
                    global_ignore_file: None,
                },
                &[],
            )
            .unwrap();
        let url = format!("https://registry.invalid/{name}/-/{name}-{version}.tgz");
        let sri = cache(root, &url, &tgz.data);
        pkg["dist"] = json!({"tarball":url,"integrity":sri});
        packument["versions"][version] = pkg;
    }
    cache(
        root,
        &format!("https://registry.invalid/{name}"),
        packument.to_string().as_bytes(),
    );
}
fn policy(cmd: &str) {
    for allowed in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "canvas");
        let mut pkg = json!({"name":"host","version":"1.0.0","allowScripts":{"canvas":allowed},"dependencies":{"canvas":"^1.0.0"}});
        let args = if cmd == "uninstall" {
            pkg["dependencies"]["remove"] = "1.0.0".into();
            vec![cmd, "remove"]
        } else {
            vec![cmd]
        };
        manifest(root, pkg);
        run(root, &args, true);
        assert!(root.join("node_modules/canvas/package.json").is_file());
        assert_eq!(root.join("node_modules/canvas/ran").is_file(), allowed);
    }
}
#[test]
fn uninstall_threads_allow_scripts() {
    policy("uninstall")
}
#[test]
fn update_threads_allow_scripts() {
    policy("update")
}

fn outdated() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg =
        json!({"name":"host","version":"1.0.0","dependencies":{"ipt":"^1.0.0","other":"^1.0.0"}});
    manifest(root, pkg.clone());
    let mut lock = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":pkg}});
    for name in ["ipt", "other"] {
        registry(root, name);
        let path = format!("node_modules/{name}");
        manifest(&root.join(&path), json!({"name":name,"version":"1.0.0"}));
        lock["packages"][path] = json!({"version":"1.0.0"});
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    tmp
}
#[test]
fn update_all_by_default_without_changing_manifest() {
    let tmp = outdated();
    let root = tmp.path();
    let old = fs::read(root.join("package.json")).unwrap();
    run(root, &["update"], true);
    assert_eq!(old, fs::read(root.join("package.json")).unwrap());
    for name in ["ipt", "other"] {
        assert_eq!(
            read(root, &format!("node_modules/{name}/package.json"))["version"],
            "1.1.0"
        );
    }
}
#[test]
fn update_selected_name_and_save() {
    let tmp = outdated();
    let root = tmp.path();
    run(root, &["update", "ipt", "--save"], true);
    assert_eq!(
        read(root, "node_modules/ipt/package.json")["version"],
        "1.1.0"
    );
    assert_eq!(
        read(root, "node_modules/other/package.json")["version"],
        "1.0.0"
    );
    let expected = json!({"ipt":"^1.1.0","other":"^1.0.0"});
    assert_eq!(read(root, "package.json")["dependencies"], expected);
    assert_eq!(
        read(root, "package-lock.json")["packages"][""]["dependencies"],
        expected
    );
}

#[test]
fn update_without_save_refreshes_only_the_lock() {
    let tmp = outdated();
    let root = tmp.path();
    let old = fs::read(root.join("package.json")).unwrap();
    run(root, &["update", "--no-save", "--package-lock-only"], true);
    assert_eq!(old, fs::read(root.join("package.json")).unwrap());
    let lock = read(root, "package-lock.json");
    assert_eq!(lock["packages"]["node_modules/ipt"]["version"], "1.1.0");
    assert_eq!(
        read(root, "node_modules/ipt/package.json")["version"],
        "1.0.0"
    );
}

#[test]
fn update_save_never_widens_a_range_or_rewrites_exact_versions() {
    let tmp = outdated();
    let root = tmp.path();
    manifest(
        root,
        json!({"name":"host","version":"1.0.0","dependencies":{"ipt":"~1.1.0","other":"1.0.0"}}),
    );
    let old = fs::read(root.join("package.json")).unwrap();
    run(root, &["update", "--save", "--package-lock-only"], true);
    assert_eq!(old, fs::read(root.join("package.json")).unwrap());
    let lock = read(root, "package-lock.json");
    assert_eq!(lock["packages"]["node_modules/ipt"]["version"], "1.1.0");
    assert_eq!(lock["packages"]["node_modules/other"]["version"], "1.0.0");
}

#[test]
fn global_removal_leaves_an_unrelated_link_and_project_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"a","version":"1.0.0"}));
    let other = root.join("other");
    manifest(&other, json!({"name":"a","version":"1.0.0"}));
    let modules = root.join(if cfg!(windows) {
        "global/node_modules"
    } else {
        "global/lib/node_modules"
    });
    fs::create_dir_all(&modules).unwrap();
    let link = modules.join("a");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&other, &link).unwrap();
    let out = global(root, false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCATION"),
        "{out:?}"
    );
    assert!(link.is_symlink());
    assert!(other.join("package.json").is_file());
}

fn global_modules(prefix: &Path) -> std::path::PathBuf {
    if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js "should not install invalid
// global package name" and uninstall.js "no args global but no package.json".
#[test]
fn global_usage_errors_precede_global_lock_and_archive_checks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    for (command, specs, syntax) in [
        (
            "install",
            &["./missing.tgz", ""][..],
            "mod install [<package-spec> ...]",
        ),
        ("uninstall", &[], "mod uninstall [<@scope>/]<pkg>..."),
    ] {
        for lock_only in [false, true] {
            let mut args = vec![command, "-g", "--prefix", prefix.to_str().unwrap()];
            args.extend(["--silent", "--json"]);
            if lock_only {
                args.push("--package-lock-only");
            }
            args.extend_from_slice(specs);
            let out = run(root, &args, false);
            let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let error = &json["error"];
            assert_eq!(error["code"], "EUSAGE", "{json}");
            let summary = error["summary"].as_str().unwrap();
            assert!(summary.contains(syntax), "{summary}");
            assert!(summary.contains("Options:"), "{summary}");
            assert!(!global_modules(&prefix).exists());
        }
    }
}

#[test]
fn self_install_and_empty_global() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","version":"1.0.0"});
    manifest(root, pkg.clone());
    run(root, &["install"], true);
    assert_eq!(read(root, "package.json"), pkg);
    assert!(!root.join("node_modules/project").exists());
    let out = run(
        root,
        &[
            "install",
            "-g",
            "--prefix",
            root.join("global").to_str().unwrap(),
            "",
        ],
        false,
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("Usage:"));
}

#[test]
fn local_engine_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = json!({"name":"alpha","engines":{"node":"0.0.1"}});
    manifest(root, pkg.clone());
    let check = |warn: &str, absent: &str| {
        let out = run(root, &["install"], true);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(warn), "{err}");
        assert!(!err.contains(absent), "{err}");
    };
    check("warn EBADENGINE", "EBADDEVENGINES");
    let out = run(root, &["install", "--engine-strict"], false);
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
    pkg["devEngines"] = json!({"runtime":{"name":"node","version":"0.0.1","onFail":"warn"}});
    manifest(root, pkg);
    check("warn EBADDEVENGINES", "EBADENGINE");
}

// npm/cli 7acc3775 lib/npm.js and lib/base-cmd.js checkDevEngines
// run before command-specific validation, unlike ordinary engines.
#[test]
fn developer_engines_precede_edit_errors_and_warn_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let runtime = json!({"name":"node","version":"0.0.1"});
    let mut app = json!({"name":"app","devEngines":{"runtime":runtime}});
    manifest(root, app.clone());
    for (args, absent) in [
        (&["uninstall"][..], "Must provide a package name"),
        (&["update", "foo@1", "--depth=1"], "EUPDATEARGS"),
        (&["install", "--allow-scripts=foo"], "EALLOWSCRIPTS"),
    ] {
        let out = run(root, args, false);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("EBADDEVENGINES"), "{stderr}");
        assert!(!stderr.contains(absent), "{stderr}");
        assert!(!stderr.contains("See RFC0019."), "{stderr}");
    }
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
    app["devEngines"]["runtime"]["onFail"] = json!("warn");
    manifest(root, app);
    let out = run(root, &["install", "--ignore-scripts"], true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let intro = "The developer of this package has specified";
    assert_eq!(stderr.matches(intro).count(), 1, "{stderr}");
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// checkEngineAndPlatform: force bypasses Node, never the npm version.
#[test]
fn engine_policy_uses_the_launcher_and_filters_only_warnings() {
    let node = json!({"node":"0.0.1"});
    let npm = json!({"npm":"0.0.1"});
    let compatible = json!({"node":"22.1.0"});
    let strict = &["--force", "--engine-strict"][..];
    for (engines, args, ok, warning) in [
        (&node, &["--loglevel=error"][..], true, false),
        (&node, strict, true, false),
        (&npm, &["--force"], true, true),
        (&npm, strict, false, false),
        (&compatible, &["--engine-strict"], true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        manifest(root, json!({"name":"alpha","engines":engines}));
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("MODPKG_LAUNCHER_NODE_VERSION", "v22.1.0")
            .args(["install", "--offline", "--ignore-scripts", "--no-audit"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.contains("warn EBADENGINE"), warning, "{stderr}");
        if !ok {
            assert!(stderr.contains("EBADENGINE"), "{stderr}");
        }
    }
}

// npm/cli 7acc3775 lib/npm.js flat.nodeVersion and Arborist's
// #checkEngineAndPlatform apply the launching runtime to dependencies.
#[test]
fn dependency_engine_checks_use_the_launching_runtime() {
    for (version, level, strict, ok, warning) in [
        ("v22.1.0", "warn", true, true, false),
        ("v21.0.0", "warn", false, true, true),
        ("v21.0.0", "error", false, true, false),
        ("v21.0.0", "error", true, false, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({"name":"app","dependencies":{"alpha":"1.1.0"}});
        manifest(root, app);
        seed_registry(root, "alpha", json!({"engines":{"node":"22.1.0"}}));
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("MODPKG_LAUNCHER_NODE_VERSION", version)
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_registry", "https://registry.invalid/")
            .env("npm_config_engine_strict", strict.to_string())
            .args(["install", "--offline", "--ignore-scripts", "--no-audit"])
            .args(["--loglevel", level])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.contains("EBADENGINE"), !ok || warning, "{stderr}");
        assert_eq!(root.join("node_modules/alpha/package.json").is_file(), ok);
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #checkEngineAndPlatform checks
// the entire request before linking any directories into the prefix.
#[test]
fn forced_strict_global_batch_checks_npm_before_linking() {
    for (engine, ok) in [("node", true), ("npm", false)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        let alpha = json!({"name":"alpha","version":"1.0.0"});
        manifest(&root.join("alpha"), alpha);
        let mut beta = json!({"name":"beta","version":"1.0.0"});
        beta["engines"][engine] = json!("0.0.1");
        manifest(&root.join("beta"), beta);
        let out = run(
            root,
            &[
                "install",
                "-g",
                "--force",
                "--engine-strict",
                "--ignore-scripts",
                "--prefix",
                prefix.to_str().unwrap(),
                "./alpha",
                "./beta",
            ],
            ok,
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.contains("EBADENGINE"), !ok, "{stderr}");
        for name in ["alpha", "beta"] {
            assert_eq!(global_modules(&prefix).join(name).exists(), ok);
        }
    }
}

#[test]
fn global_directory_ignores_dev_engines() {
    for has_engines in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        let source = if has_engines {
            root.join("alpha")
        } else {
            root.to_owned()
        };
        let mut pkg = json!({"name":"alpha","version":"1.0.0","devEngines":{"runtime":{"name":"node","version":"0.0.1"}}});
        if has_engines {
            pkg["engines"] = json!({"node":"1.0.0"});
            manifest(root, json!({"name":"project"}));
        }
        manifest(&source, pkg);
        let spec = if has_engines { "./alpha" } else { "." };
        let out = run(
            root,
            &["install", "-g", "--prefix", prefix.to_str().unwrap(), spec],
            true,
        );
        let err = String::from_utf8_lossy(&out.stderr);
        let expected = 2 * usize::from(has_engines);
        assert_eq!(err.matches("warn EBADENGINE").count(), expected, "{err}");
        assert!(!err.contains("EBADDEVENGINES"));
        assert_eq!(
            global_modules(&prefix)
                .join("alpha")
                .canonicalize()
                .unwrap(),
            source.canonicalize().unwrap()
        );
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #checkEngineAndPlatform includes
// transitive packages before reify.js returns early for a dry run.
#[test]
fn global_engine_checks_cover_previews_and_warn_once() {
    for (name, dry, strict) in [
        ("alpha", true, true),
        ("beta", true, false),
        ("beta", false, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        let modules = global_modules(&prefix);
        fs::create_dir_all(&modules).unwrap();
        seed_registry(root, "beta", json!({"engines":{"npm":"0.0.1"}}));
        seed_registry(root, "alpha", json!({"dependencies":{"beta":"1.1.0"}}));
        let mut args = vec!["install", "-g", "--prefix", prefix.to_str().unwrap(), name];
        if dry {
            args.push("--dry-run");
        }
        if strict {
            args.push("--engine-strict");
        }
        let out = run(root, &args, !strict);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("EBADENGINE"), "{stderr}");
        let warnings = stderr.matches("warn EBADENGINE").count();
        assert_eq!(warnings, usize::from(!strict), "{stderr}");
        assert_eq!(modules.join(name).exists(), !dry);
        assert!(!modules.join("alpha").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js
// "npm i -g npm engines check failure" precedes all Arborist mutations.
#[test]
fn global_npm_preflight_rejects_before_other_requests_are_installed() {
    for spec in ["npm", "npm@1.0.0"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        let alpha = json!({"name":"alpha","version":"1.0.0"});
        manifest(&root.join("alpha"), alpha.clone());
        seed_registry(root, "npm", json!({"engines":{"node":"~1"}}));
        let args = ["install", "-g", "--prefix", prefix.to_str().unwrap()];
        for other in ["./alpha", "./missing.tgz"] {
            let mut request = args.to_vec();
            request.extend([other, spec]);
            let out = run(root, &request, false);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains("EBADENGINE"), "{stderr}");
            assert!(!global_modules(&prefix).join("alpha").exists());
            assert!(!global_modules(&prefix).join("npm").exists());
        }
        assert_eq!(read(root, "alpha/package.json"), alpha);
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js
// "npm i -g npm engines check failure forced override" and lib/commands/install.js.
#[test]
fn global_npm_engine_check() {
    for (engines, force, quiet, ok) in [
        (json!({"node":">1"}), false, false, true),
        (json!({"node":"~1"}), false, false, false),
        (json!({"node":"~1"}), true, false, true),
        (json!({"node":"~1"}), true, true, true),
        (json!({"npm":"1.1.0"}), false, false, true),
        (json!({"npm":">=12"}), false, false, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        seed_registry(root, "npm", json!({"engines":engines}));
        let mut args = vec!["install", "-g", "--prefix", prefix.to_str().unwrap(), "npm"];
        if force {
            args.push("--force");
        }
        if quiet {
            args.push("--loglevel=error");
        }
        let out = run(root, &args, ok);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let warning = "Forcing global npm install with incompatible version 1.1.0 into node v";
        assert_eq!(stderr.contains(warning), force && !quiet, "{stderr}");
        if !ok {
            assert!(stderr.contains("EBADENGINE"), "{out:?}");
        }
        assert_eq!(
            global_modules(&prefix).join("npm/package.json").exists(),
            ok
        );
    }
}

// npm/cli test/lib/commands/{dedupe,find-dupes}.js
#[test]
fn promote_duplicates_and_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        json!({"name":"test-top","version":"1.0.0","dependencies":{"test-dep-a":"*","test-dep-b":"*"}}),
    );
    for (name, version) in [("test-dep-a", "1.0.1"), ("test-dep-b", "1.0.0")] {
        let dir = root.join("node_modules").join(name);
        manifest(
            &dir,
            json!({"name":name,"version":version,"dependencies":{"test-sub":"*"}}),
        );
        manifest(
            &dir.join("node_modules/test-sub"),
            json!({"name":"test-sub","version":"1.0.0"}),
        );
    }
    registry(root, "test-sub");
    let check = |installed: bool| {
        assert_eq!(
            root.join("node_modules/test-sub/package.json").exists(),
            installed
        );
        assert_eq!(root.join("package-lock.json").exists(), installed);
        for parent in ["test-dep-a", "test-dep-b"] {
            assert_ne!(
                root.join("node_modules")
                    .join(parent)
                    .join("node_modules/test-sub")
                    .exists(),
                installed
            );
        }
    };
    for cmd in ["find-dupes", "dedupe"] {
        let out = run(root, &[cmd], true);
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .contains("added 1 package, and removed 2 packages"),
            "{out:?}"
        );
        check(cmd == "dedupe");
    }
    assert_eq!(
        read(root, "node_modules/test-sub/package.json")["version"],
        "1.0.0"
    );
    let out = run(root, &["dedupe", "--json"], true);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        json!({"add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":0,"remove":[],"removed":0})
    );
}

#[test]
fn dedupe_is_local() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), &["dedupe", "-g"], false);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EDEDUPEGLOBAL"),
        "{out:?}"
    );
}

// npm/cli 7acc3775 lib/commands/update.js logs --depth before
// resolveAllowScripts, Arborist construction and request validation.
#[test]
fn update_warns_before_policy_and_global_request_errors() {
    let tmp = removal(true);
    let root = tmp.path();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for (flags, error) in [
        (vec!["--allow-scripts=a"], "EALLOWSCRIPTS"),
        (vec!["-g", "a@1"], "EUPDATEARGS"),
        (
            vec!["-g", "--package-lock-only", "a@1"],
            "ESHRINKWRAPGLOBAL",
        ),
    ] {
        let mut args = vec!["up", "--depth=2", "--prefix", root.to_str().unwrap()];
        args.extend(flags);
        let out = run(root, &args, false);
        let stderr = String::from_utf8(out.stderr).unwrap();
        let (before, _) = stderr
            .split_once(error)
            .unwrap_or_else(|| panic!("{stderr}"));
        assert_eq!(before.matches("See RFC0019.").count(), 1, "{stderr}");
        args.push("--loglevel=error");
        let out = run(root, &args, false);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(error), "{stderr}");
        assert!(!stderr.contains("See RFC0019."), "{stderr}");
    }
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
}

#[test]
fn edit_argument_json_and_update_depth_warning() {
    let temp = removal(true);
    let root = temp.path();
    let before = fs::read(root.join("package-lock.json")).unwrap();
    for (cmd, code, operation, hint) in [
        ("rm", "ERMARGS", "Remove", "mod rm a"),
        ("up", "EUPDATEARGS", "Update", "mod update a"),
    ] {
        let out = run(root, &[cmd, "a@1", "--silent", "--json"], false);
        let summary =
            format!("{operation} arguments must only contain package names, eg:\n    {hint}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            json!({"error":{"code":code,"summary":summary,"detail":""}})
        );
    }
    let out = run(root, &["rm", "--silent", "--json"], false);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        json!({"error":{"summary":"Must provide a package name to remove","detail":""}})
    );
    // npm/cli 7acc3775 test/lib/commands/update.js "update --depth=<number>".
    // nopt validates only the final nullable Number before update checks it.
    for (flags, warning, invalid) in [
        (vec!["--depth"], true, false),
        (vec!["--depth="], false, false),
        (vec!["--depth=bad"], false, true),
        (vec!["--depth=bad", "--depth=2"], true, false),
        (vec!["--depth=2", "--depth=bad"], false, true),
        (vec!["--depth=2", "--no-depth"], false, false),
        (vec!["--depth=2", "--depth=false"], false, false),
    ] {
        let mut args = vec!["up", "a@1"];
        args.extend(flags);
        let out = run(root, &args, false);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(stderr.contains("See RFC0019."), warning, "{stderr}");
        assert_eq!(
            stderr.contains("invalid config depth="),
            invalid,
            "{stderr}"
        );
        assert!(stderr.contains("EUPDATEARGS"), "{stderr}");
    }
    // npm/cli 7acc3775 update.js checks the truthiness of a Number.
    for (depth, expected) in [
        ("1", true),
        ("0.5", true),
        ("1e30", true),
        ("0", false),
        ("0.0", false),
    ] {
        let out = run(root, &["--depth", depth, "up", "a@1"], false);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(stderr.contains("See RFC0019."), expected, "{stderr}");
        assert!(stderr.contains("EUPDATEARGS"));
    }
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), before);
    assert!(root.join("node_modules/a/package.json").exists());
}

// npm/cli 7acc3775 install.js, "should not self-install package if prefix is the same as CWD".
#[cfg(unix)]
#[test]
fn global_install_filters_the_prefix_before_inferring_the_current_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"project","version":"1.0.0"}));
    let prefix = root.join("global");
    fs::create_dir_all(global_modules(&prefix)).unwrap();
    let path = prefix.to_str().unwrap();
    run(root, &["install", "-g", "--prefix", path, path], true);
    let target = global_modules(&prefix).join("project");
    assert_eq!(target.canonicalize().unwrap(), root.canonicalize().unwrap());
}

// npm/cli 7acc3775 lib/commands/install.js filters resolve(arg) against
// npm.prefix before checking for empty global operands.
#[cfg(unix)]
#[test]
fn empty_global_operand_is_filtered_only_at_the_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    manifest(&root, json!({"name":"project","version":"1.0.0"}));
    let modules = global_modules(&root);
    fs::create_dir_all(&modules).unwrap();
    let args = ["install", "-g", "--prefix", root.to_str().unwrap()];
    for spec in ["", "."] {
        let mut flags = args.to_vec();
        flags.extend(["--ignore-scripts", "--dry-run", "--json", spec]);
        let out = run(&root, &flags, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 1);
        assert!(!modules.join("project").exists());
    }
}

#[cfg(unix)]
#[test]
fn repeated_global_directory_install_has_no_additions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({
        "name":"project","version":"1.0.0","funding":"https://example.invalid/project"
    });
    manifest(root, project);
    let prefix = root.join("global");
    let target = global_modules(&prefix).join("project");
    fs::create_dir_all(global_modules(&prefix)).unwrap();
    let path = prefix.to_str().unwrap();
    for (dry, count) in [(true, 1), (false, 1), (true, 0), (false, 0)] {
        let mut args = vec!["install", "-g", "--prefix", path, "--json", "--fund"];
        if dry {
            args.push("--dry-run");
        }
        let output = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["added"], count);
        assert_eq!(report["funding"], 1);
        assert_eq!(report["changed"], 0);
        if dry && count == 1 {
            assert!(!target.is_symlink());
        } else {
            assert_eq!(target.canonicalize().unwrap(), root.canonicalize().unwrap());
        }
    }
}

#[cfg(unix)]
#[test]
fn repeated_global_install_repairs_a_missing_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"project","version":"1.0.0","bin":{"probe":"cli.js"}});
    manifest(root, pkg);
    fs::write(root.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    let prefix = root.join("global");
    let bin = prefix.join("bin/probe");
    let path = prefix.to_str().unwrap();
    let install = |extra: &[&str]| {
        let mut args = vec!["install", "-g", "--json", "--prefix", path];
        args.extend_from_slice(extra);
        let output = run(root, &args, true);
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    assert_eq!(install(&[])["added"], 1);
    let link = fs::read_link(&bin).unwrap();
    fs::remove_file(&bin).unwrap();
    assert_eq!(install(&["--no-bin-links"])["changed"], 0);
    assert_eq!(install(&["--dry-run"])["changed"], 1);
    assert!(!bin.is_symlink());
    assert_eq!(install(&[])["changed"], 1);
    assert_eq!(fs::read_link(&bin).unwrap(), link);
    assert_eq!(install(&[])["changed"], 0);
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a test/lib/commands/dedupe.js:8,
// workspaces/arborist/lib/arborist/build-ideal-tree.js and lib/utils/error-message.js.
// getError logs the code separately and keeps the entire message in JSON.
#[test]
fn edit_errors_separate_codes_and_prefix_each_terminal_line() {
    let temp = removal(true);
    let root = temp.path();
    let lock = root.join("package-lock.json");
    let before = fs::read(&lock).unwrap();
    let global = "`mod dedupe` does not work in global mode.";
    for (cmd, arg, code, summary) in [
        ("dedupe", "-g", "EDEDUPEGLOBAL", global),
        ("find-dupes", "-g", "EDEDUPEGLOBAL", global),
        (
            "rm",
            "a@1",
            "ERMARGS",
            "Remove arguments must only contain package names, eg:\n    mod rm a",
        ),
        (
            "up",
            "a@1",
            "EUPDATEARGS",
            "Update arguments must only contain package names, eg:\n    mod update a",
        ),
    ] {
        let out = run(root, &[cmd, arg, "--json"], false);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            report,
            json!({"error":{"code":code,"summary":summary,"detail":""}})
        );
        let err = String::from_utf8(out.stderr).unwrap();
        let mut lines = err.lines().filter(|line| line.starts_with("mod error "));
        assert_eq!(lines.next().unwrap(), format!("mod error code {code}"));
        for line in summary.lines() {
            assert_eq!(lines.next().unwrap(), format!("mod error {line}"));
        }
        assert_eq!(fs::read(&lock).unwrap(), before);
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js allow-git and allow-remote,
// plus node_modules/pacote/lib/fetcher.js canUse for local root requests.
#[test]
fn global_source_errors_precede_publication_and_hide_private_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let alpha = json!({"name":"alpha","version":"1.0.0"});
    manifest(&root.join("alpha"), alpha);
    for (kind, source) in [
        ("file", "./unavailable.tgz"),
        ("directory", "./unavailable"),
        ("git", "github:example/demo"),
        ("remote", "https://example.invalid/archive.tgz?hidden=value"),
    ] {
        let flag = format!("--allow-{kind}=none");
        let code = format!("EALLOW{}", kind.to_uppercase());
        let message = format!(r#"Fetching packages of type "{kind}" have been disabled"#);
        for batch in [false, true] {
            let mut args = vec!["install", "-g", "--prefix", prefix.to_str().unwrap()];
            args.push(&flag);
            if batch {
                let local = kind != "directory";
                args.push(if local { "./alpha" } else { "alpha" });
            }
            args.push(source);
            let out = run(root, &args, false);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(&code), "{stderr}");
            assert!(stderr.contains(&message), "{stderr}");
            assert!(!stderr.contains("hidden=value"), "{stderr}");
            assert!(!global_modules(&prefix).join("alpha").exists());
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js "no args global" with
// a present manifest. build-ideal-tree.js passes its name to npa(name).
#[test]
fn global_uninstall_distinguishes_missing_and_invalid_inferred_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let installed = global_modules(&prefix).join("app");
    manifest(&installed, json!({"name":"app","version":"1.0.0"}));
    let undefined = "Cannot read properties of undefined (reading 'indexOf')";
    let null_error = "Cannot read properties of null (reading 'name')";
    for (pkg, summary) in [
        (json!({}), undefined),
        (json!({"name":null}), null_error),
        (json!({"name":42}), "arg.indexOf is not a function"),
    ] {
        manifest(&prefix, pkg);
        let mut args = vec!["rm", "-g", "--prefix", prefix.to_str().unwrap(), "--json"];
        let out = run(root, &args, false);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["summary"], summary);
        assert!(body["error"].get("code").is_none());
        args.push("--package-lock-only");
        let lock = run(root, &args, false);
        let stderr = String::from_utf8_lossy(&lock.stderr);
        assert!(stderr.contains("ESHRINKWRAPGLOBAL"), "{stderr}");
        assert!(installed.join("package.json").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/update.js "no args" and
// workspaces/arborist/lib/arborist/reify.js retrieveUpdatedNodes/updateNodes.
#[test]
fn update_save_formats_aliases_from_the_resolved_package_name() {
    for exact in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let deps = json!({
            "actual":"npm:actual@^1.0.0",
            "alias":"npm:actual@1.0.0",
            "ranged":"npm:actual@^1.0.0",
            "narrow":"npm:actual@~1.1.0"
        });
        let app = json!({"name":"app","version":"1.0.0","dependencies":deps});
        manifest(root, app);
        let mut args = vec!["update", "--save", "--package-lock-only"];
        if exact {
            args.push("--save-exact");
        }
        run(root, &args, true);
        let prefix = if exact { "" } else { "^" };
        let expected = json!({
            "actual":format!("{prefix}1.1.0"),
            "alias":format!("npm:actual@{prefix}1.0.0"),
            "ranged":format!("npm:actual@{prefix}1.1.0"),
            "narrow":if exact { "npm:actual@1.1.0" } else { "npm:actual@~1.1.0" }
        });
        assert_eq!(read(root, "package.json")["dependencies"], expected);
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"][""]["dependencies"], expected);
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js updateNodes:
// keep compatible secondary ranges when the primary edge is a dev dependency.
#[test]
fn update_save_refreshes_overlapping_declarations_in_manifest_and_lock() {
    let prod = "dependencies";
    let dev = "devDependencies";
    let peer = "peerDependencies";
    let optional = "optionalDependencies";
    for (first, second, initial, expected) in [
        (prod, dev, "^1.0.0", "^1.1.0"),
        (prod, peer, "^1.0.0", "^1.1.0"),
        (dev, peer, "^1.0.0", "^1.0.0"),
        (dev, optional, "^1.0.0", "^1.0.0"),
        (dev, peer, "1.0.0", "^1.1.0"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let mut app = json!({"name":"app","version":"1.0.0"});
        app[first] = json!({"actual":"^1.0.0"});
        app[second] = json!({"actual":initial});
        manifest(root, app);
        run(root, &["update", "--save", "--package-lock-only"], true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        for owner in [&pkg, &lock["packages"][""]] {
            assert_eq!(owner[first]["actual"], "^1.1.0", "{owner}");
            assert_eq!(owner[second]["actual"], expected, "{owner}");
        }
    }
}

// npm/cli 7acc3775 reify.js updateNodes and @npmcli/package-json
// update-dependencies.js preserve a mirrored prod/peer pair on disk.
#[test]
fn update_save_type_changes_one_lock_section_and_preserves_the_mirror() {
    for (flag, selected, mirror) in [
        ("--save-prod", "dependencies", "^1.0.0"),
        ("--save-peer", "peerDependencies", "^1.1.0"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let app = json!({
            "name":"app","version":"1.0.0",
            "dependencies":{"actual":"^1.0.0"},
            "peerDependencies":{"actual":"^1.0.0"}
        });
        manifest(root, app);
        let args = ["update", "--save", "--package-lock-only", flag];
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        for field in ["dependencies", "peerDependencies"] {
            let chosen = field == selected;
            let expected = if chosen { "^1.1.0" } else { "^1.0.0" };
            assert_eq!(pkg[field]["actual"], mirror);
            assert_eq!(lock["packages"][""][field]["actual"], expected);
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js updateNodes
// assigns to the requested section. A missing section fails before saving.
#[test]
fn update_save_type_never_redirects_a_missing_section_to_production() {
    for (flag, field) in [
        ("--save-dev", "devDependencies"),
        ("--save-peer", "peerDependencies"),
        ("--save-optional", "optionalDependencies"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let deps = json!({"actual":"^1.0.0"});
        let mut app = json!({"name":"app","version":"1.0.0","dependencies":deps});
        manifest(root, app.clone());
        let args = ["update", "actual", "--save", "--package-lock-only", flag];
        let out = run(root, &args, false);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let message = "Cannot set properties of undefined (setting 'actual')";
        assert!(stderr.contains(message), "{stderr}");
        assert_eq!(read(root, "package.json"), app);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
        if field == "devDependencies" {
            app[field] = json!({});
            manifest(root, app);
            run(root, &args, true);
            let pkg = read(root, "package.json");
            let lock = read(root, "package-lock.json");
            for owner in [&pkg, &lock["packages"][""]] {
                assert_eq!(owner["dependencies"], deps);
                assert_eq!(owner[field]["actual"], "^1.1.0");
            }
        }
    }
}

// npm/cli 7acc3775 reify.js updateNodes deletes an optional declaration
// on --save-prod, after normalize.js optionalDedupe selected the sections.
#[test]
fn update_save_prod_moves_an_optional_dependency_only_into_a_live_section() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    registry(root, "actual");
    let mut app = json!({
        "name":"app","version":"1.0.0","dependencies":{},
        "optionalDependencies":{"actual":"^1.0.0"}
    });
    manifest(root, app.clone());
    let args = [
        "update",
        "actual",
        "--save",
        "--save-prod",
        "--package-lock-only",
    ];
    let out = run(root, &args, false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let message = "Cannot set properties of undefined";
    assert!(stderr.contains(message), "{stderr}");
    assert_eq!(read(root, "package.json"), app);
    assert!(!root.join("package-lock.json").exists());

    app["dependencies"]["other"] = json!("npm:actual@1.0.0");
    manifest(root, app);
    run(root, &args, true);
    let pkg = read(root, "package.json");
    let lock = read(root, "package-lock.json");
    for owner in [&pkg, &lock["packages"][""]] {
        assert_eq!(owner["dependencies"]["actual"], "^1.1.0");
        assert_eq!(owner["dependencies"]["other"], "npm:actual@1.0.0");
        assert!(owner["optionalDependencies"].get("actual").is_none());
    }
}

// npm/cli 7acc3775 reify.js updatedTrees and package-json's orderDeps
// normalize a saved owner even when all refreshed ranges stay unchanged.
#[test]
fn update_save_normalizes_only_owners_with_selected_unpinned_ranges() {
    for (range, save, normalized) in [
        ("~1.1.0", true, true),
        ("~1.1.0", false, false),
        ("1.1.0", true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "zulu");
        registry(root, "alpha");
        let app = json!({
            "name":"app","version":"1.0.0",
            "dependencies":{"zulu":range,"alpha":range},
            "devDependencies":{}
        });
        manifest(root, app);
        let mut args = vec!["update", "--package-lock-only"];
        if save {
            args.push("--save");
        }
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let deps = pkg["dependencies"].as_object().unwrap();
        let first = if normalized { "alpha" } else { "zulu" };
        assert_eq!(deps.keys().next().unwrap(), first);
        assert_eq!(pkg.get("devDependencies").is_none(), normalized);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js deleteSubKey
// warns while building the ideal tree, including for a dry run.
#[test]
fn install_warns_once_when_switching_dependency_sections() {
    for (level, dry, warning) in [
        ("warn", false, true),
        ("warn", true, true),
        ("error", false, false),
        ("silent", false, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let app = json!({"name":"app","dependencies":{"actual":"^1.0.0"}});
        manifest(root, app.clone());
        let mut args = vec![
            "install",
            "--save-dev",
            "actual",
            "--package-lock-only",
            "--loglevel",
            level,
        ];
        if dry {
            args.push("--dry-run");
        }
        let out = run(root, &args, true);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let line = "Removing dependencies.actual in favor of devDependencies.actual";
        assert_eq!(stderr.contains("mod warn idealTree"), warning);
        assert_eq!(
            stderr.matches(line).count(),
            usize::from(warning),
            "{stderr}"
        );
        let pkg = read(root, "package.json");
        if dry {
            assert_eq!(pkg, app);
            assert!(!root.join("package-lock.json").exists());
        } else {
            assert_eq!(pkg["devDependencies"]["actual"], "^1.1.0");
            assert!(pkg["dependencies"].get("actual").is_none());
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/test/add-rm-pkg-deps.js
// "move to bundle deps" and "never bundle peerDeps", with mixed-case keys.
#[test]
fn save_bundle_sorts_unique_names_and_skips_implicit_peers() {
    for (fields, expected) in [
        (
            json!({"bundleDependencies":["Zulu","_custom","beta","beta"]}),
            json!(["_custom", "actual", "beta", "Zulu"]),
        ),
        (
            json!({"bundledDependencies":["Zulu","beta"]}),
            json!(["actual", "beta", "Zulu"]),
        ),
        (
            json!({"bundleDependencies":{"Zulu":true,"beta":true}}),
            json!(["actual", "beta", "Zulu"]),
        ),
        (json!({"peerDependencies":{"actual":"*"}}), json!(null)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        manifest(root, fields);
        let args = ["install", "actual", "-B", "--package-lock-only"];
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        assert_eq!(pkg["bundleDependencies"], expected);
        assert_eq!(lock["packages"][""]["bundleDependencies"], expected);
    }
}

// npm/cli 7acc3775 workspaces/arborist/test/add-rm-pkg-deps.js
// "remove foo from bundle deps too, leave bar as-is" after normalization.
#[test]
fn uninstall_filters_normalized_bundles_and_preserves_the_legacy_field() {
    for (key, value, expected) in [
        ("bundleDependencies", json!(true), json!(null)),
        ("bundleDependencies", json!(false), json!(null)),
        (
            "bundleDependencies",
            json!({"actual":true,"beta":true}),
            json!(["beta"]),
        ),
        (
            "bundledDependencies",
            json!(["actual", "beta"]),
            json!(["beta"]),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut app = json!({"name":"app","dependencies":{"actual":"*"}});
        app[key] = value.clone();
        manifest(root, app);
        run(root, &["uninstall", "actual", "--package-lock-only"], true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        assert!(pkg.get("dependencies").is_none());
        assert_eq!(pkg["bundleDependencies"], expected);
        assert_eq!(lock["packages"][""]["bundleDependencies"], expected);
        if key == "bundledDependencies" {
            assert_eq!(pkg[key], value);
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js
// saves the normalized bundle list even without --save-bundle.
#[test]
fn install_expands_boolean_bundles_before_adding_new_dependencies() {
    for bundle in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        manifest(root, json!({"name":"app","bundleDependencies":bundle}));
        run(root, &["install", "actual", "--package-lock-only"], true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        assert_eq!(pkg["bundleDependencies"], json!([]));
        assert!(lock["packages"][""].get("bundleDependencies").is_none());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js updatedTrees.
// A default update saves the normalized bundle list only in the lock.
#[test]
fn update_saves_normalized_bundles_only_for_eligible_owners() {
    for (spec, save, rewritten) in [
        ("^1.1.0", false, false),
        ("^1.1.0", true, true),
        ("1.1.0", true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let mut app = json!({"name":"app","dependencies":{"actual":spec}});
        app["bundleDependencies"] = true.into();
        manifest(root, app.clone());
        let mut args = vec!["update", "actual", "--package-lock-only"];
        if save {
            args.push("--save");
        }
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        let names = json!(["actual"]);
        assert_eq!(lock["packages"][""]["bundleDependencies"], names);
        if rewritten {
            app["bundleDependencies"] = names;
        }
        assert_eq!(pkg, app);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js updatedTrees:
// a bare install has no explicit edits, even when the lock normalizes bundles.
#[test]
fn bare_install_normalizes_bundles_only_in_the_lock() {
    for (key, value, expected) in [
        ("bundleDependencies", json!(true), json!(["actual"])),
        ("bundleDependencies", json!(false), json!(null)),
        ("bundledDependencies", json!(["actual"]), json!(["actual"])),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let mut app = json!({"name":"app","dependencies":{"actual":"^1.1.0"}});
        app[key] = value;
        manifest(root, app);
        let file = root.join("package.json");
        let before = fs::read(&file).unwrap();
        run(root, &["install", "--package-lock-only"], true);
        assert_eq!(fs::read(&file).unwrap(), before);
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"][""]["bundleDependencies"], expected);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js and
// @npmcli/package-json/lib/update-dependencies.js preserve prod/peer mirrors
// from the original manifest after add-rm-pkg-deps removes the prod edge.
#[test]
fn install_preserves_original_prod_peer_mirrors_only_on_disk() {
    let cases = [("--save-dev", "*", true), ("--save-peer", "^1.1.0", false)];
    for (flag, mirrored, optional) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let app = json!({
            "name":"app",
            "dependencies":{"actual":"^1.0.0"},
            "peerDependencies":{"actual":"*"},
            "peerDependenciesMeta":{"actual":{"optional":true}}
        });
        manifest(root, app);
        let args = ["install", "actual", flag, "--package-lock-only"];
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        let owner = &lock["packages"][""];
        assert_eq!(pkg["dependencies"]["actual"], mirrored);
        assert_eq!(pkg["peerDependencies"]["actual"], mirrored);
        assert_eq!(pkg["peerDependenciesMeta"]["actual"]["optional"], true);
        assert!(owner.get("dependencies").is_none());
        assert_eq!(owner["peerDependencies"]["actual"], mirrored);
        assert_eq!(
            owner["peerDependenciesMeta"]["actual"]["optional"],
            optional
        );
    }
}

// reify.js updates dependency fields without passing unrelated fields to
// PackageJson.update's scripts and workspaces validators.
#[test]
fn install_preserves_unrelated_manifest_fields_without_revalidating_them() {
    for mut app in [
        json!({"name":"app","scripts":{"ignored":true}}),
        json!({"name":"app","workspaces":{"packages":["packages/*"]}}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        manifest(root, app.clone());
        let args = [
            "install",
            "actual",
            "--ignore-scripts",
            "--package-lock-only",
        ];
        run(root, &args, true);
        app["dependencies"] = json!({"actual":"^1.1.0"});
        assert_eq!(read(root, "package.json"), app);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js adds explicit
// removal requests to updatedTrees even when the dependency is absent.
#[test]
fn removing_an_absent_name_still_normalizes_the_owner_unless_unsaved() {
    for flag in [None, Some("--no-save"), Some("--dry-run")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let mut app = json!({"name":"app","dependencies":{"actual":"*"}});
        app["devDependencies"] = json!({});
        manifest(root, app.clone());
        let mut args = vec!["uninstall", "missing", "--package-lock-only"];
        args.extend(flag);
        run(root, &args, true);
        if flag.is_none() {
            app.as_object_mut().unwrap().shift_remove("devDependencies");
            let lock = read(root, "package-lock.json");
            assert_eq!(lock["packages"][""]["devDependencies"], json!({}));
        } else {
            assert!(!root.join("package-lock.json").exists());
        }
        assert_eq!(read(root, "package.json"), app);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js and
// reify.js updateNodes: only inferred adds narrow the compatibility copy.
#[test]
fn install_optional_lock_copy_follows_explicit_or_inferred_save_type() {
    for (spec, explicit, prior, saved, copy) in [
        ("actual", true, "latest", "^1.1.0", "latest"),
        ("actual", true, "^1.0.0", "^1.1.0", "^1.0.0"),
        ("actual@1", true, "^1.0.0", "^1.1.0", "1"),
        ("actual@latest", true, "^1.0.0", "^1.1.0", "1.1.0"),
        ("actual", false, "^1.0.0", "^1.1.0", "^1.1.0"),
        ("actual@1", false, "^1.0.0", "^1.1.0", "^1.1.0"),
        ("actual@1.0.0", false, "^1.0.0", "^1.0.0", "^1.0.0"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        registry(root, "actual");
        let app = json!({"name":"app","optionalDependencies":{"actual":prior}});
        manifest(root, app);
        let mut args = vec!["install", spec, "--package-lock-only"];
        if explicit {
            args.push("--save-optional");
        }
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        let owner = &lock["packages"][""];
        assert!(pkg.get("dependencies").is_none());
        assert_eq!(pkg["optionalDependencies"]["actual"], saved);
        assert_eq!(owner["optionalDependencies"]["actual"], saved);
        assert_eq!(owner["dependencies"]["actual"], copy);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js updates
// optional peers for local requests as well as registry packages.
#[test]
fn local_install_keeps_the_edited_peer_policy_only_in_the_lock() {
    for (flag, section, policy) in [
        (Some("--save-prod"), "dependencies", json!(null)),
        (Some("--save-optional"), "optionalDependencies", json!(null)),
        (Some("--save-peer"), "peerDependencies", json!(false)),
        (None, "peerDependencies", json!(true)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({
            "name":"app",
            "peerDependencies":{"actual":"*"},
            "peerDependenciesMeta":{"actual":{"optional":true}}
        });
        manifest(root, app);
        let lib = json!({"name":"actual","version":"1.1.0"});
        manifest(&root.join("lib"), lib);
        let mut args = vec!["install", "./lib", "--package-lock-only"];
        args.extend(flag);
        run(root, &args, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        let owner = &lock["packages"][""];
        let meta = "peerDependenciesMeta";
        assert_eq!(pkg[section]["actual"], "file:lib");
        assert_eq!(owner[section]["actual"], "file:lib");
        assert_eq!(pkg[meta]["actual"]["optional"], true);
        assert_eq!(owner[meta]["actual"]["optional"], policy);
    }
}

// npm/cli 7acc3775 init.js execCreate and build-ideal-tree.js parse
// user requests with npm-package-arg before editing any package files.
#[test]
fn invalid_package_requests_keep_their_codes_and_leave_the_project_untouched() {
    let cases = [
        ("demo@a b", "EINVALIDTAGNAME", "Invalid tag name"),
        ("bad?@1", "EINVALIDPACKAGENAME", "Invalid package name"),
        (
            "demo@unknown://name",
            "EUNSUPPORTEDPROTOCOL",
            "Unsupported URL Type",
        ),
    ];
    for command in ["install", "update", "uninstall", "init"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({"name":"app","version":"1.0.0"});
        manifest(root, app.clone());
        for (spec, code, prefix) in cases {
            let args = [command, "--silent", "--json", "--", spec];
            let out = run(root, &args, false);
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let error = &report["error"];
            assert_eq!(error["code"], code, "{args:?} {error}");
            let summary = error["summary"].as_str().unwrap();
            assert!(summary.starts_with(prefix), "{summary}");
            assert_eq!(error["detail"], "");
            assert_eq!(read(root, "package.json"), app);
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules").exists());
        }
    }
}

// npm/cli 7acc3775 lib/commands/install.js checks npm@ requests before
// the normal global add batch. Both paths preserve package-arg codes.
#[test]
fn invalid_global_requests_report_the_parse_error_before_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("dest");
    let lib = root.join("lib");
    let pkg = json!({"name":"example","version":"1.0.0","bin":{"example":"run.cjs"}});
    manifest(&lib, pkg.clone());
    fs::write(lib.join("run.cjs"), "#!/usr/bin/env node\n").unwrap();
    for (spec, code) in [
        ("demo@a b", "EINVALIDTAGNAME"),
        ("npm@a b", "EINVALIDTAGNAME"),
        ("bad?@1", "EINVALIDPACKAGENAME"),
        ("demo@unknown://name", "EUNSUPPORTEDPROTOCOL"),
    ] {
        let args = [
            "install",
            "--global",
            "--prefix",
            prefix.to_str().unwrap(),
            "--json",
            "--silent",
            "--ignore-scripts",
            "./lib",
            spec,
        ];
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], code, "{spec} {report}");
        assert!(!global_modules(&prefix).join("example").exists());
        assert!(!prefix.join("bin/example").exists());
        assert!(!prefix.join("example.cmd").exists());
        assert_eq!(read(&lib, "package.json"), pkg);
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js "npm i -g npm engines
// check failure" precedes ordinary usage and Arborist lockfile errors.
#[test]
fn global_npm_preflight_precedes_operand_and_lockfile_checks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let base = ["install", "-g", "--prefix", prefix.to_str().unwrap()];
    seed_registry(root, "npm", json!({"engines":{"npm":">=12"}}));
    for (spec, flag, expected) in [
        ("npm", "--package-lock-only", "EBADENGINE"),
        ("npm@1.0.0", "", "EBADENGINE"),
        ("npm@a b", "--package-lock-only", "EINVALIDTAGNAME"),
        ("demo@a b", "--package-lock-only", "ESHRINKWRAPGLOBAL"),
    ] {
        let mut args = base.to_vec();
        args.extend([spec, flag]);
        let out = run(root, &args, false);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "{args:?} {err}");
        assert!(!global_modules(&prefix).join("npm").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js and update.js validate
// positional requests in Arborist. A lone dash is not a CLI switch.
#[test]
fn lone_dash_is_validated_as_an_edit_request_in_both_scopes() {
    let tmp = removal(true);
    let root = tmp.path();
    let manifest = fs::read(root.join("package.json")).unwrap();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let prefix = root.join("global");
    for (cmd, code, hint) in [
        ("rm", "ERMARGS", "mod rm <pkg>"),
        ("up", "EUPDATEARGS", "mod update undefined"),
    ] {
        for global in [false, true] {
            let mut args = vec![cmd, "--silent", "--json"];
            if global {
                args.extend(["-g", "--prefix", prefix.to_str().unwrap()]);
            }
            args.push("-");
            let out = run(root, &args, false);
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let error = &report["error"];
            assert_eq!(error["code"], code, "{args:?} {error}");
            assert!(error["summary"].as_str().unwrap().ends_with(hint));
        }
    }
    assert_eq!(fs::read(root.join("package.json")).unwrap(), manifest);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(root.join("node_modules/a/package.json").is_file());
    assert!(!global_modules(&prefix).exists());
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js and
// reify.js updateNodes keep the optional compatibility copy on its owner.
#[test]
fn optional_lock_copy_is_scoped_to_the_edited_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    registry(root, "actual");
    manifest(root, json!({"name":"app","workspaces":["packages/*"]}));
    let member = root.join("packages/x");
    manifest(
        &member,
        json!({"name":"x","version":"1.0.0","optionalDependencies":{"actual":"^1.0.0"}}),
    );
    let sibling = root.join("packages/y");
    manifest(
        &sibling,
        json!({"name":"y","version":"1.0.0","optionalDependencies":{"actual":"^1.0.0"}}),
    );
    let prior = fs::read(sibling.join("package.json")).unwrap();
    let original = fs::read(member.join("package.json")).unwrap();
    let args = ["i", "actual@1", "-w", "x", "-O", "--package-lock-only"];
    for flag in ["--no-save", "--dry-run"] {
        let mut preview = args.to_vec();
        preview.push(flag);
        run(root, &preview, true);
        assert!(!root.join("package-lock.json").exists());
        assert_eq!(fs::read(member.join("package.json")).unwrap(), original);
        assert_eq!(fs::read(sibling.join("package.json")).unwrap(), prior);
    }
    run(root, &args, true);
    let pkg = read(&member, "package.json");
    assert!(pkg.get("dependencies").is_none());
    assert_eq!(pkg["optionalDependencies"]["actual"], "^1.1.0");
    let lock = read(root, "package-lock.json");
    assert!(lock["packages"][""].get("dependencies").is_none());
    let owner = &lock["packages"]["packages/x"];
    assert_eq!(owner["dependencies"]["actual"], "1");
    assert_eq!(owner["optionalDependencies"]["actual"], "^1.1.0");
    let untouched = &lock["packages"]["packages/y"];
    assert!(untouched.get("dependencies").is_none());
    assert_eq!(untouched["optionalDependencies"]["actual"], "^1.0.0");
    assert_eq!(fs::read(sibling.join("package.json")).unwrap(), prior);
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 test/lib/utils/reify-output.js "single package",
// "no message when funding config is false" and "no output when silent".
#[test]
fn lock_only_reports_funding_without_installing_or_requiring_save() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","dependencies":{"lib":"file:lib"}});
    manifest(root, app);
    manifest(
        &root.join("lib"),
        json!({"name":"lib","version":"1.0.0","funding":"https://example.invalid/lib"}),
    );
    for save in ["--no-save", "--save"] {
        for enabled in [true, false] {
            let fund = if enabled { "--fund" } else { "--no-fund" };
            let mut args = vec!["i", "--no-audit", "--package-lock-only", save, fund];
            let out = run(root, &args, true);
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.contains("up to date in "), "{text}");
            assert_eq!(text.contains("1 package is looking for funding"), enabled);
            args.push("--json");
            let out = run(root, &args, true);
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body["added"], 0);
            assert_eq!(body["funding"], u8::from(enabled));
            args.push("--silent");
            assert!(run(root, &args, true).stdout.is_empty());
            assert!(!root.join("node_modules").exists());
            assert_eq!(root.join("package-lock.json").exists(), save == "--save");
        }
    }
}

// npm/cli 7acc3775 test/lib/utils/reify-output.js "no message when
// installing globally" suppresses the text hint only. JSON keeps the count.
#[test]
fn global_json_counts_funding_for_the_requested_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    fs::create_dir_all(global_modules(&prefix)).unwrap();
    let path = prefix.to_str().unwrap();
    let funding = "https://example.invalid/package";
    seed_registry(root, "leaf", json!({"funding":funding}));
    seed_registry(
        root,
        "actual",
        json!({"funding":funding,"dependencies":{"leaf":"1"}}),
    );
    for (flag, dry, count) in [
        ("--no-fund", true, 0),
        ("--fund", true, 2),
        ("--fund", false, 2),
    ] {
        let mut args = vec!["install", "-g", "--prefix", path, "actual", flag];
        args.extend(["--ignore-scripts", "--json"]);
        if dry {
            args.push("--dry-run");
        }
        let out = run(root, &args, true);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["funding"], count, "{body}");
    }
}

// npm/cli 7acc3775 test/lib/utils/reify-output.js "prints dedupe difference
// on dry-run" also applies to the global install report.
#[test]
fn global_preview_colors_only_the_action_label() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"project","version":"1.0.0"}));
    let prefix = root.join("global");
    let path = prefix.to_str().unwrap();
    fs::create_dir_all(global_modules(&prefix)).unwrap();
    let green = "\x1b[32madd\x1b[39m";
    let cases = [("--color=always", green), ("--no-color", "add")];
    for (flag, label) in cases {
        let args = ["i", "-g", "--prefix", path, "--dry-run", flag];
        let out = run(root, &args, true);
        let text = String::from_utf8(out.stdout).unwrap();
        let line = format!("{label} project 1.0.0");
        assert!(text.lines().any(|s| s == line), "{text:?}");
        assert!(!global_modules(&prefix).join("project").exists());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// places requests by English edge name, with a single node for each slot.
#[test]
fn global_directory_preview_deduplicates_and_orders_the_same_diff_as_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    for name in ["a-a", "z", "a_a", "a.b"] {
        manifest(&root.join(name), json!({"name":name,"version":"1.0.0"}));
    }
    for dry in [true, false] {
        let path = prefix.to_str().unwrap();
        let mut args = vec!["install", "-g", "--prefix", path, "--json"];
        if dry {
            args.push("--dry-run");
        }
        args.extend(["./a-a", "./z", "./a_a", "./a.b", "./z"]);
        let out = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 4);
        let expected = ["z", "a.b", "a-a", "a_a"];
        for (index, name) in expected.into_iter().enumerate() {
            assert_eq!(report["add"][index]["name"], name);
            assert_eq!(modules.join(name).is_symlink(), !dry);
        }
    }
}

#[test]
fn global_directory_platform_checks_precede_publication() {
    // npm/cli 7acc3775 Arborist #buildDeps resolves all inputs before
    // #checkEngineAndPlatform, including in dry-run mode.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    manifest(root, json!({"name":"owner"}));
    manifest(&root.join("a"), json!({"name":"a","version":"1.0.0"}));
    manifest(
        &root.join("b"),
        json!({"name":"b","version":"1.0.0","os":["impossible"]}),
    );
    let install = |args: &[&str], ok| {
        let mut flags = vec!["install", "-g", "--prefix", prefix.to_str().unwrap()];
        flags.extend_from_slice(args);
        run(root, &flags, ok)
    };
    for dry in ["--dry-run", "--no-dry-run"] {
        let plain = install(&[dry, "./a", "./b"], false);
        let text = String::from_utf8_lossy(&plain.stderr);
        assert!(text.contains("EBADPLATFORM"), "{text}");
        assert!(!modules.join("a").exists());
        assert!(!modules.join("b").exists());
        // npm/cli lib/utils/error-message.js keeps notsup labels on
        // stderr and separates the unlabelled summary and detail in JSON.
        let out = install(&[dry, "--json", "./a", "./b"], false);
        let err = String::from_utf8_lossy(&out.stderr);
        let os = modpkg_npm_install_checks::Environment::current().os;
        let expected = json!({"os":"impossible"});
        let current = json!({"os":os});
        let wanted = format!("wanted {expected} (current: {current})");
        let summary = format!("Unsupported platform for b@1.0.0: {wanted}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = json!({
            "code":"EBADPLATFORM",
            "summary":summary,
            "detail":format!("Valid os:  impossible\nActual os: {os}")
        });
        assert_eq!(report["error"], error);
        assert!(err.contains("mod error code EBADPLATFORM"), "{err}");
        let actual = format!("Actual os: {os}");
        for line in [summary.as_str(), "Valid os:  impossible", &actual] {
            let labeled = format!("mod error notsup {line}");
            assert!(err.contains(&labeled), "{err}");
        }
        assert!(!modules.join("a").exists());
        assert!(!modules.join("b").exists());
        let out = install(&[dry, "./b", "./missing"], false);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("ENOENT"), "{err}");
        assert!(!err.contains("EBADPLATFORM"), "{err}");
    }
    install(&["--force", "./a", "./b"], true);
    assert!(modules.join("a/package.json").is_file());
    assert!(modules.join("b/package.json").is_file());
}

#[test]
fn omitted_registry_urls_apply_to_the_hidden_lock_without_changing_ci_input() {
    // npm/cli 7acc3775 reify.js commits the ideal metadata to the hidden
    // lock too. npm ci still reads the resolved URL from the public lock.
    for cmd in ["install", "ci"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"app","dependencies":{"alpha":"1.1.0"}});
        manifest(root, pkg);
        seed_registry(root, "alpha", json!({}));
        let public = root.join("package-lock.json");
        let before = if cmd == "ci" {
            run(root, &["install", "--ignore-scripts"], true);
            let lock = read(root, "package-lock.json");
            assert!(lock["packages"]["node_modules/alpha"]["resolved"].is_string());
            Some(fs::read(&public).unwrap())
        } else {
            None
        };
        let args = [cmd, "--ignore-scripts", "--omit-lockfile-registry-resolved"];
        run(root, &args, true);
        let hidden = read(root, "node_modules/.package-lock.json");
        let entry = &hidden["packages"]["node_modules/alpha"];
        assert!(entry.get("resolved").is_none(), "{hidden}");
        assert!(entry["integrity"].is_string());
        assert_eq!(entry["version"], "1.1.0");
        if let Some(original) = before {
            assert_eq!(fs::read(&public).unwrap(), original);
        } else {
            let lock = read(root, "package-lock.json");
            let entry = &lock["packages"]["node_modules/alpha"];
            assert!(entry.get("resolved").is_none(), "{lock}");
        }
    }
}

// npm/cli 7acc3775 Arborist reify.js saves the hidden ideal tree even
// with packageLockOnly and save=false. Preserve installed payloads.
#[test]
fn lock_only_refreshes_existing_modules_without_installing_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::write(modules.join("sentinel"), "keep").unwrap();
    let hidden = modules.join(".package-lock.json");
    fs::write(&hidden, "{}").unwrap();
    manifest(
        root,
        json!({"name":"app","version":"1.0.0","dependencies":{"lib":"file:lib"}}),
    );
    manifest(&root.join("lib"), json!({"name":"lib","version":"1.0.0"}));
    for flag in [
        "--dry-run",
        "--no-save",
        "--save",
        "--install-strategy=linked",
    ] {
        run(
            root,
            &["install", "--package-lock-only", "--ignore-scripts", flag],
            true,
        );
        assert_eq!(
            fs::read_to_string(modules.join("sentinel")).unwrap(),
            "keep"
        );
        assert!(!modules.join("lib").exists());
        assert!(!modules.join(".store").exists());
        let saved = matches!(flag, "--save" | "--install-strategy=linked");
        assert_eq!(root.join("package-lock.json").exists(), saved);
        if flag == "--dry-run" {
            assert_eq!(fs::read_to_string(&hidden).unwrap(), "{}");
            continue;
        }
        let cache = read(root, "node_modules/.package-lock.json");
        assert_eq!(cache.get("name").is_some(), flag == "--save");
        assert_eq!(cache["lockfileVersion"], 3);
        assert!(cache["packages"].get("").is_none());
        assert_eq!(cache["packages"]["lib"]["version"], "1.0.0");
        assert_eq!(cache["packages"]["node_modules/lib"]["link"], true);
    }
}

// npm/cli 7acc3775 reify.js retrieveUpdatedNodes and updateNodes.
// The root workspace edge is a file: request. A member's exact incoming
// semver pin, in contrast, suppresses updates for the same provider.
#[test]
fn update_save_follows_workspace_targets_and_respects_consumer_pins() {
    for pin in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({
            "name":"root","version":"1.0.0","workspaces":["a","b"],
            "dependencies":{"a":"*"}
        });
        manifest(root, app);
        manifest(&root.join("a"), json!({"name":"a","version":"1.0.1"}));
        let requested = if pin { "1.0.1" } else { "^1.0.0" };
        let member = json!({"name":"b","version":"1.0.1","dependencies":{"a":requested}});
        manifest(&root.join("b"), member);
        run(
            root,
            &["update", "a", "--save", "--package-lock-only"],
            true,
        );
        let host = if pin { "*" } else { "^1.0.1" };
        let consumer = if pin { requested } else { "^1.0.1" };
        let lock = read(root, "package-lock.json");
        let packages = &lock["packages"];
        assert_eq!(read(root, "package.json")["dependencies"]["a"], host);
        assert_eq!(read(root, "b/package.json")["dependencies"]["a"], consumer);
        assert_eq!(packages[""]["dependencies"]["a"], host);
        assert_eq!(packages["b"]["dependencies"]["a"], consumer);
        assert_eq!(packages["node_modules/a"]["resolved"], "a");
        assert_eq!(packages["node_modules/a"]["link"], true);
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 reify.js updateNodes uses the requested save section
// even for an automatic workspace edge absent from the root manifest.
#[test]
fn update_save_type_can_record_automatic_members_only_in_existing_sections() {
    for field in ["--save-dev", "--save-prod", "--save-exact"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({
            "name":"root","version":"1.0.0","workspaces":["a","b"],
            "devDependencies":{"b":"*"}
        });
        manifest(root, app.clone());
        for name in ["a", "b"] {
            manifest(&root.join(name), json!({"name":name,"version":"1.0.1"}));
        }
        let mut args = vec!["update", "--save", "--package-lock-only", field];
        if field != "--save-exact" {
            args.push("a");
        }
        let ok = field != "--save-prod";
        let out = run(root, &args, ok);
        if !ok {
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(error.contains("Cannot set properties of undefined (setting 'a')"));
            assert_eq!(read(root, "package.json"), app);
            assert!(!root.join("package-lock.json").exists());
            continue;
        }
        let expected = if field == "--save-dev" {
            json!({"a":"^1.0.1","b":"*"})
        } else {
            json!({"b":"1.0.1"})
        };
        let lock = read(root, "package-lock.json");
        assert_eq!(read(root, "package.json")["devDependencies"], expected);
        assert_eq!(lock["packages"][""]["devDependencies"], expected);
        assert_eq!(lock["packages"]["node_modules/a"]["resolved"], "a");
    }
}

// npm/cli 7acc3775 reify.js updateNodes uses '*' when the workspace has
// no version. Automatic edges also participate in updatedTrees.
#[test]
fn update_save_normalizes_workspace_owners_without_adding_implicit_dependencies() {
    for declared in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut app = json!({
            "name":"root","workspaces":["a","b","c"],
            "dependencies":{"c":"*","b":"*"},"devDependencies":{}
        });
        if declared {
            app["dependencies"]["a"] = "^1.0.0".into();
        }
        manifest(root, app);
        for name in ["a", "b", "c"] {
            manifest(&root.join(name), json!({"name":name}));
        }
        run(
            root,
            &["update", "a", "--save", "--package-lock-only"],
            true,
        );
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        let deps = pkg["dependencies"].as_object().unwrap();
        assert_eq!(
            deps.keys().next().unwrap(),
            if declared { "a" } else { "b" }
        );
        assert_eq!(
            deps.get("a").and_then(|v| v.as_str()),
            declared.then_some("*")
        );
        assert!(pkg.get("devDependencies").is_none());
        assert_eq!(lock["packages"][""]["dependencies"], pkg["dependencies"]);
        assert_eq!(lock["packages"]["node_modules/a"]["resolved"], "a");
    }
}

// npm/cli 7acc3775 reify.js updateNodes saves ordinary directories as
// relative file: paths. It uses a release range only for workspace links.
#[test]
fn update_save_normalizes_in_project_directory_paths_without_editing_sources() {
    for raw in ["./lib", "file:./lib", "file:lib"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({"name":"root","dependencies":{"lib":raw},"devDependencies":{}});
        manifest(root, app.clone());
        let source = json!({"name":"lib","version":"1.0.1"});
        manifest(&root.join("lib"), source.clone());
        run(root, &["update", "lib", "--package-lock-only"], true);
        assert_eq!(read(root, "package.json"), app);
        let flags = ["update", "lib", "--save", "--package-lock-only"];
        run(root, &flags, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        assert_eq!(pkg["dependencies"]["lib"], "file:lib");
        assert!(pkg.get("devDependencies").is_none());
        assert_eq!(lock["packages"][""]["dependencies"]["lib"], "file:lib");
        assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "lib");
        assert_eq!(read(root, "lib/package.json"), source);
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 reify.js updateNodes uses the same file: spelling for
// local tarballs as for directories, preserving the verified archive pin.
#[test]
fn update_save_preserves_the_archive_digest_when_normalizing_its_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("lib"), json!({"name":"lib","version":"1.0.1"}));
    run(root, &["pack", "./lib", "--ignore-scripts"], true);
    let archive = root.join("lib-1.0.1.tgz");
    let bytes = fs::read(&archive).unwrap();
    let digest = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    let saved = "file:lib-1.0.1.tgz";
    for raw in ["./lib-1.0.1.tgz", "file:./lib-1.0.1.tgz"] {
        manifest(root, json!({"name":"root","dependencies":{"lib":raw}}));
        let flags = ["update", "lib", "--save", "--package-lock-only"];
        run(root, &flags, true);
        let pkg = read(root, "package.json");
        let lock = read(root, "package-lock.json");
        assert_eq!(pkg["dependencies"]["lib"], saved);
        assert_eq!(lock["packages"][""]["dependencies"]["lib"], saved);
        assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], saved);
        assert_eq!(lock["packages"]["node_modules/lib"]["integrity"], digest);
        assert_eq!(fs::read(&archive).unwrap(), bytes);
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js "preinstall runs before
// reify, post-reify scripts run after". Ordinary engines belong to reify.
#[test]
fn install_checks_engines_on_the_manifest_after_preinstall() {
    for mode in ["clear", "retain", "add", "ignore", "developer"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut pkg = json!({
            "name":"owner","version":"1.0.0","mode":mode,
            "scripts":{"preinstall":"node bootstrap.cjs","postinstall":"node post.cjs"}
        });
        if mode != "add" {
            pkg["engines"] = json!({"npm":"<1"});
        }
        if mode == "developer" {
            pkg["devEngines"] = json!({"runtime":{"name":"node","version":"0.0.1"}});
        }
        manifest(root, pkg);
        fs::write(
            root.join("bootstrap.cjs"),
            r#"const fs = require('fs')
const pkg = require('./package.json')
fs.writeFileSync('before', 'ok')
if (pkg.mode === 'clear') delete pkg.engines
if (pkg.mode === 'add') pkg.engines = {npm: '<1'}
fs.writeFileSync('package.json', JSON.stringify(pkg))"#,
        )
        .unwrap();
        fs::write(
            root.join("post.cjs"),
            "require('fs').writeFileSync('after','ok')",
        )
        .unwrap();
        let mut args = vec!["install", "--engine-strict", "--package-lock-only"];
        if mode == "ignore" {
            args.push("--ignore-scripts");
        }
        let success = mode == "clear";
        let out = run(root, &args, success);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let skipped = matches!(mode, "ignore" | "developer");
        assert_eq!(root.join("before").is_file(), !skipped, "{mode}: {out:?}");
        assert_eq!(root.join("after").is_file(), success);
        assert_eq!(root.join("package-lock.json").is_file(), success);
        assert_eq!(stderr.contains("EBADDEVENGINES"), mode == "developer");
        assert_eq!(
            stderr.contains("EBADENGINE"),
            !success && mode != "developer"
        );
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #buildDeps runs before
// #checkEngineAndPlatform. Preserve the archive error through the CLI.
#[test]
fn bad_dependency_archive_precedes_the_root_engine_check() {
    for command in ["install", "update", "uninstall"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({
            "name":"root","version":"1.0.0","engines":{"npm":"<1"},
            "dependencies":{"lib":"file:broken.tgz"}
        });
        manifest(root, app.clone());
        fs::write(root.join("broken.tgz"), "invalid").unwrap();
        let mut args = vec![
            command,
            "--engine-strict",
            "--ignore-scripts",
            "--package-lock-only",
            "--json",
        ];
        if command == "uninstall" {
            args.push("other");
        }
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let expected = json!({
            "code":"TAR_BAD_ARCHIVE",
            "summary":"TAR_BAD_ARCHIVE: Unrecognized archive format",
            "detail":""
        });
        assert_eq!(report["error"], expected, "{command}: {out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
        assert_eq!(read(root, "package.json"), app);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 install.js and update.js call
// strict-allow-scripts-preflight.js even when no physical diff is planned.
#[test]
fn previews_check_install_scripts_before_writing_project_files() {
    for action in ["install", "update"] {
        for mode in ["--dry-run", "--package-lock-only"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let owner = json!({"name":"root","dependencies":{"lib":"file:lib"}});
            let lib = json!({
                "name":"lib","version":"1.0.0",
                "scripts":{"install":"echo fixture"}
            });
            manifest(root, owner.clone());
            manifest(&root.join("lib"), lib.clone());
            let mut args = vec![action, mode, "--strict-allow-scripts", "--json"];
            let out = run(root, &args, false);
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body["error"]["code"], "ESTRICTALLOWSCRIPTS");
            let summary = body["error"]["summary"].as_str().unwrap();
            assert!(
                summary.contains("lib@1.0.0 (install: echo fixture)"),
                "{out:?}"
            );
            assert_eq!(read(root, "package.json"), owner);
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules").exists());
            args.push("--ignore-scripts");
            run(root, &args, true);
            let saved = mode == "--package-lock-only";
            assert_eq!(root.join("package-lock.json").exists(), saved);
            assert_eq!(read(root, "lib/package.json"), lib);
            assert!(!root.join("node_modules").exists());
        }
    }
}

// npm/cli 7acc3775 node-tar parse.js MAYBEEND reports the padded body
// length and the buffered bytes even when package.json cannot be read.
#[test]
fn truncated_local_archive_keeps_the_tar_diagnostic_in_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"dependencies":{"lib":"file:broken.tgz"}}));
    // A V7 header declaring 1025 bytes, followed by just 16 of them.
    let mut bytes = [0u8; 512 + 16];
    bytes[..20].copy_from_slice(b"package/package.json");
    bytes[100..107].copy_from_slice(b"0000644");
    bytes[124..135].copy_from_slice(b"00000002001");
    bytes[148..156].fill(b' ');
    bytes[156] = b'0';
    let sum: u32 = bytes[..512].iter().copied().map(u32::from).sum();
    bytes[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    fs::write(root.join("broken.tgz"), bytes).unwrap();
    let args = [
        "install",
        "--package-lock-only",
        "--ignore-scripts",
        "--json",
    ];
    let out = run(root, &args, false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let reason = "Truncated input (needed 1536 more bytes, only 16 available)";
    let expected = json!({
        "code":"TAR_BAD_ARCHIVE",
        "summary":format!("TAR_BAD_ARCHIVE: {reason}"),
        "detail":""
    });
    assert_eq!(report["error"], expected, "{out:?}");
    assert_eq!(fs::read(root.join("broken.tgz")).unwrap(), bytes);
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 lib/utils/strict-allow-scripts-preflight.js uses
// global remediation and honors explicit policy even on a dry run.
#[test]
fn global_preview_checks_script_policy_without_installing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    registry(root, "canvas");
    let args = [
        "install",
        "-g",
        "--prefix",
        prefix.to_str().unwrap(),
        "--dry-run",
        "--strict-allow-scripts",
        "--json",
        "canvas",
    ];
    let out = run(root, &args, false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ESTRICTALLOWSCRIPTS");
    let summary = report["error"]["summary"].as_str().unwrap();
    assert!(summary.contains("canvas@1.1.0 (postinstall: node hook.js)"));
    assert!(summary.contains("Allow them with `--allow-scripts`"));
    assert!(!modules.join("canvas").exists());
    for option in ["--ignore-scripts", "--allow-scripts=canvas"] {
        let mut approved = args.to_vec();
        approved.push(option);
        let out = run(root, &approved, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 1);
        assert!(!modules.join("canvas").exists());
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #checkEngineAndPlatform runs
// before ci.js starts the owner preinstall and independently of diffTrees.
#[test]
fn lock_only_previews_validate_dependencies_before_ci_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({
        "name":"app","dependencies":{"lib":"file:lib"},
        "scripts":{"preinstall":"node marker.js"}
    });
    let lib = json!({"name":"lib","version":"1.0.0","engines":{"npm":"<1"}});
    manifest(root, app);
    manifest(&root.join("lib"), lib);
    let marker = "require('fs').writeFileSync('ran','yes')";
    fs::write(root.join("marker.js"), marker).unwrap();
    let prepare = ["install", "--package-lock-only", "--ignore-scripts"];
    run(root, &prepare, true);
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for action in ["ci", "install", "update"] {
        let mut args = vec![
            action,
            "--engine-strict",
            "--dry-run",
            "--package-lock-only",
        ];
        // Bare install runs preinstall before dependency resolution.
        if action != "ci" {
            args.push("--ignore-scripts");
        }
        let out = run(root, &args, false);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("EBADENGINE"), "{out:?}");
        assert!(!root.join("ran").exists());
        assert!(!root.join("node_modules").exists());
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    }
}

fn assert_engine_failure(root: &Path, id: &str, required: &str) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_registry", "https://registry.invalid/")
        .env("MODPKG_LAUNCHER_NODE_VERSION", "v22.1.0")
        .args(["install", "--engine-strict", "--ignore-scripts"])
        .args(["--offline", "--json", "--package-lock-only"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let reason = format!("Not compatible with your version of node/npm: {id}");
    let actual = r#"Actual:   {"node":"v22.1.0","npm":"12.2.3"}"#;
    let expected = json!({
        "code":"EBADENGINE",
        "summary":format!("Unsupported engine\n{reason}"),
        "detail":format!("{reason}\n{required}\n{actual}")
    });
    assert_eq!(report["error"], expected);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("mod error code EBADENGINE"));
    assert!(stderr.contains(&format!("mod error engine {reason}")));
    assert!(stderr.contains(&format!("mod error notsup {actual}")));
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 lib/utils/error-message.js EBADENGINE. The package
// identifier is undefined when normalization cannot form name@version.
#[test]
fn strict_owner_engines_report_required_and_running_versions() {
    for (version, id) in [(Some("1.0.0"), "app@1.0.0"), (None, "undefined")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut app = json!({"name":"app","engines":{"npm":"<1"}});
        if let Some(version) = version {
            app["version"] = json!(version);
        }
        manifest(root, app);
        assert_engine_failure(root, id, r#"Required: {"npm":"<1"}"#);
    }
}

// npm/cli 7acc3775 lib/utils/error-message.js retains the dependency
// identity on errors returned by Arborist's #checkEngineAndPlatform.
#[test]
fn strict_dependency_engine_error_names_the_provider_in_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"app","dependencies":{"alpha":"1.1.0"}}));
    seed_registry(root, "alpha", json!({"engines":{"node":"<1"}}));
    assert_engine_failure(root, "alpha@1.1.0", r#"Required: {"node":"<1"}"#);
}

// npm/cli 7acc3775 npm.js checkDevEngines precedes install.js preinstall.
// build-ideal-tree.js sees the new devEngines and skips ordinary engines.
#[test]
fn developer_requirements_generated_by_preinstall_apply_on_the_next_command() {
    for action in ["warn", "error"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({
            "name":"app","version":"1.0.0","engines":{"npm":"<1"},"action":action,
            "scripts":{"preinstall":"node bootstrap.cjs"}
        });
        manifest(root, app);
        fs::write(
            root.join("bootstrap.cjs"),
            r#"const fs = require('fs')
const pkg = require('./package.json')
fs.appendFileSync('runs', 'x')
pkg.devEngines = {runtime: {name: 'node', version: '0.0.1', onFail: pkg.action}}
fs.writeFileSync('package.json', JSON.stringify(pkg))"#,
        )
        .unwrap();
        let args = ["install", "--engine-strict", "--package-lock-only"];
        let first = run(root, &args, true);
        let stderr = String::from_utf8_lossy(&first.stderr);
        assert!(!stderr.contains("EBADDEVENGINES"), "{stderr}");
        assert!(!stderr.contains("EBADENGINE"), "{stderr}");
        assert_eq!(fs::read(root.join("runs")).unwrap(), b"x");
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        let warn = action == "warn";
        let second = run(root, &args, warn);
        let stderr = String::from_utf8_lossy(&second.stderr);
        assert!(stderr.contains("EBADDEVENGINES"), "{stderr}");
        let expected = if warn { "xx" } else { "x" };
        assert_eq!(fs::read_to_string(root.join("runs")).unwrap(), expected);
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    }
}

// npm/cli 7acc3775 reify-finish.js checks allowScripts even when the
// physical diff is skipped. The report describes the target, not its link.
#[test]
fn previews_report_unreviewed_scripts_without_running_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"owner","dependencies":{"lib":"file:lib"}});
    let lib = json!({
        "name":"lib","version":"1.0.0",
        "scripts":{"install":"node marker.js"}
    });
    manifest(root, app);
    manifest(&root.join("lib"), lib);
    let marker = root.join("lib/marker.js");
    fs::write(marker, "require('fs').writeFileSync('ran','yes')").unwrap();
    for mode in ["--dry-run", "--package-lock-only"] {
        let out = run(root, &["install", mode, "--json"], true);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let entries = body["unreviewedScripts"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["name"], "lib");
        assert_eq!(entries[0]["version"], "1.0.0");
        assert_eq!(entries[0]["scripts"], json!({"install":"node marker.js"}));
        let path = Path::new(entries[0]["path"].as_str().unwrap());
        let target = root.join("lib").canonicalize().unwrap();
        assert_eq!(path.canonicalize().unwrap(), target);
        let ignored = ["install", mode, "--ignore-scripts", "--json"];
        let out = run(root, &ignored, true);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(body.get("unreviewedScripts").is_none());
        let out = run(root, &["install", mode], true);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let header = "warn install-scripts 1 package had install scripts blocked";
        assert_eq!(stderr.matches(header).count(), 1, "{stderr}");
        let script = "lib@1.0.0 (install: node marker.js)";
        assert_eq!(stderr.matches(script).count(), 1, "{stderr}");
        assert!(!root.join("lib/ran").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 reify-finish.js and reify-output.js emit the final
// installation path for global packages, including previews.
#[test]
fn global_unreviewed_script_details_use_the_published_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    registry(root, "canvas");
    for dry in [true, false] {
        let path = prefix.to_str().unwrap();
        let mut args = vec!["install", "-g", "--prefix", path, "--json", "canvas"];
        if dry {
            args.push("--dry-run");
        }
        let out = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let expected = json!([{
            "name":"canvas","version":"1.1.0","path":modules.join("canvas"),
            "scripts":{"postinstall":"node hook.js"}
        }]);
        assert_eq!(report["unreviewedScripts"], expected);
        assert_eq!(modules.join("canvas/package.json").is_file(), !dry);
        assert!(!modules.join("canvas/ran").exists());
    }
}

// npm/cli 7acc3775 strict-allow-scripts-preflight.js reviews the target
// of a global directory link. A registry name cannot approve a local path.
#[test]
fn global_directory_review_precedes_the_first_publication() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    manifest(&root.join("a"), json!({"name":"a","version":"1.0.0"}));
    let scripts = json!({"postinstall":"echo fixture","prepare":"echo prepare"});
    let lib = json!({"name":"lib","version":"1.0.0","scripts":scripts});
    manifest(&root.join("lib"), lib.clone());
    let path = prefix.to_str().unwrap();
    let args = ["install", "-g", "--prefix", path, "--json", "./a", "./lib"];
    for dry in ["--dry-run", "--no-dry-run"] {
        let mut request = args.to_vec();
        request.extend([dry, "--strict-allow-scripts", "--allow-scripts=lib"]);
        let out = run(root, &request, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ESTRICTALLOWSCRIPTS");
        let summary = report["error"]["summary"].as_str().unwrap();
        let events = "lib@1.0.0 (postinstall: echo fixture; prepare: echo prepare)";
        assert!(summary.contains(events), "{summary}");
        assert!(!modules.join("a").exists());
        assert!(!modules.join("lib").exists());
    }
    let mut ignored = args.to_vec();
    ignored.extend(["--dry-run", "--strict-allow-scripts", "--ignore-scripts"]);
    let out = run(root, &ignored, true);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(report.get("unreviewedScripts").is_none());
    assert!(!modules.join("a").exists());
    assert!(!modules.join("lib").exists());
    let out = run(root, &args, true);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let entries = report["unreviewedScripts"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["scripts"], scripts);
    let source = Path::new(entries[0]["path"].as_str().unwrap());
    let target = root.join("lib").canonicalize().unwrap();
    assert_eq!(source.canonicalize().unwrap(), target);
    assert_eq!(read(root, "lib/package.json"), lib);
}

// npm/cli 7acc3775 install.js runs strictAllowScriptsPreflight on every
// input before reify. A late local archive must not leave the first link.
#[test]
fn strict_global_archive_review_is_atomic_with_directory_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    manifest(&root.join("a"), json!({"name":"a","version":"1.0.0"}));
    let lib = json!({
        "name":"lib","version":"1.0.0",
        "scripts":{"postinstall":"echo fixture"}
    });
    manifest(&root.join("lib"), lib);
    run(root, &["pack", "./lib", "--ignore-scripts"], true);
    let archive = root.join("lib-1.0.0.tgz");
    let bytes = fs::read(&archive).unwrap();
    for dry in ["--dry-run", "--no-dry-run"] {
        let args = [
            "install",
            "-g",
            "--prefix",
            prefix.to_str().unwrap(),
            "--strict-allow-scripts",
            "--json",
            dry,
            "./a",
            "./lib-1.0.0.tgz",
        ];
        let out = run(root, &args, false);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["code"], "ESTRICTALLOWSCRIPTS");
        let summary = body["error"]["summary"].as_str().unwrap();
        assert!(summary.contains("lib@1.0.0 (postinstall: echo fixture)"));
        assert!(!modules.join("a").exists());
        assert!(!modules.join("lib").exists());
        assert_eq!(fs::read(&archive).unwrap(), bytes);
    }
}

// npm/cli 7acc3775 install.js strictAllowScriptsPreflight sees the complete
// ideal graph before reify, including transitive registry dependencies.
#[test]
fn strict_global_registry_review_precedes_publication_of_earlier_requests() {
    for first in ["./local", "alpha"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        let modules = global_modules(&prefix);
        fs::create_dir_all(&modules).unwrap();
        fs::write(modules.join("keep"), b"unchanged").unwrap();
        manifest(
            &root.join("local"),
            json!({"name":"local","version":"1.0.0"}),
        );
        registry(root, "alpha");
        registry(root, "canvas");
        seed_registry(root, "parent", json!({"dependencies":{"canvas":"1.1.0"}}));
        let args = [
            "install",
            "-g",
            "--prefix",
            prefix.to_str().unwrap(),
            "--strict-allow-scripts",
            "--json",
            first,
            "parent",
        ];
        let out = run(root, &args, false);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["code"], "ESTRICTALLOWSCRIPTS");
        let summary = body["error"]["summary"].as_str().unwrap();
        assert!(summary.contains("canvas@1.1.0 (postinstall: node hook.js)"));
        assert!(!modules.join("local").exists());
        assert!(!modules.join("alpha").exists());
        assert!(!modules.join("parent").exists());
        assert_eq!(fs::read(modules.join("keep")).unwrap(), b"unchanged");
    }
}

// npm/cli 7acc3775 arborist/lib/script-allowed.js resolves file selectors
// from the global tree root. Repeated requests identify just one target.
#[test]
fn global_preview_matches_directory_policy_at_the_global_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    let source = prefix.join("fixture");
    let pkg = json!({
        "name":"lib","version":"1.0.0",
        "scripts":{"prepare":"echo fixture"}
    });
    manifest(&source, pkg.clone());
    let path = source.to_str().unwrap();
    let mut args = vec![
        "install",
        "-g",
        "--prefix",
        prefix.to_str().unwrap(),
        "--dry-run",
        "--json",
        path,
        path,
    ];
    let out = run(root, &args, true);
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let entries = body["unreviewedScripts"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(body["added"], 1);
    args.push("--strict-allow-scripts");
    args.push(if cfg!(windows) {
        "--allow-scripts=file:./fixture"
    } else {
        "--allow-scripts=file:../fixture"
    });
    let out = run(root, &args, true);
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["added"], 1);
    assert!(body.get("unreviewedScripts").is_none());
    assert_eq!(read(&source, "package.json"), pkg);
    assert!(!modules.join("lib").exists());
}

// npm/cli 7acc3775 strict-allow-scripts-preflight.js precedes Arborist's
// diff.js. A lock-only run skips that diff and reports omitted dev scripts,
// whereas an ordinary preview reports the post-diff inventory.
#[test]
fn omitted_scripts_are_reviewed_before_the_physical_diff() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","devDependencies":{"canvas":"1.1.0"}});
    manifest(root, app);
    registry(root, "canvas");
    for action in ["install", "ci"] {
        for mode in ["--package-lock-only", "--dry-run"] {
            let mut args = vec![action, mode, "--omit=dev", "--json"];
            let out = run(root, &args, true);
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body["added"], 0);
            if mode == "--package-lock-only" {
                assert_eq!(body["unreviewedScripts"][0]["name"], "canvas");
            } else {
                assert!(body.get("unreviewedScripts").is_none());
            }
            let lock = fs::read(root.join("package-lock.json")).unwrap();
            args.push("--strict-allow-scripts");
            let out = run(root, &args, false);
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body["error"]["code"], "ESTRICTALLOWSCRIPTS");
            assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
            assert!(!root.join("node_modules/canvas").exists());
        }
    }
}

// npm/cli 7acc3775 strict-allow-scripts-preflight.js reuses the ideal
// tree. Reviewing scripts must not repeat the dependency engine warning.
#[test]
fn strict_script_review_reports_each_engine_warning_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"app","dependencies":{"alpha":"1.1.0"}}));
    seed_registry(root, "alpha", json!({"engines":{"npm":"<1"}}));
    for action in ["install", "ci"] {
        for mode in ["--package-lock-only", "--dry-run", "--no-dry-run"] {
            let args = [action, mode, "--strict-allow-scripts", "--no-audit"];
            let out = run(root, &args, true);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let warnings = stderr.matches("warn EBADENGINE").count();
            assert_eq!(warnings, 1, "{args:?}: {stderr}");
        }
    }
}

// npm/cli 7acc3775 install.js calls reifyFinish only after postinstall.
// Unreviewed-script warnings are part of that successful finish.
#[test]
fn failed_owner_postinstall_does_not_print_script_review_or_success() {
    for mode in ["--package-lock-only", "--dry-run", "--no-dry-run"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = json!({
            "name":"app","version":"1.0.0","dependencies":{"lib":"file:lib"},
            "scripts":{"postinstall":"node fail.js"}
        });
        let lib = json!({
            "name":"lib","version":"1.0.0",
            "scripts":{"install":"echo fixture"}
        });
        manifest(root, app);
        manifest(&root.join("lib"), lib);
        fs::write(root.join("fail.js"), "process.exitCode = 8").unwrap();
        let out = run(root, &["install", mode, "--no-audit"], false);
        assert_eq!(out.status.code(), Some(8), "{mode}: {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(!stderr.contains("warn install-scripts"), "{stderr}");
        assert!(!stdout.contains("up to date"), "{stdout}");
        assert!(!stdout.contains("added 1 package"), "{stdout}");
        let saved = mode != "--dry-run";
        assert_eq!(root.join("package-lock.json").is_file(), saved);
    }
}

// npm/cli 7acc3775 reify-finish.js warns about workspace-local policy
// separately from unreviewed scripts, including JSON and ignore-scripts.
#[test]
fn lock_only_reports_workspace_policy_on_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","workspaces":["packages/*"]});
    let pkg = json!({"name":"a","version":"1.0.0","allowScripts":{"lib":true}});
    manifest(root, app);
    manifest(&root.join("packages/a"), pkg.clone());
    for level in ["--loglevel=warn", "--loglevel=error"] {
        let args = [
            "install",
            "--package-lock-only",
            "--ignore-scripts",
            "--json",
            level,
        ];
        let out = run(root, &args, true);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(body.get("unreviewedScripts").is_none());
        let stderr = String::from_utf8_lossy(&out.stderr);
        let message = "warn install-scripts allowScripts in workspace a (";
        let warn = level == "--loglevel=warn";
        assert_eq!(stderr.contains(message), warn, "{stderr}");
        assert_eq!(read(root, "packages/a/package.json"), pkg);
        assert!(!root.join("node_modules/a").exists());
    }
}

// npm/cli 7acc3775 strict-allow-scripts-preflight.js and Arborist
// unreviewed-scripts.js review the full inventory before workspace diffing.
#[test]
fn workspace_selection_only_filters_post_diff_script_reports() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","workspaces":["packages/*"]});
    let b = json!({"name":"b","version":"1.0.0","dependencies":{"lib":"file:../../lib"}});
    let lib = json!({"name":"lib","version":"1.0.0","scripts":{"install":"echo fixture"}});
    manifest(root, app);
    let a = json!({"name":"a","version":"1.0.0"});
    manifest(&root.join("packages/a"), a);
    manifest(&root.join("packages/b"), b);
    manifest(&root.join("lib"), lib);
    let seed = ["install", "--package-lock-only", "--ignore-scripts"];
    run(root, &seed, true);
    for action in ["install", "ci"] {
        for mode in ["--package-lock-only", "--dry-run", "--no-dry-run"] {
            let mut args = vec![action, mode, "--workspace=a", "--json"];
            if mode != "--no-dry-run" {
                let out = run(root, &args, true);
                let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
                if mode == "--package-lock-only" {
                    let entry = &body["unreviewedScripts"][0];
                    assert_eq!(entry["name"], "lib");
                    assert_eq!(entry["version"], "1.0.0");
                    let scripts = &entry["scripts"];
                    assert_eq!(scripts["install"], "echo fixture");
                } else {
                    assert!(body.get("unreviewedScripts").is_none(), "{body}");
                }
            }
            let lock = fs::read(root.join("package-lock.json")).unwrap();
            args.push("--strict-allow-scripts");
            let out = run(root, &args, false);
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body["error"]["code"], "ESTRICTALLOWSCRIPTS", "{args:?}");
            assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
            assert!(!root.join("node_modules/a").exists());
            assert!(!root.join("node_modules/lib").exists());
        }
    }
}

// npm/cli 7acc3775 reify-finish.js always calls checkAllowScripts on
// actualTree. No ADD or CHANGE action is needed for the report.
#[test]
fn unchanged_install_still_reports_unreviewed_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","dependencies":{"canvas":"1.1.0"}});
    manifest(root, app);
    registry(root, "canvas");
    run(root, &["install", "--ignore-scripts"], true);
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for ignore in [false, true, false] {
        let mut args = vec!["install", "--json"];
        if ignore {
            args.push("--ignore-scripts");
        }
        let out = run(root, &args, true);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["added"], 0);
        assert_eq!(body["changed"], 0);
        if ignore {
            assert!(body.get("unreviewedScripts").is_none(), "{body}");
        } else {
            let scripts = body["unreviewedScripts"].as_array().unwrap();
            assert_eq!(scripts.len(), 1);
            assert_eq!(scripts[0]["name"], "canvas");
            assert_eq!(scripts[0]["scripts"]["postinstall"], "node hook.js");
        }
    }
    let out = run(root, &["install"], true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let label = "canvas@1.1.0 (postinstall: node hook.js)";
    assert_eq!(stderr.matches(label).count(), 1, "{stderr}");
    assert!(!root.join("node_modules/canvas/ran").exists());
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js
// expands {workspaces} from explicit selectors and the implicit member cwd.
#[test]
fn owner_install_hooks_render_workspace_user_agent_after_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("a");
    let app = json!({
        "name":"app","version":"1.0.0","workspaces":["a"],
        "scripts":{"preinstall":"node agent.js","postinstall":"node agent.js"}
    });
    manifest(root, app);
    manifest(&member, json!({"name":"a","version":"1.0.0"}));
    let hook = r#"const e = process.env
const line = e.npm_lifecycle_event + '=' + e.npm_config_user_agent
require('fs').appendFileSync('events', line + '\n')"#;
    fs::write(root.join("agent.js"), hook).unwrap();
    let events = root.join("events");
    let seed = ["install", "--package-lock-only", "--ignore-scripts"];
    run(root, &seed, true);
    for (cwd, action, flag, selected) in [
        (root, "install", None, false),
        (root, "install", Some("--workspace=a"), true),
        (root, "ci", Some("--workspaces"), true),
        (root, "ci", Some("--no-workspaces"), false),
        (member.as_path(), "ci", None, true),
    ] {
        fs::write(&events, "").unwrap();
        let mut args = vec![action, "--dry-run", "--user-agent=scope/{workspaces}"];
        args.extend(flag);
        run(cwd, &args, true);
        let actual = fs::read_to_string(&events).unwrap();
        let expected = format!("preinstall=scope/{selected}\npostinstall=scope/{selected}\n");
        assert_eq!(actual, expected, "{args:?}");
    }
}

// npm/cli 7acc3775 rebuild.js filters by package name after nopt has
// consumed the user-agent template. A selector still affects the child env.
#[test]
fn rebuild_user_agent_operand_is_not_a_package_filter() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({
        "name":"app","workspaces":["member"],
        "dependencies":{"probe":"1.1.0"},"allowScripts":{"probe":true}
    });
    manifest(root, app);
    let member = json!({"name":"member","version":"1.0.0"});
    manifest(&root.join("member"), member);
    let hook = "require('fs').writeFileSync('agent',process.env.npm_config_user_agent)";
    let install = format!("node -e \"{hook}\"");
    seed_registry(root, "probe", json!({"scripts":{"install":install}}));
    run(root, &["install", "--ignore-scripts"], true);
    let dir = root.join("node_modules/probe");
    for workspace in [false, true] {
        let mut args = vec!["rebuild", "probe", "--user-agent", "scope/{workspaces}"];
        if workspace {
            args.push("--workspace=member");
        }
        run(root, &args, true);
        let actual = fs::read_to_string(dir.join("agent")).unwrap();
        assert_eq!(actual, format!("scope/{workspace}"));
    }
}

// npm/cli 7acc3775 install.js and Arborist rebuild.js forward script
// options for approved global dependencies, independently of staging.
#[test]
fn global_install_scripts_receive_invocation_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    manifest(root, json!({"name":"app"}));
    let hook = concat!(
        "const e=process.env;",
        "const values=[e.npm_command,e.npm_config_user_agent,",
        "e.npm_config_local_prefix,e.npm_config_global_prefix];",
        "require('fs').writeFileSync('agent',JSON.stringify(values));",
        "console.log('approved-'+e.npm_command)"
    );
    let install = format!("node -e \"{hook}\"");
    seed_registry(root, "probe", json!({"scripts":{"install":install}}));
    let args = [
        "install",
        "-g",
        "--prefix",
        prefix.to_str().unwrap(),
        "--allow-scripts=probe",
        "--foreground-scripts",
        "--user-agent=global/{workspaces}",
        "probe",
    ];
    let missing = prefix.join("missing-shell");
    let mut bad = args.to_vec();
    bad.extend(["--script-shell", missing.to_str().unwrap()]);
    run(root, &bad, false);
    assert!(!modules.join("probe").exists());
    let out = run(root, &args, true);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("approved-install"), "{out:?}");
    let actual = read(&modules, "probe/agent");
    let expected = json!(["install", "global/false", prefix, prefix]);
    assert_eq!(actual, expected);
}

// npm/cli test/lib/commands/uninstall.js "remove single installed lib":
// nopt consumes --package and --call before Uninstall.exec sees rm.
#[test]
fn exec_options_never_supply_extra_uninstall_targets() {
    for args in [
        &["uninstall", "--package", "a", "b"][..],
        &["uninstall", "--call", "a", "b"],
        &["uninstall", "-c", "a", "b"],
        &["-c=a", "rm", "b"],
    ] {
        let tmp = removal(true);
        let root = tmp.path();
        run(root, args, true);
        assert!(root.join("node_modules/a/package.json").exists());
        assert!(!root.join("node_modules/b").exists());
        assert_eq!(read(root, "package.json")["dependencies"], json!({"a":"*"}));
    }
}

// npm/cli test/lib/commands/install.js "without args runs lifecycle scripts".
// An exec configuration value does not turn a bare install into an add.
#[test]
fn install_keeps_owner_hooks_when_only_exec_options_are_present() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app","version":"1.0.0",
        "scripts":{"preinstall":"echo started > marker"}
    });
    manifest(root, pkg.clone());
    let marker = root.join("marker");
    let args = ["install", "--dry-run", "--package", "a", "--call", "b"];
    run(root, &args, true);
    assert!(marker.is_file());
    fs::remove_file(&marker).unwrap();
    // Keep the native script guard even with no package value. npm 11
    // consumes the next switch as data in this ambiguous form.
    let args = ["install", "--dry-run", "--package", "--ignore-scripts"];
    run(root, &args, true);
    assert!(!marker.exists());
    assert_eq!(read(root, "package.json"), pkg);
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 test/lib/commands/install.js "npm i -g npm engines
// check failure" and "failure forced override" also apply to explicit
// npm@file: requests and aliases resolved by pacote.manifest.
#[test]
fn global_npm_self_update_checks_local_and_aliased_manifests_before_reify() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    manifest(&root.join("a"), json!({"name":"a","version":"1.0.0"}));
    let pkg = json!({"name":"npm","version":"1.0.0","engines":{"node":"<1"}});
    manifest(&root.join("source"), pkg);
    run(root, &["pack", "./source", "--ignore-scripts"], true);
    seed_registry(root, "other", json!({"engines":{"node":"<1"}}));
    let base = [
        "install",
        "-g",
        "--prefix",
        prefix.to_str().unwrap(),
        "--ignore-scripts",
    ];
    let directory = "npm@file:./source";
    let archive = "npm@file:./npm-1.0.0.tgz";
    for spec in [directory, archive, "npm@npm:other@1.0.0"] {
        for flag in ["--no-engine-strict", "--package-lock-only", "--dry-run"] {
            let mut args = base.to_vec();
            args.extend(["./a", spec, flag]);
            let out = run(root, &args, false);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("EBADENGINE"), "{args:?} {err}");
            assert!(!modules.join("npm").exists());
            assert!(!modules.join("a").exists());
        }
    }
    for (spec, flag, expected) in [
        (directory, "--allow-directory=none", "EALLOWDIRECTORY"),
        (archive, "--allow-file=none", "EALLOWFILE"),
    ] {
        let mut args = base.to_vec();
        args.extend([spec, flag]);
        let out = run(root, &args, false);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "{args:?} {err}");
        assert!(!err.contains("EBADENGINE"), "{err}");
    }
    let mut args = base.to_vec();
    args.extend([directory, "--force"]);
    let out = run(root, &args, true);
    let err = String::from_utf8_lossy(&out.stderr);
    let warning = "Forcing global npm install with incompatible version 1.0.0";
    assert_eq!(err.matches(warning).count(), 1, "{err}");
    assert!(modules.join("npm/package.json").is_file());
}

// npm/cli 7acc3775 lib/commands/{install,update,uninstall}.js all use
// npm.globalDir, derived from the resolved CLI path rather than its raw
// spelling. The operand stays relative to the invocation directory.
#[test]
fn global_edits_share_the_resolved_relative_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = root.join("lib");
    manifest(&source, json!({"name":"lib","version":"1.0.0"}));
    let before = fs::read(source.join("package.json")).unwrap();
    let prefix = root.join("store");
    let target = global_modules(&prefix).join("lib");
    run(
        root,
        &[
            "-g",
            "--prefix",
            "./missing/../store",
            "install",
            "--ignore-scripts",
            "./lib",
        ],
        true,
    );
    assert!(!root.join("missing").exists());
    let expected = source.canonicalize().unwrap();
    assert_eq!(target.canonicalize().unwrap(), expected);
    let update = ["update", "-g", "--prefix=./store", "--dry-run"];
    run(root, &update, true);
    assert!(target.join("package.json").is_file());
    run(root, &["rm", "-g", "--prefix", "./store", "lib"], true);
    assert!(target.symlink_metadata().is_err());
    assert_eq!(fs::read(source.join("package.json")).unwrap(), before);
    assert!(!root.join("node_modules").exists());
}

#[cfg(unix)]
#[test]
fn relative_global_prefix_cannot_traverse_a_directory_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("alias")).unwrap();
    manifest(&root.join("lib"), json!({"name":"lib","version":"1.0.0"}));
    let args = ["install", "-g", "--prefix=./alias/store", "./lib"];
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("global prefix without symlinks"), "{err}");
    assert!(!outside.join("store").exists());
}

// npm/cli 7acc3775 test/lib/commands/update.js "update --global" and
// workspaces/arborist/lib/arborist/reify.js mkdir before loading trees.
#[test]
fn empty_global_edits_create_only_the_reify_root_outside_dry_runs() {
    let actions: [&[&str]; 3] = [&["update"], &["update", "missing"], &["rm", "missing"]];
    for action in actions {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("store");
        let modules = global_modules(&prefix);
        let mut args = action.to_vec();
        args.extend(["-g", "--prefix", "./store", "--json", "--dry-run"]);
        run(root, &args, true);
        assert!(!prefix.exists(), "{action:?}");
        args.pop();
        let out = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        for count in ["added", "changed", "removed"] {
            assert_eq!(report[count], 0, "{action:?}: {report}");
        }
        assert!(modules.parent().unwrap().is_dir(), "{action:?}");
        assert!(!modules.exists(), "{action:?}");
        assert!(!root.join("node_modules").exists());
    }
}

#[cfg(unix)]
#[test]
fn empty_global_edits_do_not_create_roots_through_redirected_ancestors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("alias")).unwrap();
    let prefix = root.join("alias/store");
    let args = ["update", "-g", "--prefix", prefix.to_str().unwrap()];
    let out = run(root, &args, false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("global prefix without symlinks"), "{err}");
    assert!(!outside.join("store").exists());
}

// npm/cli 7acc3775 lib/commands/uninstall.js and lib/utils/reify-output.js
// REMOVE: the actual link has a name and path but no package version.
#[cfg(unix)]
#[test]
fn global_remove_reports_and_retires_an_explicit_dangling_link_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("store");
    let modules = global_modules(&prefix);
    let link = modules.join("@demo/missing");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let target = root.join("gone");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let bin = prefix.join("bin/missing");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "keep").unwrap();
    let mut args = vec!["rm", "-g", "--prefix", "./store", "--json", "@demo/missing"];
    manifest(&modules.join("other"), json!({"name":"mismatch"}));
    args.push("other");
    run(root, &args, false);
    assert_eq!(fs::read_link(&link).unwrap(), target);
    args.pop();
    args.push("@demo/missing");
    let parent = link.parent().unwrap().canonicalize().unwrap();
    let item = json!({"name":"@demo/missing","path":parent.join("missing")});
    for dry in [true, false] {
        if dry {
            args.push("--dry-run");
        }
        let out = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["removed"], 1);
        assert_eq!(report["remove"], json!([item]));
        assert_eq!(link.is_symlink(), dry);
        assert!(!target.exists());
        assert_eq!(fs::read_to_string(&bin).unwrap(), "keep");
        if dry {
            args.pop();
        }
    }
}

// npm/cli 7acc3775 lib/utils/reify-output.js and the global actualOpt
// filter in workspaces/arborist/lib/arborist/reify.js. An update does not
// restrict the funding count to the link named on the command line.
#[cfg(unix)]
#[test]
fn global_updates_count_direct_funded_links_without_reinstalling_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("store");
    let modules = global_modules(&prefix);
    fs::create_dir_all(&modules).unwrap();
    for name in ["alpha", "beta"] {
        let package = json!({
            "name":name, "version":"1.0.0", "funding":"https://example.invalid/fund"
        });
        manifest(&root.join(name), package);
        let target = format!("../../../{name}");
        std::os::unix::fs::symlink(target, modules.join(name)).unwrap();
    }
    for (options, count) in [
        (&["--fund"][..], 2),
        (&["alpha", "--fund", "--dry-run"], 2),
        (&["missing", "--fund"], 2),
        (&["beta", "--no-fund"], 0),
    ] {
        let mut args = vec!["update", "-g", "--prefix", "./store", "--json"];
        args.extend_from_slice(options);
        let out = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["funding"], count, "{report}");
        assert_eq!(report["changed"], 0, "{report}");
        for name in ["alpha", "beta"] {
            let target = fs::read_link(modules.join(name)).unwrap();
            assert_eq!(target, Path::new(&format!("../../../{name}")));
            assert!(!root.join(name).join("node_modules").exists());
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js actualOpt
// and lib/utils/reify-output.js countOnly for retained global packages.
#[test]
fn global_named_update_includes_retained_funding_without_resolving_missing_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("store");
    let modules = global_modules(&prefix);
    let app = modules.join("app");
    let leaf = app.join("node_modules/leaf");
    let funding = "https://example.invalid/funding";
    manifest(
        &app,
        json!({"name":"app","version":"1.0.0","funding":funding,"dependencies":{"leaf":"*"}}),
    );
    let child = json!({"name":"leaf","version":"1.0.0","funding":funding});
    manifest(&leaf, child);
    for flags in [&["--fund", "--dry-run"][..], &["--fund"], &["--no-fund"]] {
        let mut args = vec!["update", "-g", "--prefix", "./store", "missing", "--json"];
        args.extend_from_slice(flags);
        let out = run(root, &args, true);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let expected = if flags[0] == "--fund" { 2 } else { 0 };
        assert_eq!(report["funding"], expected, "{report}");
        assert_eq!(report["changed"], 0);
        assert_eq!(report["added"], 0);
        assert_eq!(report["removed"], 0);
        assert!(leaf.join("package.json").is_file());
        assert!(!modules.join("missing").exists());
    }
}

// npm/cli 7acc3775 workspaces/config/lib/index.js loadLocalPrefix and
// lib/commands/{install,uninstall,update,ci}.js use npm.prefix for the tree.
// The caller remains the base for local arguments and the hooks' INIT_CWD.
#[test]
fn nested_edits_use_the_discovered_owner_without_rebasing_the_invocation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let sub = root.join("sub");
    let app = json!({
        "name":"app","version":"1.0.0","scripts":{"preinstall":"node pre.cjs"}
    });
    manifest(root, app);
    manifest(&sub.join("pkg"), json!({"name":"lib","version":"1.0.0"}));
    let hook = r#"const path = require('node:path')
const cwd = path.basename(process.env.INIT_CWD)
require('node:fs').appendFileSync('events', cwd + '\n')"#;
    fs::write(root.join("pre.cjs"), hook).unwrap();
    run(&sub, &["install", "./pkg", "--package-lock-only"], true);
    let pkg = read(root, "package.json");
    assert_eq!(pkg["dependencies"]["lib"], "file:sub/pkg");
    let lock = read(root, "package-lock.json");
    assert_eq!(lock["packages"][""]["dependencies"]["lib"], "file:sub/pkg");
    run(&sub, &["uninstall", "lib", "--package-lock-only"], true);
    assert!(read(root, "package.json")["dependencies"]["lib"].is_null());
    fs::remove_file(root.join("package-lock.json")).unwrap();
    run(&sub, &["update", "--package-lock-only"], true);
    let lock = read(root, "package-lock.json");
    assert_eq!(lock["packages"][""]["name"], "app");
    assert!(!root.join("events").exists());
    run(&sub, &["install", ".."], true);
    run(&sub, &["ci"], true);
    let events = fs::read_to_string(root.join("events")).unwrap();
    assert_eq!(events, "sub\nsub\n");
    for entry in ["package.json", "package-lock.json", "node_modules"] {
        assert!(!sub.join(entry).exists(), "{entry}");
    }
}

#[test]
fn explicit_child_prefix_does_not_fall_back_to_the_discovered_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    run(root, &["install", "--package-lock-only"], true);
    let before = fs::read(root.join("package-lock.json")).unwrap();
    let marker = root.join("node_modules/marker");
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    fs::write(&marker, "kept").unwrap();
    for cmd in ["install", "ci"] {
        let out = run(root, &[cmd, "--prefix", "child"], false);
        assert!(!out.stderr.is_empty());
        assert!(!child.join("package-lock.json").exists());
        assert!(!child.join("node_modules").exists());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "kept");
        assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), before);
    }
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js "non ENOENT error reading
// from localPrefix package.json" and lib/commands/uninstall.js pkgJson.normalize.
#[test]
fn global_uninstall_normalizes_the_inferred_source_before_reifying() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let installed = global_modules(&prefix).join("app");
    let pkg = json!({"name":"app","version":"1.0.0"});
    manifest(&installed, pkg.clone());
    let file = prefix.join("package.json");
    let path = prefix.to_str().unwrap();
    let args = ["uninstall", "-g", "--prefix", path, "--json", "--silent"];
    // npm/cli@7acc3775 test/lib/commands/uninstall.js, "no args global
    // but no package.json". A missing link target also fails readFile.
    let out = run(root, &args, false);
    let missing: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(missing["error"]["code"], "EUSAGE");
    #[cfg(unix)]
    {
        fs::write(prefix.join("blocked"), "file").unwrap();
        for target in ["missing", "blocked/package.json"] {
            std::os::unix::fs::symlink(target, &file).unwrap();
            let out = run(root, &args, false);
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body, missing, "{target}");
            assert_eq!(fs::read_link(&file).unwrap(), Path::new(target));
            assert_eq!(read(&installed, "package.json"), pkg);
            fs::remove_file(&file).unwrap();
        }
    }
    fs::create_dir(&file).unwrap();
    let out = run(root, &args, false);
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary =
        "Could not read package.json: Error: EISDIR: illegal operation on a directory, read";
    assert_eq!(body["error"]["code"], "EISDIR");
    assert_eq!(body["error"]["summary"], summary);
    assert_eq!(read(&installed, "package.json"), pkg);
    fs::remove_dir(&file).unwrap();
    fs::write(&file, "not[json]").unwrap();
    let out = run(root, &args, false);
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["error"]["code"], "EJSONPARSE");
    for empty in ["null", "false", "0", r#""""#] {
        fs::write(&file, empty).unwrap();
        let out = run(root, &args, false);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = json!({"summary":"Can not normalize without content","detail":""});
        assert_eq!(body["error"], error, "{empty}");
        assert_eq!(fs::read_to_string(&file).unwrap(), empty);
        assert_eq!(read(&installed, "package.json"), pkg);
    }
    let invalid = json!({"name":"app","directories":{"bin":true}});
    manifest(&prefix, invalid.clone());
    for option in [None, Some("--dry-run"), Some("--package-lock-only")] {
        let mut args = args.to_vec();
        args.extend(option);
        let out = run(root, &args, false);
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = json!({"summary":"ref.replace is not a function","detail":""});
        assert_eq!(body["error"], error, "{args:?}");
        assert_eq!(read(&prefix, "package.json"), invalid);
        assert_eq!(read(&installed, "package.json"), pkg);
    }
    manifest(&prefix, json!({"name":"app","bin":[true]}));
    let out = run(root, &args, false);
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["error"]["code"], "ERR_INVALID_ARG_TYPE");
    assert_eq!(read(&installed, "package.json"), pkg);
}

// npm/cli 7acc3775 test/lib/commands/install.js, "allow-directory=root
// permits top-level directory dependency", extended to missing manifests.
#[test]
fn explicit_missing_directory_reports_enoent_without_saving_earlier_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"owner","version":"1.0.0"}));
    manifest(&root.join("ok"), json!({"name":"ok","version":"1.0.0"}));
    fs::create_dir(root.join("empty")).unwrap();
    let original = fs::read(root.join("package.json")).unwrap();
    for (spec, name) in [("./missing", "missing"), ("file:empty", "empty")] {
        let args = ["install", "--ignore-scripts", "--json", "./ok", spec];
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOENT", "{report}");
        let summary = report["error"]["summary"].as_str().unwrap();
        let suffix = format!("/{name}/package.json'");
        assert!(summary.replace('\\', "/").ends_with(&suffix), "{summary}");
        assert_eq!(fs::read(root.join("package.json")).unwrap(), original);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
    let args = ["install", "--allow-directory=none", "--json", "./missing"];
    let out = run(root, &args, false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EALLOWDIRECTORY");
    assert!(!root.join("missing").exists());
}

// npm/pacote 453a0ad test/fetcher.js "file not found", surfaced by
// npm/cli 7acc3775 install.js in local and global manifest preflight.
#[test]
fn missing_install_archive_has_an_open_error_for_the_original_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    let file = root.join("package.json");
    let original = fs::read(&file).unwrap();
    for global in [false, true] {
        let mut args = vec!["install", "--json", "--ignore-scripts", "--loglevel=error"];
        if global {
            args.extend(["--global", "--prefix", prefix.to_str().unwrap()]);
        }
        args.push("./missing.tgz");
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = report["error"]["summary"].as_str().unwrap();
        assert_eq!(report["error"]["code"], "ENOENT", "{report}");
        assert!(summary.starts_with("ENOENT: no such file or directory, open '"));
        assert!(summary.replace('\\', "/").ends_with("/missing.tgz'"));
        assert!(!summary.contains("os error"));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("syscall open"), "{err}");
        assert_eq!(fs::read(&file).unwrap(), original);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 install.js with a local archive beneath a regular
// file. On Unix open(2) reports ENOTDIR rather than a missing archive.
#[cfg(unix)]
#[test]
fn archive_under_a_regular_file_keeps_the_open_errno() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    fs::write(root.join("file"), "original").unwrap();
    let out = run(root, &["install", "--json", "./file/test.tgz"], false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = report["error"]["summary"].as_str().unwrap();
    assert_eq!(report["error"]["code"], "ENOTDIR");
    assert!(summary.starts_with("ENOTDIR: not a directory, open '"));
    assert!(summary.ends_with("/file/test.tgz'"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("syscall open"), "{err}");
    assert!(err.contains("errno -20"), "{err}");
    assert_eq!(fs::read(root.join("file")).unwrap(), b"original");
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli@7acc3775 install.js directory requests fail opening the manifest
// when a regular file blocks either the last or an intermediate component.
#[cfg(unix)]
#[test]
fn directory_arguments_blocked_by_a_regular_file_report_the_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    fs::write(root.join("file"), "original").unwrap();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    for (spec, global) in [
        ("./file", false),
        ("./file/sub", false),
        ("./file", true),
        ("./file/sub", true),
    ] {
        let mut args = vec!["install", "--json", "--ignore-scripts"];
        if global {
            args.extend(["--global", "--prefix", prefix.to_str().unwrap()]);
        }
        args.push(spec);
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = report["error"]["summary"].as_str().unwrap();
        assert_eq!(report["error"]["code"], "ENOTDIR");
        let start = "Could not read package.json: Error: ENOTDIR: not a directory, open '";
        assert!(summary.starts_with(start), "{summary}");
        assert!(summary.ends_with(&format!("{}/package.json'", &spec[1..])));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("syscall open"), "{err}");
        assert!(err.contains("errno -20"), "{err}");
    }
    assert_eq!(fs::read(root.join("file")).unwrap(), b"original");
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
    assert!(!global_modules(&prefix).exists());
}

fn install_directory(root: &Path, prefix: &Path, cmd: &str, global: bool, spec: &str) -> Output {
    let mut args = vec![cmd, "--json", "--ignore-scripts"];
    if global {
        args.extend(["--global", "--prefix", prefix.to_str().unwrap()]);
    }
    args.push(spec);
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", prefix)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_offline", "true")
        .env("HOME", root)
        .output()
        .unwrap()
}

// npm/cli@7acc3775 install.js and link.js via read-package.js. read(2)
// reports EISDIR without the path field present on open(2) errors.
#[cfg(unix)]
#[test]
fn directory_valued_manifest_preserves_the_read_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    let dir = root.join("broken/package.json");
    fs::create_dir_all(&dir).unwrap();
    for (cmd, global) in [("install", false), ("install", true), ("link", false)] {
        let out = install_directory(root, &prefix, cmd, global, "./broken");
        assert_eq!(out.status.code(), Some(235), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary =
            "Could not read package.json: Error: EISDIR: illegal operation on a directory, read";
        assert_eq!(report["error"]["code"], "EISDIR");
        assert_eq!(report["error"]["summary"], summary);
        assert_eq!(report["error"]["detail"], "");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("syscall read"), "{err}");
        assert!(err.contains("errno -21"), "{err}");
        assert!(err.contains(summary), "{err}");
        assert!(!err.contains("mod error path "), "{err}");
        assert!(dir.is_dir());
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
        assert!(!global_modules(&prefix).exists());
    }
}

// npm/cli@7acc3775 install.js via pacote FileFetcher reads the requested
// archive itself. Its read error has no read-package.js wrapper.
#[cfg(unix)]
#[test]
fn archive_named_directory_fails_before_installing_its_contents() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    let archive = root.join("bad.tgz");
    let original = json!({"name":"bad","version":"1.0.0"});
    manifest(&archive, original.clone());
    for global in [false, true] {
        let mut args = vec!["install", "--json", "--ignore-scripts"];
        if global {
            args.extend(["--global", "--prefix", prefix.to_str().unwrap()]);
        }
        args.push("./bad.tgz");
        let out = run(root, &args, false);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = "EISDIR: illegal operation on a directory, read";
        assert_eq!(report["error"]["code"], "EISDIR");
        assert_eq!(report["error"]["summary"], summary);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("syscall read"), "{err}");
        assert!(err.contains("errno -21"), "{err}");
        assert!(err.contains(summary), "{err}");
        assert_eq!(read(&archive, "package.json"), original);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
        assert!(!global_modules(&prefix).exists());
    }
}

// npm/cli@7acc3775 @npmcli/package-json/lib/read-package.js uses the
// json-parse-even-better-errors context for both run and install.
#[test]
fn blank_manifests_keep_the_json_parse_context() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    let file = empty.join("package.json");
    for (input, context) in [
        ("", "empty string"),
        ("\u{feff}", "empty string"),
        (" \t\r\n", "\" \\t\\r\\n\""),
    ] {
        fs::write(&file, input).unwrap();
        for args in [
            &["run", "--json", "--prefix", "empty", "test"][..],
            &["install", "--json", "--ignore-scripts", "./empty"][..],
        ] {
            let out = run(root, args, false);
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let reason = "Invalid package.json: JSONParseError: Unexpected end of JSON input";
            let summary = format!("{reason} while parsing {context}");
            assert_eq!(report["error"]["code"], "EJSONPARSE");
            assert_eq!(report["error"]["summary"], summary);
            let err = String::from_utf8_lossy(&out.stderr);
            let expected = format!("mod error JSON.parse {summary}");
            assert!(err.contains(&expected), "{err}");
            assert!(err.contains("JSON.parse Failed to parse JSON data."), "{err}");
            assert_eq!(fs::read_to_string(&file).unwrap(), input);
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules").exists());
        }
    }
}

// npm/cli@7acc3775, pacote DirFetcher reads through PackageJson.normalize
// before install or link can derive a name or change the prefix.
#[test]
fn falsy_directory_manifest_fails_before_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    manifest(root, json!({"name":"app","version":"1.0.0"}));
    let original = fs::read(root.join("package.json")).unwrap();
    let lib = root.join("lib");
    manifest(&lib, json!(null));
    for (cmd, global) in [("install", false), ("install", true), ("link", false)] {
        let out = install_directory(root, &prefix, cmd, global, "./lib");
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = "Can not normalize without content";
        assert_eq!(report["error"], json!({"summary":summary,"detail":""}));
        assert!(String::from_utf8_lossy(&out.stderr).contains(summary));
        assert_eq!(fs::read(root.join("package.json")).unwrap(), original);
        assert_eq!(fs::read(lib.join("package.json")).unwrap(), b"null");
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
        assert!(!global_modules(&prefix).exists());
    }
}

// npm/cli@7acc3775 BaseCommand.checkDevEngines runs after config load
// but before command-specific checks, including the composite commands.
#[test]
fn install_family_honors_project_output_options_on_early_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app",
        "version":"1.0.0",
        "devEngines":{"runtime":{"name":"node","version":">=500.0.0"}}
    });
    manifest(root, pkg.clone());
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    for command in [
        "install",
        "ci",
        "update",
        "uninstall",
        "install-test",
        "install-ci-test",
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.24.0")
            .env("npm_config_cache", root.join("cache"))
            .env_remove("npm_config_json")
            .env_remove("NPM_CONFIG_JSON")
            .env_remove("npm_config_loglevel")
            .env_remove("NPM_CONFIG_LOGLEVEL")
            .args([command, "--dry-run", "--offline", "--ignore-scripts"]);
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{command}: {out:?}");
        assert!(out.stderr.is_empty(), "{command}: {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EBADDEVENGINES", "{command}");
        let off = cmd.arg("--no-json").output().unwrap();
        assert_eq!(off.status.code(), Some(1), "{command}: {off:?}");
        assert!(off.stdout.is_empty(), "{command}: {off:?}");
        assert!(off.stderr.is_empty(), "{command}: {off:?}");
    }
    assert_eq!(read(root, "package.json"), pkg);
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli@7acc3775 install.js resolves global output settings from the
// selected prefix. Project .npmrc must not override the global command.
#[test]
fn global_install_error_output_uses_prefix_config_and_cli_negation() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let prefix = tmp.path().join("prefix");
    manifest(&project, json!({"name":"app","version":"1.0.0"}));
    fs::write(project.join(".npmrc"), "json=false\nloglevel=error\n").unwrap();
    fs::create_dir_all(prefix.join("etc")).unwrap();
    let config = "json=true\nloglevel=silent\n";
    fs::write(prefix.join("etc/npmrc"), config).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(&project)
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env("npm_config_cache", tmp.path().join("cache"))
        .env_remove("npm_config_json")
        .env_remove("NPM_CONFIG_JSON")
        .env_remove("npm_config_loglevel")
        .env_remove("NPM_CONFIG_LOGLEVEL")
        .args(["install", "-g", "--offline", "--ignore-scripts", "--prefix"])
        .arg(&prefix)
        .arg("./missing");
    let out = cmd.output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    let plain = cmd.arg("--no-json").output().unwrap();
    assert!(!plain.status.success());
    assert!(plain.stdout.is_empty(), "{plain:?}");
    assert!(plain.stderr.is_empty(), "{plain:?}");
    assert!(!global_modules(&prefix).exists());
    assert!(!project.join("package-lock.json").exists());
}

// npm/cli@7acc3775 ci.js, dedupe.js and prune.js reject global operations
// after resolving output configuration but before opening either tree.
#[test]
fn global_rejections_honor_the_prefix_without_touching_either_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    let prefix = root.join("prefix");
    fs::create_dir_all(prefix.join("etc")).unwrap();
    manifest(&project, json!({"name":"app","version":"1.0.0"}));
    fs::write(project.join(".npmrc"), "json=false\n").unwrap();
    let config = "json=true\nloglevel=silent\n";
    fs::write(prefix.join("etc/npmrc"), config).unwrap();
    for (name, code) in [
        ("ci", Some("ECIGLOBAL")),
        ("install-ci-test", Some("ECIGLOBAL")),
        ("prune", None),
        ("dedupe", Some("EDEDUPEGLOBAL")),
        ("find-dupes", Some("EDEDUPEGLOBAL")),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .env_remove("npm_config_json")
            .env_remove("NPM_CONFIG_JSON")
            .env_remove("npm_config_loglevel")
            .env_remove("NPM_CONFIG_LOGLEVEL")
            .args([name, "-g", "--offline", "--ignore-scripts", "--prefix"])
            .arg(&prefix)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}: {out:?}");
        assert!(out.stderr.is_empty(), "{name}: {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"].as_str(), code, "{report}");
        if code.is_none() {
            let summary = "global requires add, rm, or update option";
            assert_eq!(report["error"]["summary"], summary);
        }
    }
    assert!(!global_modules(&prefix).exists());
    assert!(!project.join("node_modules").exists());
    assert!(!project.join("package-lock.json").exists());
}

// npm/cli@7acc3775 link.js linkInstall and pacote/lib/dir.js manifest()
// validate bin paths even when no executable links will be written.
#[test]
fn malformed_directory_bins_precede_global_registration_and_local_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let global = global_modules(&prefix);
    fs::create_dir_all(global.parent().unwrap()).unwrap();
    let owner = json!({"name":"app","version":"1.0.0"});
    manifest(root, owner.clone());
    let lib = root.join("lib");
    for (bad, summary) in [
        (
            json!({"name":"lib","version":"1.0.0","bin":[1]}),
            r#"The "path" argument must be of type string. Received type number (1)"#,
        ),
        (
            json!({"name":"lib","version":"1.0.0","directories":{"bin":true}}),
            "ref.replace is not a function",
        ),
    ] {
        manifest(&lib, bad.clone());
        for args in [&["install"][..], &["install", "-g"], &["link", "--save"]] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(args)
                .args(["./lib", "--json", "--no-bin-links", "--ignore-scripts"])
                .env_remove("NPM_CONFIG_PREFIX")
                .env("npm_config_prefix", &prefix)
                .env("npm_config_cache", root.join("cache"))
                .env("npm_config_offline", "true")
                .env("HOME", root)
                .env("USERPROFILE", root)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
            let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(body["error"]["summary"], summary, "{args:?}");
            assert_eq!(read(root, "package.json"), owner);
            assert_eq!(read(&lib, "package.json"), bad);
            assert!(!root.join("package-lock.json").exists());
            assert!(!root.join("node_modules").exists());
            assert!(!global.join("lib").exists());
        }
    }
}

// npm/cli@7acc3775 pacote/lib/file.js manifest() normalizes the unpacked
// package.json before resolving a name or updating a dependency.
#[test]
fn invalid_archive_manifests_fail_before_pack_or_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    let owner = json!({"name":"app","version":"1.0.0"});
    manifest(root, owner.clone());
    let missing = json!({"summary":"Can not normalize without content","detail":""});
    let invalid = json!({
        "code":"ERR_INVALID_ARG_TYPE",
        "summary":r#"The "path" argument must be of type string. Received type number (1)"#,
        "detail":""
    });
    let bad = r#"{"name":"bad","version":"1.0.0","bin":[1]}"#;
    let blank = json!({
        "code":"EJSONPARSE",
        "summary":concat!(
            "Invalid package.json: JSONParseError: Unexpected end of JSON input ",
            "while parsing empty string"
        ),
        "detail":concat!(
            "Failed to parse JSON data.\n",
            "Note: package.json must be actual JSON, not just JavaScript."
        )
    });
    let nameless = json!({"summary":"Invalid package, must have name and version","detail":""});
    for (data, error) in [
        ("null", missing),
        (bad, invalid),
        ("", blank),
        ("{}", nameless),
    ] {
        // A complete V7 tar file with two end blocks.
        let mut bytes = [0u8; 2048];
        bytes[..20].copy_from_slice(b"package/package.json");
        bytes[100..107].copy_from_slice(b"0000644");
        bytes[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        bytes[148..156].fill(b' ');
        bytes[156] = b'0';
        let sum: u32 = bytes[..512].iter().copied().map(u32::from).sum();
        bytes[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        bytes[512..512 + data.len()].copy_from_slice(data.as_bytes());
        fs::write(root.join("bad.tgz"), bytes).unwrap();
        for (command, global) in [("install", false), ("install", true), ("pack", false)] {
            if data == "{}" && command != "pack" {
                continue;
            }
            let out = install_directory(root, &prefix, command, global, "./bad.tgz");
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"], error);
            assert_eq!(read(root, "package.json"), owner);
            assert!(!root.join("node_modules").exists());
            assert!(!root.join("package-lock.json").exists());
            assert!(!global_modules(&prefix).exists());
            assert!(!root.join("bad-1.0.0.tgz").exists());
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// normalizes directory manifests. Diff and removal must use the same bins.
#[test]
fn global_directory_bins_are_repaired_and_retired_with_their_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = root.join("lib");
    let pkg = json!({"name":"lib","version":"1.0.0","directories":{"bin":"tools"}});
    manifest(&source, pkg.clone());
    fs::create_dir(source.join("tools")).unwrap();
    let tool = source.join("tools/probe");
    fs::write(&tool, "#!/usr/bin/env node\n").unwrap();
    let prefix = root.join("global");
    let bin = if cfg!(windows) {
        prefix.join("probe.cmd")
    } else {
        prefix.join("bin/probe")
    };
    let run_global = |command: &str, spec: &str, dry: bool| {
        let mut args = vec![command, "-g", "--json", "--prefix", prefix.to_str().unwrap()];
        args.extend(["--ignore-scripts", spec]);
        if dry {
            args.push("--dry-run");
        }
        let out = run(root, &args, true);
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    assert_eq!(run_global("install", "./lib", false)["added"], 1);
    assert!(bin.is_file());
    fs::remove_file(&bin).unwrap();
    assert_eq!(run_global("install", "./lib", true)["changed"], 1);
    assert!(bin.symlink_metadata().is_err());
    assert_eq!(run_global("install", "./lib", false)["changed"], 1);
    assert!(bin.is_file());
    assert_eq!(run_global("uninstall", "lib", false)["removed"], 1);
    assert!(bin.symlink_metadata().is_err());
    assert!(tool.is_file());
    assert_eq!(read(&source, "package.json"), pkg);
}
