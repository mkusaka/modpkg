//! Inspection errors and listings must respect the selected project's configuration.
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn run(mut cmd: Command, cwd: &Path, args: &[&str], status: i32, silent: bool) -> Vec<u8> {
    let home = tempfile::tempdir().unwrap();
    cmd.current_dir(cwd).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let output = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("npm_config_offline", "true")
        .env("npm_config_update_notifier", "false")
        .args(args)
        .args(silent.then_some("--silent"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
    assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
    output.stdout
}

fn checked(cwd: &Path, args: &[&str], status: i32) -> Vec<u8> {
    let actual = run(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        cwd,
        args,
        status,
        true,
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(actual, run(npm, cwd, args, status, true), "{args:?}");
    }
    actual
}

fn compare(cwd: &Path, args: &[&str], summary: Option<&str>) {
    let actual = checked(cwd, args, 1);
    let expected = summary.map_or_else(String::new, |summary| {
        let data = json!({"error":{"summary":summary,"detail":""}});
        format!("{}\n", serde_json::to_string_pretty(&data).unwrap())
    });
    assert_eq!(actual, expected.as_bytes(), "{args:?}");
}

fn workspace() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let member = root.path().join("packages/lib");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.path().join(".npmrc"), "json=true\n").unwrap();
    root
}

#[test]
fn why_follows_root_json_for_errors_from_an_implicit_workspace() {
    let root = workspace();
    let cwd = root.path().join("packages/lib/src");
    compare(
        &cwd,
        &["why", "absent"],
        Some("No dependencies found matching absent"),
    );
    for flag in ["--no-json", "--json=false"] {
        compare(&cwd, &["explain", "absent", flag], None);
    }
}

#[test]
fn workspace_errors_follow_configured_json_and_explicit_cli_overrides() {
    let root = workspace();
    for cmd in ["list", "ll", "why"] {
        let args = [cmd, "absent", "--workspace=missing"];
        compare(
            root.path(),
            &args,
            Some("No workspaces found:\n  --workspace=missing"),
        );
        compare(
            root.path(),
            &[cmd, "absent", "--workspace=missing", "--no-json"],
            None,
        );
    }
}

#[test]
fn query_forces_json_on_workspace_errors_even_with_no_json() {
    let root = workspace();
    fs::write(root.path().join(".npmrc"), "json=false\n").unwrap();
    for extra in [None, Some("--no-json")] {
        let mut args = vec!["query", ":root", "--workspace=missing"];
        args.extend(extra);
        compare(
            root.path(),
            &args,
            Some("No workspaces found:\n  --workspace=missing"),
        );
    }
}

#[test]
fn implicit_workspace_human_links_and_descriptions_use_native_layout() {
    let tmp = workspace();
    let root = tmp.path();
    let member = root.join("packages/lib");
    let cwd = member.join("src");
    let manifest = json!({
        "name":"app","version":"1.0.0","workspaces":["packages/*"],
        "description":"root heading\nsecond line"
    });
    let lib = json!({"name":"lib","version":"1.0.0","description":"workspace heading\nchild line"});
    let lock = json!({
        "name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":manifest,"packages/lib":lib,
            "node_modules/lib":{"link":true,"resolved":"packages/lib"}
        }
    });
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(member.join("package.json"), lib.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(
        root.join(".npmrc"),
        "package-lock-only=true\nunicode=false\ncolor=false\n",
    )
    .unwrap();
    let target = Path::new(".").join("packages").join("lib");
    let label = format!("lib@1.0.0 -> {}", target.display());
    let plain = String::from_utf8(checked(&cwd, &["ls"], 0)).unwrap();
    assert!(plain.ends_with(&format!("\n`-- {label}\n\n")), "{plain:?}");
    assert_eq!(
        plain.as_bytes(),
        checked(root, &["list", "--workspace=lib"], 0)
    );
    let long = String::from_utf8(checked(&cwd, &["ll"], 0)).unwrap();
    assert!(long.ends_with(&format!(
        "\n| root heading\n| second line\n`-- {label}\n    workspace heading\n    child line\n\n"
    )), "{long:?}");
    let parseable = String::from_utf8(checked(&cwd, &["ls", "--long", "--parseable"], 0)).unwrap();
    assert!(parseable.contains(":lib@1.0.0:"), "{parseable:?}");
    assert!(
        parseable.ends_with(&format!(
            "{}\n",
            target.strip_prefix(".").unwrap().display()
        )),
        "{parseable:?}"
    );
}

#[test]
fn global_long_listing_keeps_the_empty_root_description_line() {
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let prefix = tmp.path().canonicalize().unwrap().join("store");
    #[cfg(not(unix))]
    let prefix = tmp.path().join("store");
    let base = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    let dep = base.join("node_modules/demo");
    fs::create_dir_all(&dep).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","description":"child desc"}"#,
    )
    .unwrap();
    for (unicode, expected) in [
        ("--no-unicode", "\n| \n`-- demo@1.0.0\n    child desc\n\n"),
        ("--unicode", "\n│ \n└── demo@1.0.0\n    child desc\n\n"),
    ] {
        let args = [
            "ls",
            "--global",
            "--prefix",
            prefix.to_str().unwrap(),
            "--long",
            "--no-color",
            unicode,
        ];
        let output = String::from_utf8(checked(tmp.path(), &args, 0)).unwrap();
        assert_eq!(output, format!("{}{expected}", base.display()));
    }
}

#[test]
fn explain_prints_missing_fields_and_serializes_an_incomplete_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let root = tmp.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let root = tmp.path().to_owned();
    let module = root.join("node_modules/demo");
    fs::create_dir_all(&module).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"demo":"*"}}"#,
    )
    .unwrap();
    fs::write(module.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let project = checked(&root, &["why", ".", "--no-color"], 0);
    assert_eq!(
        project,
        format!("undefined@undefined\n{}\n", root.display()).as_bytes()
    );
    let dependency = checked(&root, &["why", "demo", "--no-color"], 0);
    assert_eq!(
        dependency,
        b"demo@undefined\nnode_modules/demo\n  demo@\"*\" from the root project\n"
    );
    let value = json!([{
        "name":"demo","errors":[{}],"package":{"name":"demo"},
        "location":"node_modules/demo","isWorkspace":false,
        "dependents":[{"type":"prod","name":"demo","spec":"*","from":{"location":root}}],
        "dev":false,"optional":false,"devOptional":false,"peer":false,
        "bundled":false,"overridden":false
    }]);
    let structured = checked(&root, &["explain", "demo", "--json"], 0);
    assert_eq!(
        structured,
        format!("{}\n", serde_json::to_string_pretty(&value).unwrap()).as_bytes()
    );
}

#[test]
fn silent_project_disables_stderr_but_keeps_json_errors() {
    let root = workspace();
    fs::write(root.path().join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    let member = root.path().join("packages/lib/src");
    for args in [&["why", "absent"][..], &["ls", "--workspace=missing"][..]] {
        let actual = run(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            &member,
            args,
            1,
            false,
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(actual, run(npm, &member, args, 1, false), "{args:?}");
        }
        let data: serde_json::Value = serde_json::from_slice(&actual).unwrap();
        let summary = if args[0] == "why" {
            "No dependencies found matching absent"
        } else {
            "No workspaces found:\n  --workspace=missing"
        };
        assert_eq!(data["error"]["summary"], summary);
    }
}

#[test]
fn long_json_normalizes_installed_package_metadata_without_rewriting_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let module = root.join("node_modules/demo");
    fs::create_dir_all(&module).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"1"}});
    let demo = json!({
        "name":"demo", "version":"1.0.0",
        "funding":"https://example.invalid/fund", "bin":"./cli.js",
        "scripts":{"ok":"echo ok","bad":12}, "_where":"ignored"
    })
    .to_string();
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(root.join(".npmrc"), "json=true\nlong=true\n").unwrap();
    let manifest = module.join("package.json");
    fs::write(&manifest, &demo).unwrap();
    let actual = checked(root, &["ls"], 0);
    let data: serde_json::Value = serde_json::from_slice(&actual).unwrap();
    let package = &data["dependencies"]["demo"];
    assert_eq!(
        package["funding"],
        json!({"url":"https://example.invalid/fund"})
    );
    assert_eq!(package["bin"], json!({"demo":"cli.js"}));
    assert_eq!(package["scripts"], json!({"ok":"echo ok"}));
    assert_eq!(package["_id"], "demo@1.0.0");
    assert!(package.get("_where").is_none());
    let query = checked(root, &["query", "#demo"], 0);
    let items: serde_json::Value = serde_json::from_slice(&query).unwrap();
    assert_eq!(items.as_array().unwrap().len(), 1);
    for key in ["funding", "bin", "scripts", "_id"] {
        assert_eq!(items[0][key], package[key], "{items}");
    }
    assert!(items[0].get("_where").is_none());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), demo);
}
