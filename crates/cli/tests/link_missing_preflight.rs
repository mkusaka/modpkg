//! Local validation must precede an install for a missing global link.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use std::{fs, path::Path, process::Command};

fn manifest(dir: &Path, text: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), text).unwrap();
}

fn absent(path: &Path) {
    assert_eq!(
        path.symlink_metadata().unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
        "{}",
        path.display()
    );
}

fn blocked(root: &Path, args: &[&str], expected: &str) {
    let app = root.join("app");
    let project = app.join("package.json");
    let original = fs::read(&project).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&app)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "true")
        .env("npm_config_cache", root.join("empty-cache"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .args(["link", "--offline", "--ignore-scripts", "--prefix"])
        .arg(root.join("global"))
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains(expected), "{args:?}: {error}");
    assert_eq!(fs::read(&project).unwrap(), original);
    absent(&app.join("node_modules"));
    absent(&app.join("package-lock.json"));
}

#[test]
fn malformed_directory_after_a_missing_name_fails_before_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    let bad = root.join("app/bad-dir");
    manifest(&bad, "{");
    blocked(root, &["missing-name", "./bad-dir"], "Invalid package.json");
    assert_eq!(fs::read_to_string(bad.join("package.json")).unwrap(), "{");
    absent(&root.join("global"));
}

#[test]
fn invalid_workspace_save_target_prevents_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = r#"{"name":"app","private":true,"workspaces":["packages/*"]}"#;
    manifest(&root.join("app"), original);
    let member = root.join("app/packages/member");
    let invalid = r#"{"name":"member","version":"1.0.0","dependencies":[]}"#;
    manifest(&member, invalid);
    blocked(
        root,
        &["--workspace=member", "--save", "missing-name"],
        "Invalid dependencies",
    );
    assert_eq!(
        fs::read_to_string(member.join("package.json")).unwrap(),
        invalid
    );
    absent(&member.join("node_modules"));
    absent(&member.join("package-lock.json"));
    absent(&root.join("global"));
}

#[test]
fn malformed_existing_global_package_is_not_a_missing_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    let modules = root.join(if cfg!(windows) {
        "global/node_modules"
    } else {
        "global/lib/node_modules"
    });
    let bad = modules.join("bad");
    manifest(&bad, "{");
    blocked(root, &["missing-name", "bad"], "Invalid package.json");
    assert_eq!(fs::read_to_string(bad.join("package.json")).unwrap(), "{");
    absent(&modules.join("missing-name"));
}

#[test]
fn a_prefix_alias_must_not_receive_a_missing_global_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    let prefix = root.join("global");
    let real = root.join("real-global");
    fs::create_dir(&real).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &prefix).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&real, &prefix).unwrap();
    blocked(root, &["missing-name"], "symlink");
    assert!(prefix.is_symlink());
    assert_eq!(real.read_dir().unwrap().count(), 0);
}

#[test]
fn different_sources_cannot_claim_the_same_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    for dir in ["app/first", "app/second"] {
        manifest(&root.join(dir), r#"{"name":"local-lib","version":"1.0.0"}"#);
    }
    blocked(root, &["--save", "./first", "./second"], "EEXIST");
    absent(&root.join("global"));
}

#[test]
fn an_existing_global_bin_blocks_all_directory_registrations() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    manifest(&root.join("app/first"), r#"{"name":"first"}"#);
    let second = root.join("app/second");
    manifest(&second, r#"{"name":"second","bin":{"tool":"cli.js"}}"#);
    fs::write(second.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    let prefix = root.join("global");
    let bin = if cfg!(windows) {
        prefix.join("tool.cmd")
    } else {
        prefix.join("bin/tool")
    };
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "existing").unwrap();
    blocked(root, &["--save", "./first", "./second"], "EEXIST");
    assert_eq!(fs::read_to_string(bin).unwrap(), "existing");
    absent(&prefix.join("node_modules"));
    absent(&prefix.join("lib/node_modules"));
}

#[test]
fn directory_manifest_supersedes_a_missing_named_request() {
    let oracle = std::env::var_os("MODPKG_NPM_ORACLE");
    for args in [
        ["local-lib", "./first"],
        ["./first", "local-lib"],
        ["local-lib@1", "./first"],
        ["./first", "local-lib@1"],
    ] {
        for npm in [false, true] {
            let mut cmd = if npm {
                let Some(ref path) = oracle else { continue };
                let mut cmd = Command::new("node");
                cmd.arg(path);
                cmd
            } else {
                Command::new(env!("CARGO_BIN_EXE_mod"))
            };
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let app = root.join("app");
            let source = app.join("first");
            let prefix = root.join("global");
            let modules = if cfg!(windows) {
                prefix.join("node_modules")
            } else {
                prefix.join("lib/node_modules")
            };
            fs::create_dir_all(&modules).unwrap();
            manifest(&app, r#"{"name":"app","version":"1.0.0"}"#);
            manifest(&source, r#"{"name":"local-lib","version":"1.0.0"}"#);
            if !npm {
                cmd.args(["link", "--prefix"]).arg(&prefix);
            } else {
                cmd.arg("link");
            }
            let out = cmd
                .current_dir(&app)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("npm_config_prefix", &prefix)
                .env("npm_config_cache", root.join("empty-cache"))
                .env("npm_config_registry", "http://127.0.0.1:1/")
                .args(["--offline", "--save", "--ignore-scripts"])
                .args(["--no-audit", "--no-fund"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "npm={npm} {args:?}: {out:?}");
            for dir in [modules, app.join("node_modules")] {
                let link = dir.join("local-lib");
                assert_eq!(link.canonicalize().unwrap(), source.canonicalize().unwrap());
            }
            let json = fs::read(app.join("package.json")).unwrap();
            let pkg: serde_json::Value = serde_json::from_slice(&json).unwrap();
            assert_eq!(pkg["dependencies"]["local-lib"], "file:first");
        }
    }
}

// Extend npm/cli 7acc3775 test/lib/commands/link.js:68 to two members.
// The native conflict policy preserves unrelated commands in the prefix.
#[test]
fn occupied_workspace_command_prevents_earlier_registrations() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        &root.join("app"),
        r#"{"name":"app","workspaces":["packages/*"]}"#,
    );
    manifest(&root.join("app/packages/a"), r#"{"name":"a"}"#);
    let second = root.join("app/packages/b");
    manifest(&second, r#"{"name":"b","bin":{"tool":"cli.js"}}"#);
    fs::write(second.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    let prefix = root.join("global");
    let bin = if cfg!(windows) {
        prefix.join("tool.cmd")
    } else {
        prefix.join("bin/tool")
    };
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "existing").unwrap();
    for args in [
        &["-w", "a", "-w", "b", "--dry-run"][..],
        &["-w", "a", "-w", "b"],
    ] {
        blocked(root, args, "EEXIST");
        assert_eq!(fs::read_to_string(&bin).unwrap(), "existing");
        absent(&prefix.join("node_modules"));
        absent(&prefix.join("lib/node_modules"));
    }
}

#[test]
fn occupied_workspace_link_precedes_missing_registry_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    manifest(&app, r#"{"name":"app","workspaces":["packages/*"]}"#);
    let member = app.join("packages/a");
    let original = r#"{"name":"a","version":"1.0.0"}"#;
    manifest(&member, original);
    let foreign = app.join("node_modules/a");
    manifest(&foreign, r#"{"name":"unrelated"}"#);
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&app)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("empty-cache"))
        .args(["link", "--offline", "--ignore-scripts", "--prefix"])
        .arg(root.join("global"))
        .args(["-w", "a", "--save", "missing-name"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("EEXIST"),
        "{out:?}"
    );
    assert_eq!(
        fs::read_to_string(member.join("package.json")).unwrap(),
        original
    );
    assert_eq!(
        fs::read_to_string(foreign.join("package.json")).unwrap(),
        r#"{"name":"unrelated"}"#
    );
    absent(&root.join("global"));
    absent(&app.join("package-lock.json"));
}

// Both sources pass individual preflight but compete for one command.
#[test]
fn late_bin_collision_retires_global_and_local_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let original = r#"{"name":"app","version":"1.0.0"}"#;
    manifest(&app, original);
    for name in ["a", "b"] {
        let source = app.join(name);
        let pkg = serde_json::json!({"name":name,"bin":{"shared":"tool.js"}});
        manifest(&source, &pkg.to_string());
        fs::write(source.join("tool.js"), "#!/usr/bin/env node\n").unwrap();
    }
    let prefix = root.join("global");
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&app)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["link", "--offline", "--ignore-scripts", "--prefix"])
        .arg(&prefix)
        .args(["--save", "./a", "./b"])
        .output()
        .unwrap();
    assert!(!result.status.success(), "{result:?}");
    let err = String::from_utf8_lossy(&result.stderr);
    assert!(err.contains("EEXIST"), "{err}");
    let global = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    for name in ["a", "b"] {
        absent(&global.join(name));
        absent(&app.join("node_modules").join(name));
        assert!(app.join(name).join("tool.js").is_file());
    }
    for name in ["shared", "shared.cmd", "shared.ps1"] {
        absent(&app.join("node_modules/.bin").join(name));
        absent(&prefix.join("bin").join(name));
        absent(&prefix.join(name));
    }
    let saved = fs::read_to_string(app.join("package.json")).unwrap();
    assert_eq!(saved, original);
}

#[test]
fn missing_registry_links_roll_back_on_a_local_bin_conflict_then_retry() {
    let graph = serde_json::json!({"registry":[
        {"name":"first","version":"1.0.0","bin":{"first":"bin.js"}},
        {"name":"tool","version":"1.0.0","bin":{"probe":"bin.js"}}
    ]});
    for specs in [&["tool"][..], &["first", "tool"]] {
        let server = isolated_registry::Registry::start(&graph, false);
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = root.join("app");
        let prefix = root.join("global");
        let modules = app.join("node_modules");
        let original = r#"{"name":"app","version":"1.0.0"}"#;
        manifest(&app, original);
        let (global, bins) = if cfg!(windows) {
            (prefix.join("node_modules"), prefix.clone())
        } else {
            (prefix.join("lib/node_modules"), prefix.join("bin"))
        };
        let local = modules.join(".bin");
        fs::create_dir_all(&local).unwrap();
        let foreign = local.join("probe");
        fs::write(&foreign, "existing").unwrap();
        let run = || {
            Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(&app)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("NO_PROXY", "*")
                .args(["link", "--save", "--ignore-scripts", "--prefix"])
                .arg(&prefix)
                .args(["--fetch-retries=0", "--registry", &server.url, "--cache"])
                .arg(root.join("cache"))
                .args(specs)
                .output()
                .unwrap()
        };
        let failed = run();
        let err = String::from_utf8_lossy(&failed.stderr);
        assert!(!failed.status.success() && err.contains("EEXIST"), "{err}");
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "existing");
        let saved = fs::read_to_string(app.join("package.json")).unwrap();
        assert_eq!(saved, original);
        for name in specs {
            absent(&global.join(name));
            absent(&modules.join(name));
        }
        for name in ["first", "probe"] {
            for ext in ["", ".cmd", ".ps1"] {
                absent(&bins.join(format!("{name}{ext}")));
            }
        }
        fs::remove_file(foreign).unwrap();
        let retry = run();
        assert!(retry.status.success(), "{retry:?}");
        for name in specs {
            let linked = modules.join(name).canonicalize().unwrap();
            assert_eq!(linked, global.join(name).canonicalize().unwrap());
        }
        assert!(bins.join("probe").is_file());
        assert!(local.join("probe").is_file());
    }
}

// npm/cli 7acc3775 lib/commands/link.js resolves missing names in the
// global Arborist, then passes file: requests to the local Arborist.
#[test]
fn dry_run_resolves_the_registry_before_reporting_a_missing_global_manifest() {
    let graph = serde_json::json!({"registry":[{"name":"tool","version":"1.0.0"}]});
    let server = isolated_registry::Registry::start(&graph, false);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let prefix = root.join("global");
    let original = r#"{"name":"app","version":"1.0.0"}"#;
    manifest(&app, original);
    manifest(&root.join("lib"), r#"{"name":"lib","version":"1.0.0"}"#);
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .args([
                "link",
                "--dry-run",
                "--save",
                "--ignore-scripts",
                "--prefix",
            ])
            .arg(&prefix)
            .args(["--fetch-retries=0", "--registry", &server.url, "--cache"])
            .arg(root.join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    // npm resolves the global root before the registry request. A dry
    // run never creates a missing prefix, including on Windows where the
    // global root is the prefix itself rather than its lib subdirectory.
    let missing = run(&["--offline", "uncached"]);
    assert!(!missing.status.success(), "{missing:?}");
    let err = String::from_utf8_lossy(&missing.stderr);
    assert!(err.contains("ENOENT") && err.contains("lstat"), "{err}");
    absent(&prefix);
    let base = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    fs::create_dir_all(base).unwrap();
    let out = run(&["tool"]);
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr).replace('\\', "/");
    assert!(err.contains("ENOENT"), "{err}");
    assert!(err.contains("node_modules/tool/package.json"), "{err}");
    let out = run(&["--offline", "../lib", "uncached"]);
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("ENOTCACHED"), "{err}");
    let saved = fs::read_to_string(app.join("package.json")).unwrap();
    assert_eq!(saved, original);
    absent(&app.join("node_modules"));
    absent(&app.join("package-lock.json"));
    absent(&prefix.join("node_modules"));
    absent(&prefix.join("lib/node_modules"));
}

// npm/cli 7acc3775 lib/commands/link.js linkPkg and linkInstall resolve
// directory manifests before reporting successful registrations.
#[test]
fn missing_directory_manifests_identify_the_requested_file_before_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let prefix = root.join("store");
    fs::create_dir(&app).unwrap();
    fs::create_dir(root.join("empty")).unwrap();
    for (args, name) in [
        (&[][..], "app"),
        (&["../empty"], "empty"),
        (&["file:../missing"], "missing"),
        (&["--strict-allow-scripts", "../missing"], "missing"),
    ] {
        if !args.is_empty() {
            manifest(&app, r#"{"name":"app"}"#);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .env("npm_config_cache", root.join("cache"))
            .args(["link", "--offline", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOENT");
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.contains("Could not read package.json:"), "{summary}");
        let suffix = format!("/{name}/package.json'");
        assert!(summary.replace('\\', "/").ends_with(&suffix), "{summary}");
        absent(&app.join("node_modules"));
        absent(&root.join("missing"));
        absent(&prefix.join("node_modules"));
        absent(&prefix.join("lib/node_modules"));
    }
}

// Link.linkInstall resolves a directory's package.json before publishing
// links. npm/cli lib/utils/error-message.js retains the read-package prefix.
#[cfg(unix)]
#[test]
fn linking_an_ordinary_file_reports_the_manifest_open_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    manifest(&app, r#"{"name":"app"}"#);
    fs::write(app.join("file"), "original").unwrap();
    for spec in ["./file", "./file/sub", "file:./file/sub"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", root.join("store"))
            .env("npm_config_cache", root.join("cache"))
            .args(["link", "--json", "--offline", spec])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOTDIR");
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.starts_with("Could not read package.json: Error: ENOTDIR:"));
        let suffix = if spec == "./file" {
            "/file/package.json'"
        } else {
            "/file/sub/package.json'"
        };
        assert!(summary.ends_with(suffix), "{summary}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("syscall open"), "{err}");
        assert!(err.contains("errno -20"), "{err}");
        assert!(err.contains(summary), "{err}");
    }
    assert_eq!(fs::read(app.join("file")).unwrap(), b"original");
    absent(&app.join("node_modules"));
    absent(&root.join("store/lib/node_modules"));
}

// npm/cli@7acc3775 link.js chooses linkInstall vs linkPkg from the
// remaining arguments. A literal --json is not an empty request.
#[test]
fn literal_json_cannot_register_the_current_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let store = root.join("store");
    manifest(&app, r#"{"name":"host","version":"1.0.0"}"#);
    fs::create_dir(&store).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &store)
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_registry", "https://registry.invalid/")
            .env_remove("npm_config_json")
            .env_remove("NPM_CONFIG_JSON")
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    let literal = invoke(&["--", "--json"]);
    assert!(!literal.status.success(), "{literal:?}");
    assert!(literal.stdout.is_empty(), "{literal:?}");
    fs::write(app.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    let missing = invoke(&["./missing"]);
    assert!(!missing.status.success(), "{missing:?}");
    assert!(missing.stderr.is_empty(), "{missing:?}");
    let report: serde_json::Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    let plain = invoke(&["--no-json", "./missing"]);
    assert!(!plain.status.success(), "{plain:?}");
    assert!(plain.stdout.is_empty(), "{plain:?}");
    absent(&app.join("node_modules"));
    absent(&app.join("package-lock.json"));
    absent(&store.join("node_modules/host"));
    absent(&store.join("lib/node_modules/host"));
}
