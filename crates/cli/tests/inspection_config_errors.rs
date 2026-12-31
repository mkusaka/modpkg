//! Inspection errors and listings must respect the selected project's configuration.
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn invoke(
    mut cmd: Command,
    cwd: &Path,
    args: &[&str],
    status: i32,
    silent: bool,
) -> std::process::Output {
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
    output
}

fn run(cmd: Command, cwd: &Path, args: &[&str], status: i32, silent: bool) -> Vec<u8> {
    let output = invoke(cmd, cwd, args, status, silent);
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
    let colored = String::from_utf8(checked(&cwd, &["ls", "lib", "--color=always"], 0)).unwrap();
    assert!(
        colored.contains("\x1b[33m\x1b[94mlib@1.0.0\x1b[39m\x1b[33m\x1b[39m -> "),
        "{colored:?}"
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
    for (selector, count) in [
        ("[_id]", 2),
        ("[_where]", 0),
        (":attr(bin,[demo])", 1),
        (":attr(funding,[url])", 1),
        (":attr(scripts,[bad])", 0),
        (":not([_id])", 0),
    ] {
        let bytes = checked(root, &["query", selector], 0);
        let selected: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(selected.len(), count, "{selector}");
        if count == 1 {
            assert_eq!(selected[0], items[0], "{selector}");
        }
    }
    assert_eq!(fs::read_to_string(&manifest).unwrap(), demo);
}

#[test]
fn root_display_distinguishes_a_folder_identity_from_the_manifest_name() {
    let tmp = tempfile::tempdir().unwrap();
    for (path, manifest, inferred, short) in [
        ("plain", None, "plain", false),
        ("blank", Some("{}"), "blank", false),
        (
            "@org/demo",
            Some(r#"{"version":"1.2.3"}"#),
            "@org/demo",
            true,
        ),
        ("explicit", Some(r#"{"name":""}"#), "explicit", true),
    ] {
        let dir = tmp.path().join(path);
        fs::create_dir_all(&dir).unwrap();
        if let Some(text) = manifest {
            fs::write(dir.join("package.json"), text).unwrap();
        }
        let version = if path == "@org/demo" { "1.2.3" } else { "" };
        let id = format!("{inferred}@{version}");
        let parseable = checked(&dir, &["ll", "--parseable"], 0);
        assert!(parseable.ends_with(format!(":{id}\n").as_bytes()));
        let listing: serde_json::Value =
            serde_json::from_slice(&checked(&dir, &["ls", "--json"], 0)).unwrap();
        assert_eq!(listing["name"].as_str(), short.then_some(inferred));
        let long: serde_json::Value =
            serde_json::from_slice(&checked(&dir, &["ll", "--json"], 0)).unwrap();
        let explicit = path == "explicit";
        assert_eq!(long["name"], if explicit { "" } else { inferred });
        let query: serde_json::Value =
            serde_json::from_slice(&checked(&dir, &["query", ":root"], 0)).unwrap();
        assert_eq!(query[0]["pkgid"], id);
        assert_eq!(query[0]["name"].as_str(), explicit.then_some(""));
    }
}

#[test]
fn querying_multiple_workspaces_only_deduplicates_physical_targets() {
    let tmp = workspace();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"absent":"^1","demo":"1"}});
    let mut packages = json!({"":app, "node_modules/demo":{"version":"1.0.0"}});
    for name in ["lib", "other"] {
        let location = format!("packages/{name}");
        let member = json!({"name":name, "version":"1.0.0"});
        fs::create_dir_all(root.join(&location)).unwrap();
        fs::write(
            root.join(&location).join("package.json"),
            member.to_string(),
        )
        .unwrap();
        packages[location.as_str()] = member;
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":location});
    }
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":packages}).to_string(),
    )
    .unwrap();
    for (selector, count) in [(":root", 3), (":missing", 3), ("#demo", 1)] {
        let expectation = format!("--expect-result-count={count}");
        let actual = checked(
            root,
            &[
                "query",
                selector,
                "--package-lock-only",
                "--workspaces",
                "--include-workspace-root",
                &expectation,
            ],
            0,
        );
        let items: Vec<serde_json::Value> = serde_json::from_slice(&actual).unwrap();
        assert_eq!(items.len(), count, "{selector}");
        assert!(items.iter().all(|item| item == &items[0]));
    }
}

#[test]
fn a_virtual_root_gets_a_manifest_name_before_normalization() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("fixture");
    fs::create_dir(&dir).unwrap();
    for pkg in [json!({}), json!({"version":"1.2.3"})] {
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        fs::write(
            dir.join("package-lock.json"),
            json!({"lockfileVersion":3,"packages":{"":pkg}}).to_string(),
        )
        .unwrap();
        for args in [
            &["ll", "--json", "--package-lock-only"][..],
            &["query", ":root", "--package-lock-only"][..],
        ] {
            let report: serde_json::Value =
                serde_json::from_slice(&checked(&dir, args, 0)).unwrap();
            let record = if args[0] == "query" {
                &report[0]
            } else {
                &report
            };
            assert_eq!(record["name"], "fixture");
            assert_eq!(
                record["_id"].as_str(),
                pkg.get("version").map(|_| "fixture@1.2.3")
            );
        }
    }
}

#[test]
fn empty_and_dash_prefixed_inspection_filters_are_literal() {
    let dir = workspace();
    for selector in ["--workspace=", "--workspace=-x"] {
        let summary = format!("No workspaces found:\n  {selector}");
        for cmd in ["list", "why", "query"] {
            compare(
                dir.path(),
                &[cmd, "absent", selector, "--json"],
                Some(&summary),
            );
        }
    }
}

#[test]
fn requested_workspace_requires_a_project_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let dir = tmp.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let dir = tmp.path().to_owned();
    let file = dir.join("package.json");
    let status = if cfg!(windows) { -4058 } else { 254 };
    for cmd in ["list", "why", "query"] {
        let args = [cmd, "absent", "--workspace=x", "--json"];
        let bytes = run(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            &dir,
            &args,
            status,
            true,
        );
        let expected = json!({"error":{
            "code":"ENOENT",
            "summary":format!("Could not read package.json: Error: ENOENT: no such file or directory, open '{}'",file.display()),
            "detail":"This is related to mod not being able to find a file."
        }});
        let actual = String::from_utf8(bytes).unwrap();
        assert_eq!(
            actual,
            format!("{}\n", serde_json::to_string_pretty(&expected).unwrap())
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(
                actual
                    .replace("related to mod not", "related to npm not")
                    .as_bytes(),
                run(npm, &dir, &args, status, true)
            );
        }
    }
    assert!(!file.exists());
}

#[test]
fn missing_workspace_operands_use_nopt_defaults_before_a_separator() {
    let dir = workspace();
    for args in [
        &["ls", "--silent", "--json", "-w"][..],
        &["ll", "--silent", "--json", "--workspace", "--"][..],
        &["why", "demo", "--json", "--silent", "--workspace"][..],
        &["query", ":scope", "--silent", "-w", "--"][..],
    ] {
        let actual = run(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            dir.path(),
            args,
            1,
            false,
        );
        let data: serde_json::Value = serde_json::from_slice(&actual).unwrap();
        assert_eq!(
            data["error"]["summary"],
            "No workspaces found:\n  --workspace=true"
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(actual, run(npm, dir.path(), args, 1, false), "{args:?}");
        }
    }
}

#[test]
fn query_id_accepts_the_project_folder_without_replacing_its_package_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("alias");
    let dep = root.join("node_modules/alias");
    fs::create_dir_all(&dep).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"alias":"npm:real@^1.0.0"}});
    let package = json!({"name":"real","version":"1.0.0"});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(dep.join("package.json"), package.to_string()).unwrap();
    for (selector, names) in [
        ("#alias", &["app", "real"][..]),
        ("#app", &["app"][..]),
        ("#real", &["real"][..]),
        ("[name=alias]", &[][..]),
    ] {
        let bytes = checked(&root, &["query", selector], 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let actual: Vec<_> = items.iter().map(|n| n["name"].as_str().unwrap()).collect();
        assert_eq!(actual, names, "{selector}");
    }
}

#[test]
fn query_path_resolves_absolute_globs_and_parent_segments_from_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    let dep = root.join("node_modules/@scope/demo");
    fs::create_dir_all(&dep).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"@scope/demo":"1"}});
    let package = json!({"name":"@scope/demo","version":"1.0.0"});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(dep.join("package.json"), package.to_string()).unwrap();

    // :path resolves selectors lexically. Use the same spelling for the
    // working directory and selector, including Windows 8.3 temp paths.
    let real = root.canonicalize().unwrap();
    let cwd = Path::new(real.to_str().unwrap().trim_start_matches(r"\\?\"));
    if cfg!(windows) && cwd != root {
        let short = root.to_string_lossy().replace('\\', "/");
        let selector = format!(":path({short})");
        let bytes = checked(&root, &["query", &selector], 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(items.len(), 1, "{selector}");
        assert_eq!(items[0]["name"], "app");
    }
    let root = cwd.to_path_buf();
    let path = root.to_string_lossy().replace('\\', "/");
    for (value, expected) in [
        (path.clone(), "app"),
        (format!("{path}/node_modules/@scope/*"), "@scope/demo"),
        ("../app/node_modules/@scope/demo".into(), "@scope/demo"),
        (
            "node_modules/../node_modules/@scope/demo".into(),
            "@scope/demo",
        ),
    ] {
        let selector = format!(":path({value})");
        let bytes = checked(&root, &["query", &selector], 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(items.len(), 1, "{selector}");
        assert_eq!(items[0]["name"], expected, "{selector}");
    }
    for selector in [
        r#":path("node_modules/@scope/demo")"#,
        ":path('node_modules/@scope/demo')",
    ] {
        assert_eq!(checked(&root, &["query", selector], 0), b"[]\n");
    }
}

#[test]
fn query_reports_selector_errors_even_after_an_empty_filter() {
    let root = workspace();
    for (selector, code, summary) in [
        (
            "invalid",
            "EQUERYNOSELECTOR",
            "`tag` is not a supported selector.",
        ),
        (
            "#absent:bogus",
            "EQUERYNOPSEUDO",
            "`:bogus` is not a supported pseudo selector.",
        ),
        (
            "#absent.unsupported",
            "EQUERYNODEPTYPE",
            "`.unsupported` is not a supported dependency type.",
        ),
        (
            ":attr(foo,bar)",
            "EQUERYATTR",
            "`:attr` pseudo-class expects an attribute matcher as the last value",
        ),
        (
            ":semver(garbage)",
            "EQUERYINVALIDSEMVER",
            "`garbage` is not a valid semver version or range",
        ),
        (
            ":semver(1,[version],invalid)",
            "EQUERYINVALIDOPERATOR",
            "`semver.invalid` is not a supported operator.",
        ),
    ] {
        let bytes = checked(root.path(), &["query", selector, "--no-json"], 1);
        let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            report,
            json!({"error":{"code":code,"summary":summary,"detail":""}}),
            "{selector}"
        );
    }
}

#[test]
fn query_semver_accepts_either_operand_order_and_quoted_operators() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"2.0.0","engines":{"node":">=18"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    for (args, count) in [
        ("[version],^2.0.0", 1),
        ("[version],1.0.0,gt", 1),
        (":attr(engines,[node]),19.0.0", 1),
        (r#"1.0.0,[version],"gt""#, 1),
        ("1,[absent],unknown", 0),
    ] {
        let selector = format!(":semver({args})");
        let bytes = checked(root, &["query", &selector], 0);
        let selected: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(selected.len(), count, "{selector}");
    }
    for (args, code) in [
        ("[version],[engines]", "ESEMVERVALUE"),
        ("1,[version],[gt]", "ESEMVERFUNC"),
        (r#""2.0.0""#, "EQUERYINVALIDSEMVER"),
    ] {
        let selector = format!(":semver({args})");
        let bytes = checked(root, &["query", &selector], 1);
        let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(report["error"]["code"], code, "{selector}");
    }
}

#[test]
fn malformed_query_delimiters_report_uncoded_parser_errors() {
    let root = workspace();
    for (selector, summary) in [
        (":attr(foo,[x)", "Expected a closing square bracket."),
        ("]", "Expected an opening square bracket."),
        (":is(#x", "Expected a closing parenthesis."),
        (":has([foo]) )", "Expected an opening parenthesis."),
        (r#"[name="x]"#, "Unclosed quote"),
    ] {
        compare(root.path(), &["query", selector], Some(summary));
    }
}

#[test]
fn query_rejects_unescaped_css_punctuation_before_matching_inventory() {
    let project = dependency_project();
    let root = project.path();
    for selector in ["#prod!", "#absent:is(!#dev)", ":path(node_modules/!(prod))"] {
        compare(
            root,
            &["query", selector],
            Some(r"Unexpected '!'. Escaping special characters with \ may help."),
        );
    }
    compare(
        root,
        &["query", "#dev, #opt;"],
        Some("Expected a backslash preceding the semicolon."),
    );
    compare(
        root,
        &["query", ":path(node_modules/[!d]*)"],
        Some(r#"Unexpected "!" found."#),
    );
    compare(
        root,
        &["query", ":path(**/node_modules/[[:alpha:]]*)"],
        Some(r#"Unexpected "[" found."#),
    );
    for selector in [r"#prod\!", r"#prod\;", r#"[name="prod!;"]"#] {
        assert_eq!(checked(root, &["query", selector], 0), b"[]\n");
    }
}

#[test]
fn query_distinguishes_falsy_values_from_missing_attribute_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({
        "name":"app", "version":"2.0.0", "private":false, "score":0,
        "labels":["",0,"str"], "numbers":[1,2], "data":{"flag":false}
    });
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    for (selector, count) in [
        ("[score=0]", 0),
        (r#"[score=""]"#, 1),
        (r#"[private=""]"#, 1),
        (r#"[unknown=""]"#, 1),
        (r#":attr(data,[flag=""])"#, 1),
        (r#":attr(absent,[flag=""])"#, 0),
        (r#"[labels=""]"#, 0),
        (r#"[labels="0"]"#, 0),
        (r#"[numbers="1"]"#, 1),
    ] {
        let bytes = checked(root, &["query", selector], 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(items.len(), count, "{selector}");
    }
}

#[test]
fn explain_and_query_parse_listing_flags_without_changing_their_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let module = root.join("node_modules/demo");
    fs::create_dir_all(&module).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"1"}});
    let demo = json!({"name":"demo","version":"1.0.0"});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(module.join("package.json"), demo.to_string()).unwrap();
    let expected = checked(root, &["explain", "demo", "--json"], 0);
    for args in [
        &["--save-dev", "false", "why", "--json", "demo"][..],
        &["why", "--no-save", "-E", "true", "--json", "demo"][..],
        &["why", "--json", "--package-lock-only", "true", "demo"][..],
        &["why", "--all", "true", "demo", "--long", "--json"][..],
        &["explain", "--depth", "0", "--json", "demo"][..],
        &["why", "-l", "-p", "-a", "demo", "--json"][..],
        &["why", "--link", "--no-unicode", "demo", "--json"][..],
        &["why", "--json", "--no-package-lock", "demo"][..],
    ] {
        assert_eq!(checked(root, args, 0), expected, "{args:?}");
    }
    let expected = checked(root, &["query", "#demo"], 0);
    for args in [
        &["--save", "true", "query", "-O", "false", "#demo"][..],
        &["query", "--save-peer=false", "--save-bundle", "#demo"][..],
        &["query", "--all", "--long", "--parseable", "#demo"][..],
        &["query", "--depth", "0", "#demo"][..],
        &["query", "--link", "--unicode", "#demo"][..],
        &["query", "--long", "false", "--no-all", "#demo"][..],
        &["query", "-a", "-l", "-p", "#demo"][..],
        &["query", "--package", "example", "#demo"][..],
        &["query", "--package=demo", "#demo"][..],
        &["query", "--omit", "dev", "#demo"][..],
        &["query", "--no-package-lock", "#demo"][..],
        &[
            "query",
            "--no-fund",
            "--no-audit",
            "--ignore-scripts",
            "#demo",
        ][..],
    ] {
        assert_eq!(checked(root, args, 0), expected, "{args:?}");
    }
    assert_eq!(
        checked(root, &["ls", "--json", "--package-lock=false"], 0),
        checked(root, &["ls", "--json"], 0),
    );
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn an_absent_query_selector_still_applies_result_expectations() {
    let dir = workspace();
    for (args, expected) in [
        (&["query"][..], 0),
        (&["query", "--no-json"][..], 0),
        (&["query", "--expect-result-count=0"][..], 0),
        (&["query", "--expect-results"][..], 1),
    ] {
        assert_eq!(checked(dir.path(), args, expected), b"[]\n");
    }
}

fn usage_summary(cwd: &Path, args: &[&str], command: &str) -> String {
    let bytes = run(Command::new(env!("CARGO_BIN_EXE_mod")), cwd, args, 1, true);
    let actual: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(actual["error"]["code"], "EUSAGE");
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let expected = String::from_utf8(run(npm, cwd, args, 1, true))
            .unwrap()
            .replace(&format!("npm {command}"), &format!("mod {command}"))
            .replace(
                &format!("npm help {command}"),
                &format!("mod help {command}"),
            )
            .replace("`npm ", "`mod ");
        assert_eq!(bytes, expected.as_bytes(), "{args:?}");
    }
    actual["error"]["summary"].as_str().unwrap().to_owned()
}

#[test]
fn empty_explain_and_why_use_the_command_reference_and_project_json() {
    let dir = workspace();
    for args in [&["explain"][..], &["why", "--json"][..]] {
        let summary = usage_summary(dir.path(), args, "explain");
        assert!(summary.contains("Usage:\nmod explain <package-spec>"));
        assert!(summary.contains("alias: why"));
    }
}

#[test]
fn query_without_a_required_lock_includes_the_full_command_reference() {
    let dir = workspace();
    for args in [
        &["query", ":root", "--package-lock-only"][..],
        &["query", "*", "--package-lock-only", "--workspace=lib"][..],
    ] {
        let summary = usage_summary(dir.path(), args, "query");
        assert!(
            summary
                .starts_with("A package-lock.json file is required in package-lock-only mode\n\n")
        );
        assert!(summary.contains("Usage:\nmod query <selector>"));
        assert!(!dir.path().join("package-lock.json").exists());
    }
}

#[test]
fn explain_distinguishes_an_install_slot_from_the_declared_package_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let module = root.join("node_modules/demo");
    fs::create_dir_all(&module).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"*"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let path = module.join("package.json");
    for package in [
        json!({"version":"1.0.0","bin":"./cli.js"}),
        json!({"name":null,"version":"1.0.0"}),
    ] {
        let manifest = package.to_string();
        fs::write(&path, &manifest).unwrap();
        for spec in ["demo", "demo@1"] {
            let summary = format!("No dependencies found matching {spec}");
            compare(root, &["why", "--json", spec], Some(&summary));
        }
        let explanation: serde_json::Value = serde_json::from_slice(&checked(
            root,
            &["explain", "--json", "node_modules/demo"],
            0,
        ))
        .unwrap();
        assert_eq!(explanation[0]["name"], "demo");
        assert_eq!(explanation[0]["errors"], json!([{}]));
        let observed = &explanation[0]["package"];
        assert_eq!(observed.get("name"), package.get("name"));
        assert!(observed.get("bin").is_none());
        assert!(observed.get("_id").is_none());

        let listing: serde_json::Value =
            serde_json::from_slice(&checked(root, &["ll", "--json"], 0)).unwrap();
        assert_eq!(listing["dependencies"]["demo"]["version"], "1.0.0");
        let result: serde_json::Value =
            serde_json::from_slice(&checked(root, &["query", "#demo"], 0)).unwrap();
        assert_eq!(result[0]["pkgid"], "demo@1.0.0");
        assert_eq!(result[0].get("name"), package.get("name"));
        assert_eq!(fs::read_to_string(&path).unwrap(), manifest);
    }
}

#[test]
fn incomplete_explanation_uses_normalized_manifest_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let module = root.join("node_modules/demo");
    fs::create_dir_all(&module).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"*"}});
    let demo = json!({
        "name":"demo", "funding":"https://example.invalid/fund", "bin":"./cli.js",
        "scripts":{"test":"echo test","bad":1}, "_where":"literal"
    });
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(module.join("package.json"), demo.to_string()).unwrap();
    let rows: serde_json::Value =
        serde_json::from_slice(&checked(root, &["why", "demo", "--json"], 0)).unwrap();
    assert_eq!(
        rows[0]["package"],
        json!({
            "name":"demo","funding":{"url":"https://example.invalid/fund"},
            "bin":{"demo":"cli.js"},"scripts":{"test":"echo test"}
        })
    );
}

#[test]
fn explaining_an_empty_install_slot_keeps_the_manifest_read_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"*"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::create_dir_all(root.join("node_modules/demo")).unwrap();
    compare(
        root,
        &["why", "--json", "demo"],
        Some("No dependencies found matching demo"),
    );
    let rows: serde_json::Value =
        serde_json::from_slice(&checked(root, &["why", "--json", "node_modules/demo"], 0)).unwrap();
    assert_eq!(rows[0]["package"], json!({}));
    let error = &rows[0]["errors"][0];
    assert_eq!(error["code"], "ENOENT");
    assert_eq!(error["errno"], if cfg!(windows) { -4058 } else { -2 });
    assert_eq!(error["syscall"], "open");
    assert!(Path::new(error["path"].as_str().unwrap()).ends_with("node_modules/demo/package.json"));
}

#[test]
fn explain_reports_json_parse_positions_in_utf16_without_echoing_input() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"demo":"*"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let module = root.join("node_modules/demo");
    fs::create_dir_all(&module).unwrap();
    let path = module.join("package.json");
    for (input, expected) in [
        ("{", 1),
        ("{\n", 2),
        ("{\"name\":\"\u{1f48e}\",\n bad}", 15),
        (r#"{"name":"x","v":1,}"#, 18),
        (r#"{"name":unquoted}"#, 0),
    ] {
        fs::write(&path, input).unwrap();
        let rows: serde_json::Value =
            serde_json::from_slice(&checked(root, &["why", "--json", "node_modules/demo"], 0))
                .unwrap();
        let error = &rows[0]["errors"][0];
        assert_eq!(error["code"], "EJSONPARSE");
        assert_eq!(error["position"], expected, "{input:?}");
        assert_eq!(error["systemError"], json!({}));
        assert_eq!(rows[0]["package"], json!({}));
        assert!(error.get("message").is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
    }
}

#[test]
fn missing_node_filters_and_parent_edges_match_query() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("node_modules/a");
    fs::create_dir_all(&dir).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"top":"1","a":"1"}});
    let dep = json!({"name":"a","version":"1.0.0","dependencies":{"under-a":"*"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(dir.join("package.json"), dep.to_string()).unwrap();
    for (selector, expected) in [
        (":missing.dev", &["top", "under-a"][..]),
        ("#a:missing", &["top", "under-a"][..]),
        ("#a > :missing", &["under-a"][..]),
        (":missing:not(#top)", &["under-a"][..]),
        (":missing:not(:missing)", &["top", "under-a"][..]),
        (":missing:invalid", &[][..]),
        (":missing:has(:root)", &["top", "under-a"][..]),
    ] {
        let bytes = checked(root, &["query", selector], 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let names: Vec<_> = items
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, expected, "{selector}");
        assert!(
            items
                .iter()
                .all(|item| item["queryContext"]["missing"] == true)
        );
    }
}

#[test]
fn query_sorts_installed_and_virtual_locations_with_english_collation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut app = json!({"name":"root","version":"1.0.0","dependencies":{}});
    let mut packages = json!({"":{}});
    for name in [
        "a.foo", "a-foo", "a_foo", "afoo", "a10", "a2", "@demo/x", "Zebra", "abc",
    ] {
        let location = format!("node_modules/{name}");
        let folder = root.join(&location);
        fs::create_dir_all(&folder).unwrap();
        let child = json!({"name":name,"version":"1.0.0"});
        fs::write(folder.join("package.json"), child.to_string()).unwrap();
        app["dependencies"][name] = json!("1");
        packages[location] = json!({"version":"1.0.0"});
    }
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    packages[""] = app;
    let lock = json!({"lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for args in [
        &["query", ":root > *"][..],
        &["query", ":root > *", "--package-lock-only"][..],
    ] {
        let bytes = checked(root, args, 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let names: Vec<_> = items
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "@demo/x", "a_foo", "a-foo", "a.foo", "a10", "a2", "abc", "afoo", "Zebra"
            ]
        );
    }
}

#[test]
fn query_distinguishes_package_and_nested_selector_scopes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("node_modules/a");
    fs::create_dir_all(&dir).unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"a":"1"}});
    let dep = json!({"name":"a","version":"1.0.0"});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(dir.join("package.json"), dep.to_string()).unwrap();
    for (selector, expected) in [
        (":is(:root)", &[][..]),
        (":not(:scope)", &["app", "a"][..]),
        (":scope:not(:root)", &["app"][..]),
        (":is(:root,#a)", &["a"][..]),
        (":has(:scope)", &["app", "a"][..]),
        (":has(:root)", &["app"][..]),
        (":has(:is(:scope))", &[][..]),
    ] {
        let bytes = checked(root, &["query", selector], 0);
        let items: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let names: Vec<_> = items
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, expected, "{selector}");
    }
}

#[test]
fn query_nested_missing_matches_fail_only_when_package_fields_are_required() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    fs::write(&path, r#"{"name":"app","version":"1.0.0"}"#).unwrap();
    assert_eq!(checked(root, &["query", ":is(:missing)"], 0), b"[]\n");
    fs::write(
        &path,
        r#"{"name":"app","version":"1.0.0","dependencies":{"top":"1"}}"#,
    )
    .unwrap();
    for selector in [
        ":is(:missing):root",
        ":is(:missing):link",
        ":is(:missing):not(*)",
    ] {
        assert_eq!(checked(root, &["query", selector], 0), b"[]\n");
    }
    for selector in [
        ":is(:missing)",
        ":is(:missing,.prod)",
        ":missing:is(:missing)",
        ":is(:missing):not(:missing)",
    ] {
        compare(
            root,
            &["query", selector],
            Some("Cannot destructure property 'location' of 'node.target' as it is undefined."),
        );
    }
    for (selector, key) in [
        (":is(:missing)#top", "name"),
        (":is(:missing)[version]", "version"),
        (":is(:missing):empty", "size"),
        (":is(:missing):private", "private"),
        (":is(:missing):deduped", "edgesIn"),
        (":is(:missing):path(.)", "replace"),
    ] {
        compare(
            root,
            &["query", selector],
            Some(&format!(
                "Cannot read properties of undefined (reading '{key}')"
            )),
        );
    }
}

#[test]
fn local_install_slots_are_sorted_by_full_package_id_with_english_collation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    let names = [
        "æther",
        "alpha",
        "delta",
        "øzone",
        "remark-gfm",
        "remark",
        "remarks",
        "ßet",
        "Zebra",
    ];
    for name in names.iter().rev() {
        let path = root.join("node_modules").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    for alias in ["ls", "ll"] {
        let data: serde_json::Value =
            serde_json::from_slice(&checked(root, &[alias, "--json"], 0)).unwrap();
        let keys: Vec<_> = data["dependencies"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, names);
    }
    let output = String::from_utf8(checked(root, &["list", "--parseable"], 0)).unwrap();
    let slots: Vec<_> = output
        .lines()
        .skip(1)
        .map(|line| Path::new(line).file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(slots, names);
}

fn dependency_project() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"prod":"1"},
        "devDependencies":{"dev":"1"},"optionalDependencies":{"opt":"1"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    for name in ["prod", "dev", "opt"] {
        let dir = root.join("node_modules").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    tmp
}

fn check_list_filters(cases: &[(&[&str], &str)]) {
    let tmp = dependency_project();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "omit[]=dev\n").unwrap();
    for &(flags, expected) in cases {
        let mut args = vec!["ls", "--json"];
        args.extend_from_slice(flags);
        let data: serde_json::Value = serde_json::from_slice(&checked(root, &args, 0)).unwrap();
        let keys = data["dependencies"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(keys.join(","), expected, "{args:?}");
    }
}

#[test]
fn inspection_list_validation_drops_invalid_items_but_overrides_inherited_arrays() {
    check_list_filters(&[
        (&["--omit=prod"][..], "dev,opt,prod"),
        (&["--omit=dev,peer"][..], "dev,opt,prod"),
        (&["--omit=dev", "--omit=prod"][..], "opt,prod"),
        (&["--omit=dev", "--include=dev,prod"][..], "opt,prod"),
        (&["--omit=optional", "--omit=prod"][..], "dev,prod"),
    ]);
}

#[test]
fn inspection_negated_lists_consume_only_typed_operands() {
    check_list_filters(&[
        (&["--no-omit"][..], "dev,opt,prod"),
        (&["--no-omit=optional"][..], "dev,prod"),
        (&["--no-no-omit=optional"][..], "dev,prod"),
        (&["--no-omit=prod"][..], "prod"),
        (&["--include=other"][..], "opt,prod"),
    ]);
}

#[test]
fn inspection_legacy_dependency_options_accept_nullable_values() {
    check_list_filters(&[
        (&["--only=prod", "--also=development"][..], "dev,opt,prod"),
        (
            &["--only=prod", "--also=development", "--also=bad"][..],
            "opt,prod",
        ),
        (&["--no-only=production"][..], "opt,prod"),
        (&["--no-also"][..], "opt,prod"),
        (&["--production=null"][..], "opt,prod"),
        (&["--optional=null"][..], "opt,prod"),
        (&["--production=prod"][..], "prod"),
        (&["--install-links=prod"][..], "prod"),
        (&["--dev=dev"][..], "dev"),
    ]);
}

#[test]
fn query_and_explain_recognize_invalid_lists_and_extra_operands() {
    let tmp = dependency_project();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "omit[]=dev\n").unwrap();
    for args in [
        &["why", "dev", "--json", "--include=other"][..],
        &["query", "#prod", "--omit=bad"][..],
        &["query", "--no-omit=#prod"][..],
    ] {
        let data: Vec<serde_json::Value> = serde_json::from_slice(&checked(root, args, 0)).unwrap();
        assert_eq!(data.len(), 1, "{args:?}");
    }
}

#[test]
fn invalid_dependency_choices_warn_without_disclosing_arbitrary_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    let args = ["ls", "--json", "--omit=prod", "--include=dev,peer"];
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &args,
        0,
        false,
    );
    let warnings = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        warnings,
        concat!(
            "mod warn invalid config omit=\"prod\" set in command line options\n",
            "mod warn invalid config Must be one or more of: dev, optional, peer\n",
            "mod warn invalid config include=\"dev,peer\" set in command line options\n",
            "mod warn invalid config Must be one or more of: prod, dev, optional, peer\n",
        )
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let reference = invoke(npm, root, &args, 0, false);
        assert_eq!(output.stdout, reference.stdout);
        assert_eq!(
            warnings,
            String::from_utf8(reference.stderr)
                .unwrap()
                .replace("npm warn ", "mod warn ")
        );
    }
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &["ls", "--omit=unrelated/path"],
        0,
        false,
    );
    let warnings = String::from_utf8(output.stderr).unwrap();
    assert!(!warnings.contains("unrelated/path"));
    assert!(warnings.contains("omit=(protected)"));
}

#[test]
fn configuration_arrays_and_listing_filters_agree_on_literal_commas() {
    let tmp = dependency_project();
    let root = tmp.path();
    for (rc, flags, omit, names) in [
        (
            "omit=dev,optional\n",
            &[][..],
            json!(["dev,optional"]),
            "dev,opt,prod",
        ),
        (
            "omit[]=dev\nomit[]=optional\nomit[]=dev\n",
            &[][..],
            json!(["dev", "optional"]),
            "prod",
        ),
        (
            "omit[]=dev\ninclude[]=dev,prod\n",
            &[][..],
            json!(["dev"]),
            "opt,prod",
        ),
        (
            "omit[]=dev\n",
            &["--omit=dev,optional"][..],
            json!([]),
            "dev,opt,prod",
        ),
        (
            "omit=dev,optional\n",
            &["--omit=dev", "--omit=optional", "--omit=dev"][..],
            json!(["dev", "optional"]),
            "prod",
        ),
        (
            "omit[]=dev\nomit[]=optional\n",
            &["--include=dev", "--include=dev"][..],
            json!(["optional"]),
            "dev,prod",
        ),
    ] {
        fs::write(root.join(".npmrc"), rc).unwrap();
        let mut args = vec!["config", "list", "--json"];
        args.extend_from_slice(flags);
        let check = |command: Command| {
            let data: serde_json::Value =
                serde_json::from_slice(&run(command, root, &args, 0, true)).unwrap();
            assert_eq!(data["omit"], omit, "{rc:?} {args:?}");
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            check(npm);
        }
        let mut args = vec!["ls", "--json"];
        args.extend_from_slice(flags);
        let data: serde_json::Value = serde_json::from_slice(&checked(root, &args, 0)).unwrap();
        let keys = data["dependencies"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(keys.join(","), names, "{rc:?} {args:?}");
    }
}

#[test]
fn inherited_invalid_entries_warn_even_when_cli_replaces_the_list() {
    let tmp = dependency_project();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "omit[]=dev,optional\nomit[]=peer\ninclude[]=bogus\n",
    )
    .unwrap();
    let args = ["ls", "--json", "--omit=dev"];
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &args,
        0,
        false,
    );
    let warnings = String::from_utf8(output.stderr).unwrap();
    assert!(warnings.contains("omit=\"dev,optional\" set in "));
    assert!(warnings.contains("include=\"bogus\" set in "));
    assert_eq!(warnings.lines().count(), 4);
    assert!(!warnings.contains("peer\" set in "));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let reference = invoke(npm, root, &args, 0, false);
        assert_eq!(output.stdout, reference.stdout);
        let normalize = |text: &str| {
            text.replace("\\\\?\\", "")
                .replace("npm warn ", "mod warn ")
        };
        assert_eq!(
            normalize(&warnings),
            normalize(&String::from_utf8(reference.stderr).unwrap())
        );
    }
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &["ls", "--loglevel=error"],
        0,
        false,
    );
    assert!(output.stderr.is_empty());
    fs::write(root.join(".npmrc"), "omit=unrelated/path\n").unwrap();
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &["ls"],
        0,
        false,
    );
    let warnings = String::from_utf8(output.stderr).unwrap();
    assert!(warnings.contains("omit=(protected)"));
    assert!(!warnings.contains("unrelated/path"));
}

#[test]
fn listing_booleans_leave_inline_package_names_as_operands() {
    let tmp = dependency_project();
    let root = tmp.path();
    for flag in [
        "--all=dev",
        "--no-all=dev",
        "--no-no-all=dev",
        "--long=dev",
        "-a=dev",
        "-l=dev",
        "--json=dev",
        "--no-package-lock-only=dev",
    ] {
        let data: serde_json::Value =
            serde_json::from_slice(&checked(root, &["ls", "--json", flag], 0)).unwrap();
        let deps = data["dependencies"].as_object().unwrap();
        assert_eq!(deps.len(), 1, "{flag}");
        assert_eq!(deps["dev"]["version"], "1.0.0", "{flag}");
    }
    for args in [
        &["why", "--json", "--long=dev"][..],
        &["explain", "--json", "--all=dev"][..],
        &["query", "--no-all=#dev"][..],
        &["query", "--long=#dev"][..],
        &["query", "--expect-results=#dev"][..],
    ] {
        let data: Vec<serde_json::Value> = serde_json::from_slice(&checked(root, args, 0)).unwrap();
        assert_eq!(data.len(), 1, "{args:?}");
        assert_eq!(data[0]["name"], "dev");
    }
    // Preserve tokens after the separator, including embedded equals signs.
    let literal = |cmd| {
        run(
            cmd,
            root,
            &["ls", "--json", "--silent", "--", "--all=dev"],
            1,
            false,
        )
    };
    let output = literal(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(output, literal(npm));
    }
    let data: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(data["error"]["code"], "EINVALIDTAGNAME");
    assert!(
        data["error"]["summary"]
            .as_str()
            .unwrap()
            .contains("--all=dev")
    );
    assert!(data.get("dependencies").is_none());
}

#[test]
fn non_iterable_dependency_settings_fail_before_command_execution() {
    let tmp = dependency_project();
    let root = tmp.path();
    let rc = root.join(".npmrc");
    let summary = "boolean true is not iterable (cannot read property Symbol(Symbol.iterator))";
    fs::write(&rc, "omit=true\n").unwrap();
    for args in [
        &["config", "list", "--json"][..],
        &["ls", "--json", "--omit=dev"][..],
        &["why", "dev", "--json"][..],
        &["query", ":root", "--json"][..],
        &["outdated", "--offline", "--json"][..],
    ] {
        compare(root, args, Some(summary));
    }
    compare(root, &["query", ":root"], None);
    for (raw, error) in [
        ("include=true", summary),
        (
            "omit='1'",
            "number 1 is not iterable (cannot read property Symbol(Symbol.iterator))",
        ),
        ("omit=true\nproduction=true", "omit.push is not a function"),
        (
            "include=true\nomit[]=dev",
            "include.includes is not a function",
        ),
    ] {
        fs::write(&rc, raw).unwrap();
        compare(root, &["ls", "--json"], Some(error));
        assert_eq!(fs::read_to_string(&rc).unwrap(), raw);
    }
}

#[test]
fn falsy_scalar_omit_is_empty_while_bracketed_literals_remain_entries() {
    let tmp = dependency_project();
    let root = tmp.path();
    for value in ["false", "null", "'0'"] {
        fs::write(root.join(".npmrc"), format!("omit={value}\n")).unwrap();
        let bytes = checked(root, &["ls", "--json"], 0);
        let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(data["dependencies"].as_object().unwrap().len(), 3);
    }
    fs::write(root.join(".npmrc"), "omit[]=true\nomit[]=dev\n").unwrap();
    let args = ["ls", "--json"];
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &args,
        0,
        false,
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("omit=true set in "));
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(data["dependencies"].get("dev").is_none());
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let reference = invoke(npm, root, &args, 0, false);
        assert_eq!(output.stdout, reference.stdout);
        assert!(String::from_utf8_lossy(&reference.stderr).contains("omit=true set in "));
    }
}

#[test]
fn ls_parses_filters_only_until_an_installed_node_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
    let select = |args: &[&str], status| {
        let mut cmd = vec!["ls", "--json", "--silent", "--"];
        cmd.extend_from_slice(args);
        let bytes = run(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            root,
            &cmd,
            status,
            false,
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(bytes, run(npm, root, &cmd, status, false), "{args:?}");
        }
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
    };
    assert_eq!(select(&["--all=dev"], 1), json!({"name":"root"}));
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","dependencies":{"demo":"1"}}"#,
    )
    .unwrap();
    let child = root.join("node_modules/demo");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    assert_eq!(
        select(&["demo@^1", "--all=dev"], 0)["dependencies"]["demo"]["version"],
        "1.0.0"
    );
    assert_eq!(
        select(&["--all=dev", "demo"], 1)["error"]["code"],
        "EINVALIDTAGNAME"
    );
    assert_eq!(
        select(&["@bad@tag"], 1)["error"]["code"],
        "EINVALIDPACKAGENAME"
    );
}

#[test]
fn ls_long_reports_missing_human_descriptions_before_filtering() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("node_modules/demo");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    for kind in ["dependencies", "optionalDependencies"] {
        let mut app = json!({"name":"app","version":"1.0.0","devDependencies":{"demo":"1"}});
        app[kind] = json!({"absent":"1"});
        fs::write(root.join("package.json"), app.to_string()).unwrap();
        let args = ["ls", "--long", "demo"];
        let output = invoke(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            root,
            &args,
            1,
            false,
        );
        assert!(output.stdout.is_empty());
        let expected = "Cannot read properties of undefined (reading 'description')";
        assert_eq!(
            String::from_utf8(output.stderr).unwrap().trim(),
            format!("mod error {expected}")
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            let reference = invoke(npm, root, &args, 1, false);
            assert!(reference.stdout.is_empty());
            assert_eq!(
                String::from_utf8(reference.stderr)
                    .unwrap()
                    .lines()
                    .next()
                    .unwrap(),
                format!("npm error {expected}")
            );
        }
        let status = i32::from(kind == "dependencies");
        let rendered = checked(root, &["ls", "--long", "--parseable"], status);
        assert!(String::from_utf8(rendered).unwrap().contains("demo@1.0.0"));
    }
    assert!(!checked(root, &["ls", "--long", "--omit=optional"], 0).is_empty());
}

#[test]
fn explain_linked_workspace_indexes_only_physical_links_by_package_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "install-strategy=linked\n").unwrap();
    let target = root.join("packages/demo");
    fs::create_dir_all(&target).unwrap();
    fs::write(
        target.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    let locations = |spec| {
        let data: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["why", "--json", spec], 0)).unwrap();
        data.into_iter()
            .map(|item| item["location"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(locations("demo"), ["packages/demo"]);
    assert_eq!(locations("demo@^1"), ["packages/demo", "node_modules/demo"]);
    assert_eq!(locations("node_modules/demo"), ["node_modules/demo"]);
    let link = root.join("node_modules/demo");
    assert!(!link.exists());
    fs::create_dir(root.join("node_modules")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&target, &link).unwrap();
    assert_eq!(locations("demo"), ["node_modules/demo", "packages/demo"]);
}

#[test]
fn inspection_invalid_install_strategy_falls_back_to_project_after_repetitions() {
    let tmp = workspace();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(root.join(".npmrc"), "install-strategy=linked\n").unwrap();
    let args = [
        "ls",
        "--json",
        "--install-strategy",
        "hoisted",
        "--install-strategy=bad",
    ];
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        &root,
        &args,
        0,
        false,
    );
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(data["dependencies"]["lib"]["version"], "1.0.0");
    let warnings = String::from_utf8(output.stderr).unwrap();
    assert!(warnings.contains("install-strategy=\"bad\""), "{warnings}");
    assert!(
        warnings.contains("Must be one of: hoisted, nested, shallow, linked"),
        "{warnings}"
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let reference = invoke(npm, &root, &args, 0, false);
        assert_eq!(output.stdout, reference.stdout);
        assert_eq!(
            warnings,
            String::from_utf8(reference.stderr)
                .unwrap()
                .replace("npm warn ", "mod warn ")
        );
    }
    for (args, count) in [
        (&["query", ".workspace", "--install-strategy=bad"][..], 1),
        (&["query", ".workspace", "--no-install-strategy"][..], 1),
        (
            &["query", ".workspace", "--no-install-strategy=hoisted"][..],
            0,
        ),
        (
            &[
                "query",
                ".workspace",
                "--install-strategy=linked",
                "--install-strategy=hoisted",
            ][..],
            0,
        ),
        (&["why", "lib@1", "--json", "--install-strategy=bad"][..], 2),
    ] {
        let data: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, args, 0)).unwrap();
        assert_eq!(data.len(), count, "{args:?}");
    }
}

#[test]
fn listing_errors_label_each_problem_and_root_parse_detail() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for (manifest, code, count) in [
        (
            r#"{"name":"app","version":"1.0.0","dependencies":{"first":"1","second":"2"}}"#,
            "ELSPROBLEMS",
            3,
        ),
        ("{", "EJSONPARSE", 4),
    ] {
        fs::write(root.join("package.json"), manifest).unwrap();
        for color in [false, true] {
            let args = [
                "list",
                "--json",
                if color {
                    "--color=always"
                } else {
                    "--no-color"
                },
            ];
            let (stdout, actual) = listing_error(&root, &args);
            let json: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
            assert_eq!(json["error"]["code"], code);
            assert_eq!(actual.lines().count(), count);
            assert_eq!(actual.contains('\x1b'), color);
            assert_eq!(
                actual.matches("JSON.parse").count(),
                if code == "EJSONPARSE" { 3 } else { 0 }
            );
        }
    }
}

fn listing_error(root: &Path, args: &[&str]) -> (Vec<u8>, String) {
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        args,
        1,
        false,
    );
    let actual = String::from_utf8(output.stderr).unwrap();
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let reference = invoke(npm, root, args, 1, false);
        assert_eq!(
            output.stdout,
            String::from_utf8(reference.stdout)
                .unwrap()
                .replace("npm i --package-lock-only", "mod i --package-lock-only")
                .as_bytes()
        );
        // The paths in npm's final log-file notice are run-specific.
        let mut expected = String::from_utf8(reference.stderr)
            .unwrap()
            .replace("npm error ", "mod error ")
            .replace("\x1b[1mnpm\x1b[22m", "\x1b[1mmod\x1b[22m")
            .replace("npm i --package-lock-only", "mod i --package-lock-only");
        if let Some(last) = expected.trim_end().lines().next_back()
            && last.contains("A complete log of this run can be found in:")
        {
            expected.truncate(expected.trim_end().len() - last.len());
        }
        assert_eq!(actual, expected);
    }

    (output.stdout, actual)
}

#[test]
fn missing_lock_and_invalid_operand_diagnostics_follow_listing_aliases() {
    let tmp = dependency_project();
    for (alias, title) in [("list", "ls"), ("la", "ll")] {
        let (stdout, stderr) = listing_error(
            tmp.path(),
            &[alias, "--json", "--package-lock-only", "--color=always"],
        );
        let json: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
        assert_eq!(json["error"]["code"], "ENOLOCK");
        assert_eq!(
            stderr.matches(&format!("\x1b[94m{title}\x1b[39m")).count(),
            3
        );
    }
    let (stdout, stderr) = listing_error(tmp.path(), &["ls", "--color=always", "--", "--all=dev"]);
    assert!(stdout.is_empty());
    assert!(stderr.contains("\x1b[94mcode\x1b[39m EINVALIDTAGNAME"));
}

#[test]
fn query_orders_numeric_dependencies_per_manifest_group_in_actual_and_virtual_trees() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let app = json!({"name":"app","version":"1.0.0",
        "dependencies":{"z":"1","11":"1","2":"1","4294967295":"1","012":"1","4294967294":"1","0":"1","a":"1"},
        "devDependencies":{"dev":"1","1":"1"}
    });
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let mut packages = json!({"":app});
    for group in ["dependencies", "devDependencies"] {
        for name in app[group].as_object().unwrap().keys() {
            let location = format!("node_modules/{name}");
            let child = root.join(&location);
            fs::create_dir_all(&child).unwrap();
            fs::write(
                child.join("package.json"),
                json!({"name":name,"version":"1.0.0"}).to_string(),
            )
            .unwrap();
            packages[&location] = json!({"version":"1.0.0"});
            if group == "devDependencies" {
                packages[&location]["dev"] = json!(true);
            }
        }
    }
    let lock = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let expected = [
        "0",
        "2",
        "11",
        "4294967294",
        "z",
        "4294967295",
        "012",
        "a",
        "1",
        "dev",
    ]
    .map(|name| format!("node_modules/{name}"));
    for args in [
        &["query", ":root"][..],
        &["query", ":root", "--package-lock-only"][..],
    ] {
        let result: serde_json::Value = serde_json::from_slice(&checked(&root, args, 0)).unwrap();
        assert_eq!(result[0]["to"], json!(expected));
    }
}

#[test]
fn actual_parent_order_distinguishes_physical_and_synthetic_workspace_links() {
    let tmp = workspace();
    let root = tmp.path().canonicalize().unwrap();
    let member = root.join("packages/lib");
    let dep = root.join("node_modules/dep");
    fs::create_dir_all(&dep).unwrap();
    fs::write(root.join("package.json"),r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"dep":"1"}}"#).unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","dependencies":{"dep":"1"}}"#,
    )
    .unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"dep","version":"1.0.0"}"#,
    )
    .unwrap();
    let check = |expected: &[&str]| {
        let query: serde_json::Value =
            serde_json::from_slice(&checked(&root, &["query", "#dep"], 0)).unwrap();
        assert_eq!(query[0]["from"], json!(expected));
        let why: serde_json::Value =
            serde_json::from_slice(&checked(&root, &["why", "dep", "--json"], 0)).unwrap();
        let dependents = why[0]["dependents"].as_array().unwrap();
        assert_eq!(dependents.len(), expected.len());
        for (edge, location) in dependents.iter().zip(expected) {
            if location.is_empty() {
                assert!(Path::new(edge["from"]["location"].as_str().unwrap()).is_absolute());
            } else {
                assert_eq!(edge["from"]["location"], *location);
            }
        }
    };
    check(&["", "packages/lib"]);
    fs::write(root.join(".npmrc"), "install-strategy=linked\n").unwrap();
    check(&["", "packages/lib"]);
    fs::write(root.join(".npmrc"), "").unwrap();
    let link = root.join("node_modules/lib");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&member, &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&member, &link).unwrap();
    check(&["packages/lib", ""]);
    for args in [
        &["why", "lib", "--json"][..],
        &["why", "packages/lib", "node_modules/lib", "--json"][..],
    ] {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, args, 0)).unwrap();
        let link = rows
            .iter()
            .find(|v| v["location"] == "node_modules/lib")
            .unwrap();
        let target = rows
            .iter()
            .find(|v| v["location"] == "packages/lib")
            .unwrap();
        assert_eq!(link["dev"], false);
        assert_eq!(target["linksIn"][0]["location"], link["location"]);
        assert!(target["linksIn"][0].get("dev").is_none());
    }
}

#[test]
fn query_private_matches_truthy_flags_across_manifest_value_types() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut app = json!({"name":"app","version":"1.0.0","dependencies":{}});
    let flags = json!({"odd":"false","zero":0,"one":1,"nested":{},"list":[],"no":false,"yes":true,"empty":"","nil":null});
    for (name, value) in flags.as_object().unwrap() {
        app["dependencies"][name] = json!("1");
        let dir = root.join("node_modules").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({"name":name,"version":"1.0.0","private":value}).to_string(),
        )
        .unwrap();
    }
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    for (selector, expected) in [
        (":private", ["list", "nested", "odd", "one", "yes"]),
        (":not(:private)", ["app", "empty", "nil", "no", "zero"]),
    ] {
        let results: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", selector], 0)).unwrap();
        let names = results
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, expected);
    }
}

#[test]
fn missing_member_uses_an_absolute_workspace_request_in_query_and_ls() {
    let tmp = workspace();
    let root = tmp.path().canonicalize().unwrap();
    let data: Vec<serde_json::Value> =
        serde_json::from_slice(&checked(&root, &["query", ":missing[version^=file]"], 0)).unwrap();
    assert_eq!(data.len(), 1);
    let version = data[0]["version"].as_str().unwrap();
    let path = Path::new(version.strip_prefix("file:").unwrap());
    assert!(path.is_absolute());
    assert_eq!(path.canonicalize().unwrap(), root.join("packages/lib"));
    let expected = format!("lib@{version}");
    assert_eq!(data[0]["_id"], expected);
    assert_eq!(data[0]["pkgid"], expected);
    let text = String::from_utf8(checked(&root, &["ls", "--no-json", "--no-color"], 1)).unwrap();
    assert!(
        text.contains(&format!("UNMET DEPENDENCY {expected}")),
        "{text}"
    );
    let listing: serde_json::Value =
        serde_json::from_slice(&checked(&root, &["ls", "--json"], 1)).unwrap();
    assert_eq!(listing["dependencies"]["lib"]["required"], version);
}

#[test]
fn inspection_numeric_attributes_and_output_share_binary64_number_formatting() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let raw = r#"{"name":"app","version":"1.0.0","amount":1.0,"ratio":1e-6,"max":1e21,"rounded":9007199254740993,"text":"1e-6"}"#;
    fs::write(root.join("package.json"), raw).unwrap();
    for args in [
        &["query", "[amount=1]"][..],
        &["query", r#"[ratio="0.000001"]"#][..],
        &["query", r#"[max="1e+21"]"#][..],
        &["query", r#"[rounded="9007199254740992"]"#][..],
        &["ls", "--json", "--long"][..],
    ] {
        let output = String::from_utf8(checked(&root, args, 0)).unwrap();
        for fragment in [
            r#""amount": 1,"#,
            r#""ratio": 0.000001,"#,
            r#""max": 1e+21,"#,
            r#""rounded": 9007199254740992,"#,
            r#""text": "1e-6""#,
        ] {
            assert!(output.contains(fragment), "{args:?}: {output}");
        }
    }
    assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), raw);
}

#[test]
fn legacy_lock_inspection_recovers_registry_versions_from_the_selected_request() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let manifest = json!({"name":"demo","version":"1.0.0","dependencies":{"a":"^1.0.0"},"devDependencies":{"b":"^1.0.0"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let path = root.join("package-lock.json");
    let mut lock = json!({"name":"demo","version":"1.0.0","lockfileVersion":1,"requires":true,"dependencies":{
        "a":{"version":"1.2.3","resolved":"https://example.invalid/a.tgz","license":"MIT","requires":{"c":"1"}},
        "b":{"version":"1.0.1","resolved":"https://example.invalid/b.tgz","dev":true},
        "c":{"version":"1.0.0"}
    }});
    fs::write(&path, lock.to_string()).unwrap();
    let list = |status| {
        serde_json::from_slice::<serde_json::Value>(&checked(
            &root,
            &["ls", "--package-lock-only", "--json", "--all", "--long"],
            status,
        ))
        .unwrap()
    };
    let invalid = list(1);
    assert_eq!(invalid["error"]["code"], "ELSPROBLEMS");
    assert_eq!(invalid["problems"].as_array().unwrap().len(), 2);
    assert_eq!(
        invalid["dependencies"]["a"]["dependencies"]["c"]["version"],
        "1.0.0"
    );
    let query = || {
        serde_json::from_slice::<Vec<serde_json::Value>>(&checked(
            &root,
            &["query", "*", "--package-lock-only"],
            0,
        ))
        .unwrap()
    };
    let items = query();
    assert_eq!(items[1]["pkgid"], "a@");
    assert!(items[1].get("license").is_none());
    assert!(items[1].get("_id").is_none());
    assert_eq!(items[2]["pkgid"], "b@");
    assert!(items[2]["dev"].as_bool().unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());

    lock["dependencies"]["a"]["resolved"] = json!("https://example.invalid/a/-/a-1.2.4.tgz");
    lock["dependencies"]["b"]["integrity"] = json!(
        "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="
    );
    // npm reads dependencies-only tables under every supported header.
    for version in 1..=4 {
        lock["lockfileVersion"] = json!(version);
        fs::write(&path, lock.to_string()).unwrap();
        let valid = list(0);
        assert_eq!(valid["dependencies"]["a"]["version"], "1.2.4");
        assert_eq!(valid["dependencies"]["b"]["version"], "1.0.1");
        let items = query();
        assert_eq!(items[1]["_id"], "a@1.2.4");
        assert_eq!(items[2]["_id"], "b@1.0.1");
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
        assert!(!root.join("node_modules").exists());
    }
}

#[test]
fn virtual_file_resolution_separates_absolute_node_urls_from_long_manifest_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let root = Path::new(dir.to_str().unwrap().trim_start_matches(r"\\?\"));
    let relative = "file:vendor/a-1.2.3.tgz";
    let absolute = format!("file:{}", root.join("vendor").join("a-1.2.3.tgz").display());
    let manifest = json!({"name":"demo","version":"1.0.0","dependencies":{"a":relative}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let path = root.join("package-lock.json");
    for version in [1, 2, 3] {
        let mut lock =
            json!({"name":"demo","version":"1.0.0","lockfileVersion":version,"requires":true});
        if version == 1 {
            // An unpinned legacy entry takes its version from the archive name.
            lock["dependencies"] = json!({"a":{"version":"1.0.0","resolved":relative}});
        } else {
            lock["packages"] =
                json!({"":manifest,"node_modules/a":{"version":"1.2.3","resolved":relative}});
        }
        fs::write(&path, lock.to_string()).unwrap();
        let read = |args: &[&str]| {
            serde_json::from_slice::<serde_json::Value>(&checked(root, args, 0)).unwrap()
        };
        let short = read(&["ls", "--json", "--package-lock-only"]);
        assert_eq!(short["dependencies"]["a"]["resolved"], absolute);
        assert_eq!(short["dependencies"]["a"]["version"], "1.2.3");
        let long = read(&["ls", "--json", "--long", "--package-lock-only"]);
        assert_eq!(long["dependencies"]["a"]["resolved"], relative);
        let query = read(&["query", "*", "--package-lock-only"]);
        assert_eq!(query[1]["resolved"], absolute);
        assert_eq!(query[1]["pkgid"], "a@1.2.3");
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
        assert!(!root.join("vendor").exists());
        assert!(!root.join("node_modules").exists());
    }
}

fn assert_query_requires_lock(root: &Path) {
    let query = ["query", "*", "--package-lock-only"];
    let actual = run(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        &query,
        1,
        true,
    );
    let report: serde_json::Value = serde_json::from_slice(&actual).unwrap();
    assert_eq!(report["error"]["code"], "EUSAGE");
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let expected = String::from_utf8(run(npm, root, &query, 1, true)).unwrap();
        let expected = expected
            .replace("npm query <", "mod query <")
            .replace("npm install`", "mod install`")
            .replace("npm help query", "mod help query");
        assert_eq!(actual, expected.as_bytes());
    }
}

#[test]
fn virtual_tree_distinguishes_unparseable_locks_and_empty_package_tables() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","dependencies":{"a":"1"}}"#,
    )
    .unwrap();
    let lock = root.join("package-lock.json");
    let query = ["query", "*", "--package-lock-only"];
    let list = ["ls", "--json", "--package-lock-only"];
    for raw in ["", "{"] {
        fs::write(&lock, raw).unwrap();
        let (stdout, _) = listing_error(root, &list);
        let report: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOLOCK");
        assert_query_requires_lock(root);
        assert_eq!(fs::read_to_string(&lock).unwrap(), raw);
    }
    for raw in ["{}", r#"{"lockfileVersion":3}"#] {
        fs::write(&lock, raw).unwrap();
        let report: serde_json::Value = serde_json::from_slice(&checked(root, &list, 1)).unwrap();
        assert_eq!(report["error"]["code"], "ELSPROBLEMS");
        assert_eq!(report["dependencies"]["a"]["missing"], true);
        let result: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(root, &query, 0)).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["pkgid"], "demo@1.0.0");
        assert_eq!(fs::read_to_string(&lock).unwrap(), raw);
    }
}

#[test]
fn legacy_lock_inspection_distinguishes_git_provenance_from_query_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "git+https://example.invalid/group/a.git";
    let pin = format!("{source}#{}", "a".repeat(40));
    let manifest = json!({"name":"demo","version":"1.0.0","dependencies":{"a":source}});
    let lock = json!({"name":"demo","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{"a":{"version":pin,"from":source}}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let path = root.join("package-lock.json");
    fs::write(&path, lock.to_string()).unwrap();
    let report: serde_json::Value = serde_json::from_slice(&checked(
        root,
        &["ls", "--long", "--all", "--json", "--package-lock-only"],
        0,
    ))
    .unwrap();
    let dep = &report["dependencies"]["a"];
    assert_eq!(dep["resolved"], pin);
    assert!(dep.get("from").is_none());
    assert!(dep.get("version").is_none());
    let items: Vec<serde_json::Value> =
        serde_json::from_slice(&checked(root, &["query", "*", "--package-lock-only"], 0)).unwrap();
    assert_eq!(items[1]["resolved"], pin);
    assert_eq!(items[1]["from"], json!([""]));
    assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn virtual_tree_trusts_stored_flags_only_until_root_requests_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut manifest = json!({"name":"demo","version":"1.0.0","devDependencies":{"a":"1"},"dependencies":{"b":"1"}});
    let lock = json!({"name":"demo","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
        "":manifest,
        "node_modules/a":{"version":"1.0.0"},
        "node_modules/b":{"version":"1.0.0","dev":true},
        "node_modules/c":{"version":"1.2.3"}
    }});
    let path = root.join("package-lock.json");
    fs::write(&path, lock.to_string()).unwrap();
    let read = |args: &[&str]| {
        serde_json::from_slice::<serde_json::Value>(&checked(root, args, 0)).unwrap()
    };
    for edited in [false, true] {
        if edited {
            manifest["dependencies"]["b"] = json!("^1.0.0");
        }
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        let listing = read(&["ls", "--json", "--package-lock-only"]);
        assert_eq!(listing["dependencies"].get("c").is_some(), edited);
        let extra = read(&["query", ":extraneous", "--package-lock-only"]);
        assert_eq!(extra.as_array().unwrap().len(), usize::from(edited));
        let dev = read(&["query", ".dev", "--package-lock-only"]);
        assert_eq!(dev[0]["name"], "a");
        assert_eq!(dev[0]["dev"], edited);
        assert_eq!(dev[1]["name"], if edited { "c" } else { "b" });
        assert_eq!(dev[1]["dev"], true);
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
        assert!(!root.join("node_modules").exists());
    }
}

#[test]
fn virtual_tree_rejects_unsupported_lock_versions_before_legacy_inference() {
    let tmp = dependency_project();
    let root = tmp.path();
    let path = root.join("package-lock.json");
    let lock = r#"{"lockfileVersion":5,"dependencies":{}}"#;
    fs::write(&path, lock).unwrap();
    let (stdout, stderr) = listing_error(
        root,
        &["ls", "--package-lock-only", "--json", "--color=always"],
    );
    let report: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    let summary =
        "Unsupported lockfileVersion 5. This npm only supports up to 4. Please upgrade npm.";
    assert_eq!(
        report["error"],
        json!({"code":"ELOCKFILEVERSION","summary":summary,"detail":""})
    );
    assert!(stderr.contains(summary));
    let (stdout, stderr) = listing_error(root, &["ll", "--package-lock-only"]);
    assert!(stdout.is_empty());
    assert_eq!(
        stderr,
        format!("mod error code ELOCKFILEVERSION\nmod error {summary}\n")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), lock);
}

#[test]
fn virtual_tree_refreshes_only_workspace_targets_with_lock_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"demo","version":"1.0.0","workspaces":["packages/*"],
        "devDependencies":{"a":"1"}});
    let member = json!({"name":"lib","version":"1.0.0","dependencies":{"b":"1"}});
    let mut lock = json!({"name":"demo","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
        "":manifest,
        "node_modules/a":{"version":"1.0.0","dev":true},
        "node_modules/b":{"version":"1.0.0"},
        "node_modules/lib":{"resolved":"packages/lib","link":true},
        "packages/lib":member
    }});
    let mut edited = member;
    edited["version"] = json!("1.1.0");
    edited["description"] = json!("updated");
    let member_dir = root.join("packages/lib");
    fs::create_dir_all(&member_dir).unwrap();
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(member_dir.join("package.json"), edited.to_string()).unwrap();
    let path = root.join("package-lock.json");
    fs::write(&path, lock.to_string()).unwrap();
    let read = |args: &[&str]| {
        serde_json::from_slice::<serde_json::Value>(&checked(root, args, 0)).unwrap()
    };
    let list = read(&["ls", "--json", "--package-lock-only", "--workspace=lib"]);
    assert_eq!(list["dependencies"]["lib"]["version"], "1.1.0");
    let long = read(&["ls", "--json", "--package-lock-only", "--long", "--all"]);
    assert_eq!(long["dependencies"]["lib"]["version"], "1.0.0");
    assert!(long["dependencies"]["lib"].get("description").is_none());
    let query = ["query", "#lib", "--package-lock-only"];
    let linked = read(&query);
    assert_eq!(linked[0]["pkgid"], "lib@1.1.0");
    assert_eq!(linked[0]["description"], "updated");
    assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());

    lock["packages"]
        .as_object_mut()
        .unwrap()
        .shift_remove("node_modules/lib");
    fs::write(&path, lock.to_string()).unwrap();
    let unlinked = read(&query);
    assert_eq!(unlinked[0]["pkgid"], "lib@1.0.0");
    assert!(unlinked[0].get("description").is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn virtual_tree_reports_a_missing_link_target_as_a_listing_problem_or_query_usage() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"demo","version":"1.0.0"});
    let lock = json!({"name":"demo","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":manifest,"node_modules/lib":{"resolved":"packages/lib","link":true}}});
    let path = root.join("package-lock.json");
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(&path, lock.to_string()).unwrap();
    let (stdout, stderr) = listing_error(
        root,
        &["ls", "--json", "--color=always", "--package-lock-only"],
    );
    let report: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(report["error"]["code"], "EMISSINGTARGET");
    assert!(
        report["error"]["summary"]
            .as_str()
            .unwrap()
            .starts_with("Missing target in lock file: \"packages/lib\"")
    );
    assert_eq!(stderr.lines().count(), 5);
    assert_query_requires_lock(root);
    assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
    assert!(!root.join("packages").exists());
}

#[test]
fn query_type_preserves_case_and_uses_only_the_first_selector_value() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"app","version":"1.0.0","dependencies":{
        "a":"1.0.0","b":"^1.0.0","c":"latest","d":"npm:f@1.0.0","e":"file:local.tgz"
    }});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    for name in ["a", "b", "c", "d", "e"] {
        let path = root.join("node_modules").join(name);
        fs::create_dir_all(&path).unwrap();
        let package = if name == "d" { "f" } else { name };
        fs::write(
            path.join("package.json"),
            json!({"name":package,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    for (selector, expected) in [
        (":type(version)", vec!["a"]),
        (":type(Version)", vec![]),
        (":type('version')", vec![]),
        (":type(range,version)", vec!["b"]),
        (":type(registry,foo)", vec!["a", "b", "c", "f"]),
        (":type(#alias)", vec!["f"]),
        (":type([version=tag])", vec!["c"]),
        (":type(file)", vec!["e"]),
        (":type()", vec!["app", "a", "b", "c", "f", "e"]),
    ] {
        let items: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(root, &["query", selector], 0)).unwrap();
        let names = items
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, expected, "{selector}");
    }
}

#[test]
fn query_type_propagates_malformed_incoming_requests_even_for_unknown_types() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/a");
    fs::create_dir_all(&dep).unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"a","version":"1.0.0"}"#,
    )
    .unwrap();
    for (request, code) in [
        ("workspace:*", "EUNSUPPORTEDPROTOCOL"),
        ("not a tag", "EINVALIDTAGNAME"),
    ] {
        let manifest = json!({"name":"app","version":"1.0.0","dependencies":{"a":request}});
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        for selector in [":type(registry)", ":type(bogus)"] {
            let report: serde_json::Value =
                serde_json::from_slice(&checked(root, &["query", selector], 1)).unwrap();
            assert_eq!(report["error"]["code"], code);
            assert!(
                report["error"]["summary"]
                    .as_str()
                    .unwrap()
                    .contains(request)
            );
        }
    }
}

#[test]
fn query_path_uses_one_of_extglobs_and_the_first_selector_argument() {
    let tmp = dependency_project();
    for (selector, expected) in [
        (":path(node_modules/@(dev|prod))", vec!["dev", "prod"]),
        (":path(node_modules/+(d|e|v))", vec!["dev"]),
        (":path(node_modules/+(d|de|ev))", vec!["dev"]),
        (":path(node_modules/?(d|e|v))", vec![]),
        (":path(node_modules/?(dev|opt))", vec!["dev", "opt"]),
        (":path(node_modules/*(dev|opt))", vec!["dev", "opt"]),
        (":path(**/+(dev|opt))", vec!["dev", "opt"]),
        (r":path(node_modules/\!(opt|d*))", vec!["prod"]),
        (r":path(node_modules/\!(opt))", vec!["dev", "prod"]),
        (r":path(node_modules/\?ev)", vec!["dev"]),
        (r":path(node_modules\\dev)", vec!["dev"]),
        (":path(node_modules/dev,node_modules/prod)", vec!["dev"]),
        (":path(node_modules/{dev,prod})", vec![]),
        (":path(**/opt)", vec!["opt"]),
    ] {
        let items: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(tmp.path(), &["query", selector], 0)).unwrap();
        let names = items
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, expected, "{selector}");
    }
}

#[test]
fn query_type_does_not_classify_shared_production_nodes_by_optional_peer_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = json!({"name":"demo","version":"1.0.0","dependencies":{"a":"1","b":"1","c":"1"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":app}});
    for name in ["a", "b", "c"] {
        let location = format!("node_modules/{name}");
        let mut package = json!({"name":name,"version":"1.0.0"});
        if name == "a" {
            package["peerDependencies"] = json!({"b":"1","c":"1"});
            package["peerDependenciesMeta"] = json!({"b":{"optional":true}});
        }
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), package.to_string()).unwrap();
        lock["packages"][location] = package;
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    for extra in [None, Some("--package-lock-only")] {
        for (selector, expected) in [(".peer", vec!["c"]), (".optional", vec![])] {
            let mut args = vec!["query", selector];
            args.extend(extra);
            let items: Vec<serde_json::Value> =
                serde_json::from_slice(&checked(root, &args, 0)).unwrap();
            let names = items
                .iter()
                .map(|item| item["name"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(names, expected, "{args:?}");
        }
    }
}

#[test]
fn query_semver_warning_respects_selector_evaluation_and_log_level() {
    let tmp = dependency_project();
    let root = tmp.path();
    for (selector, flag, warnings) in [
        (":semver()", "--color=always", 1),
        (":semver", "--no-color", 1),
        ("#missing:semver()", "--no-color", 1),
        (":semver(),:semver()", "--no-color", 2),
        (":semver()", "--loglevel=error", 0),
        (":semver(1)", "--no-color", 0),
    ] {
        let args = ["query", selector, flag];
        let actual = invoke(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            root,
            &args,
            0,
            false,
        );
        let stderr = String::from_utf8(actual.stderr).unwrap();
        assert_eq!(
            stderr
                .matches("usage of :semver() with no parameters is deprecated")
                .count(),
            warnings,
            "{args:?}"
        );
        assert_eq!(stderr.contains('\x1b'), flag == "--color=always");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            let reference = invoke(npm, root, &args, 0, false);
            assert_eq!(actual.stdout, reference.stdout, "{args:?}");
            let expected = String::from_utf8(reference.stderr)
                .unwrap()
                .replace("npm warn ", "mod warn ")
                .replace("\x1b[1mnpm\x1b[22m", "\x1b[1mmod\x1b[22m");
            assert_eq!(stderr, expected, "{args:?}");
        }
    }
}

#[test]
fn explain_uses_strict_semver_for_wildcards_and_explicit_prereleases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"demo","version":"1.0.0","dependencies":{"pre":"1.0.0-beta.1","ok":"1.0.0","empty":"*"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    for name in ["pre", "ok", "empty"] {
        let path = root.join("node_modules").join(name);
        fs::create_dir_all(&path).unwrap();
        let mut package = json!({"name":name});
        if name != "empty" {
            package["version"] = manifest["dependencies"][name].clone();
        }
        fs::write(path.join("package.json"), package.to_string()).unwrap();
    }
    for spec in ["pre@*", "empty@*", "ok@01.0.0"] {
        compare(
            root,
            &["why", spec, "--json"],
            Some(&format!("No dependencies found matching {spec}")),
        );
    }
    for (args, name) in [
        (vec!["explain", "pre@>=1.0.0-beta.0", "--json"], "pre"),
        (vec!["why", "pre@*", "ok@*", "--json"], "ok"),
    ] {
        let data: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(root, &args, 0)).unwrap();
        assert_eq!(data.len(), 1);
        assert_eq!(data[0]["name"], name);
    }
}

#[test]
fn explain_resolves_empty_inventory_keys_before_relative_paths() {
    let tmp = dependency_project();
    let nested = tmp.path().join("src/nested");
    fs::create_dir_all(&nested).unwrap();
    // Windows preserves the lexical working directory (including 8.3
    // names) in both CLIs. Unix getcwd resolves symlinks such as /var.
    #[cfg(windows)]
    let real = tmp.path();
    #[cfg(unix)]
    let real = tmp.path().canonicalize().unwrap();
    let expected = real.to_str().unwrap().trim_start_matches(r"\\?\");
    for arg in ["", "/", r"\\"] {
        let data: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&nested, &["why", arg, "--json"], 0)).unwrap();
        assert_eq!(data.len(), 1);
        assert_eq!(data[0]["location"], expected);
    }
}

#[test]
fn explain_shares_selected_flags_and_the_first_cycle_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        json!({"name":"app","version":"1.0.0","dependencies":{"a":"1","b":"1"}}).to_string(),
    )
    .unwrap();
    for (name, dep) in [("a", "b"), ("b", "a")] {
        let path = root.join("node_modules").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":"1.0.0","dependencies":{(dep):"1"}}).to_string(),
        )
        .unwrap();
    }
    for (cmd, first, second) in [("why", "a", "b"), ("explain", "b", "a")] {
        let rows: serde_json::Value =
            serde_json::from_slice(&checked(root, &[cmd, first, second, "--json"], 0)).unwrap();
        assert_eq!(rows[0]["dependents"][1]["from"], rows[1]);
        assert_eq!(rows[1]["dev"], false);
        assert_eq!(
            rows[1]["dependents"][1]["from"],
            json!({"name":first,"version":"1.0.0"})
        );
        let plain =
            String::from_utf8(checked(root, &[cmd, first, second, "--no-color"], 0)).unwrap();
        assert_eq!(plain.matches(&format!("node_modules/{first}")).count(), 1);
    }
}

#[test]
fn explain_orders_physical_copies_and_dependents_by_loading_phase_within_each_operand() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), json!({"name":"app","version":"1.0.0","dependencies":{"a":"1","b":"1","child":"1","common":"1"}}).to_string()).unwrap();
    for (path, name, version, deps) in [
        ("a", "a", "1.0.0", json!({"child":"2"})),
        (
            "a/node_modules/child",
            "child",
            "2.0.0",
            json!({"common":"1"}),
        ),
        ("b", "b", "1.0.0", json!({"common":"1"})),
        ("child", "child", "1.0.0", json!({})),
        ("common", "common", "1.0.0", json!({})),
    ] {
        let dir = root.join("node_modules").join(path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({"name":name,"version":version,"dependencies":deps}).to_string(),
        )
        .unwrap();
    }
    for selector in ["child", "child@*"] {
        let rows: serde_json::Value =
            serde_json::from_slice(&checked(root, &["why", selector, "--json"], 0)).unwrap();
        assert_eq!(rows[0]["location"], "node_modules/child");
        assert_eq!(rows[1]["location"], "node_modules/a/node_modules/child");
    }
    let explicit: serde_json::Value = serde_json::from_slice(&checked(
        root,
        &["explain", "child@2", "child@1", "--json"],
        0,
    ))
    .unwrap();
    assert_eq!(explicit[0]["version"], "2.0.0");
    let common: serde_json::Value =
        serde_json::from_slice(&checked(root, &["why", "common", "--json"], 0)).unwrap();
    assert_eq!(common[0]["dependents"][1]["from"]["name"], "b");
    assert_eq!(common[0]["dependents"][2]["from"]["name"], "child");
}

#[test]
fn listing_observes_shared_invalid_edges_at_visit_but_parseable_reads_final_state() {
    for parent in ["a", "z"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::write(
            root.join("package.json"),
            json!({"name":"app","version":"1.0.0","dependencies":{(parent):"1","child":"1"}})
                .to_string(),
        )
        .unwrap();
        for (name, deps) in [(parent, json!({"child":"2"})), ("child", json!({}))] {
            let dir = root.join("node_modules").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("package.json"),
                json!({"name":name,"version":"1.0.0","dependencies":deps}).to_string(),
            )
            .unwrap();
        }
        let json: serde_json::Value =
            serde_json::from_slice(&checked(&root, &["ls", "--all", "--json"], 1)).unwrap();
        let first = &json["dependencies"]["child"];
        let duplicate = &json["dependencies"][parent]["dependencies"]["child"];
        let reason = format!("\"2\" from node_modules/{parent}");
        assert_eq!(duplicate["invalid"], reason);
        assert_eq!(first.get("invalid").is_some(), parent == "a");
        assert_eq!(first.get("problems").is_some(), parent == "a");
        let plain = String::from_utf8(checked(
            &root,
            &["ls", "--all", "--no-color", "--no-unicode"],
            1,
        ))
        .unwrap();
        assert_eq!(
            plain.matches("invalid:").count(),
            if parent == "a" { 2 } else { 1 }
        );
        let parseable =
            String::from_utf8(checked(&root, &["ls", "--all", "--parseable", "--long"], 1))
                .unwrap();
        assert!(parseable.contains(":child@1.0.0:INVALID"));
    }
}

#[test]
fn long_listing_defaults_falsy_dependency_maps_only_in_the_output() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for (dev, peer, fallback) in [
        (json!(false), json!(""), true),
        (json!(0), json!(null), true),
        (json!([]), json!(true), false),
    ] {
        let data =
            json!({"name":"app","version":"1.0.0","devDependencies":dev,"peerDependencies":peer})
                .to_string();
        let file = root.join("package.json");
        fs::write(&file, &data).unwrap();
        let output: serde_json::Value =
            serde_json::from_slice(&checked(&root, &["ll", "--json"], 0)).unwrap();
        assert_eq!(
            output["devDependencies"],
            if fallback { json!({}) } else { dev }
        );
        assert_eq!(
            output["peerDependencies"],
            if fallback { json!({}) } else { peer }
        );
        assert_eq!(fs::read_to_string(file).unwrap(), data);
    }
}

#[test]
fn listing_disabled_workspaces_checks_missing_root_edges_before_omit_or_link() {
    let summary = Some("Cannot read properties of null (reading 'isWorkspace')");
    let unlinked = workspace();
    compare(
        unlinked.path(),
        &["ls", "--no-workspaces", "--json"],
        summary,
    );
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","optionalDependencies":{"leaf":"1"}}"#,
    )
    .unwrap();
    compare(
        root,
        &["ls", "--no-workspaces", "--json", "--omit=optional"],
        summary,
    );
    compare(
        root,
        &["list", "--workspaces=false", "--json", "--link"],
        summary,
    );
    fs::write(root.join(".npmrc"), "workspaces=false\njson=true\n").unwrap();
    compare(root, &["ls"], summary);
    let normal: serde_json::Value = serde_json::from_slice(&checked(
        root,
        &["ls", "--workspaces=null", "--omit=optional"],
        0,
    ))
    .unwrap();
    assert_eq!(normal["name"], "app");
    assert!(normal.get("error").is_none());
}

// npm/cli 7acc3775 lib/utils/get-workspaces.js reports unmatched filters
// on one continuation line. JSON keeps a single multiline summary.
#[test]
fn exec_reports_workspace_filters_before_running_the_command() {
    let root = workspace();
    fs::remove_file(root.path().join(".npmrc")).unwrap();
    for (flags, selectors) in [
        (&["--workspace"][..], "--workspace=true"),
        (&["--workspace=bad"], "--workspace=bad"),
        (&["-w", "a", "-w", "b"], "--workspace=a --workspace=b"),
    ] {
        let mut args = vec!["--json", "exec", "tool"];
        args.extend_from_slice(flags);
        let out = invoke(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            root.path(),
            &args,
            1,
            false,
        );
        let summary = format!("No workspaces found:\n  {selectors}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report, json!({"error":{"summary":summary,"detail":""}}));
        let stderr = String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n");
        let expected = format!("mod error No workspaces found:\nmod error   {selectors}\n");
        assert_eq!(stderr, expected);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            let reference = invoke(npm, root.path(), &args, 1, false);
            assert_eq!(out.stdout, reference.stdout);
            let text = String::from_utf8(reference.stderr).unwrap();
            let diagnostics = text
                .lines()
                .filter(|line| !line.starts_with("npm error A complete log of this run"))
                .map(|line| line.replacen("npm error ", "mod error ", 1))
                .collect::<Vec<_>>();
            assert_eq!(diagnostics.join("\n"), stderr.trim_end());
        }
    }
}

#[test]
fn listing_directory_operands_use_the_tree_root_and_lexical_link_target() {
    let tmp = workspace();
    let root = tmp.path().canonicalize().unwrap();
    let member = root.join("packages").join("lib");
    let cwd = member.join("src");
    let lock = json!({"lockfileVersion":3,"packages":{
        "":{"name":"app","version":"1.0.0","workspaces":["packages/*"]},
        "node_modules/lib":{"resolved":"packages/lib","link":true},
        "packages/lib":{"name":"lib","version":"1.0.0"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(root.join(".npmrc"), "package-lock-only=true\njson=true\n").unwrap();
    for spec in [
        "./packages/lib",
        "lib@./packages/lib",
        "./packages/../packages/lib/",
        "lib@file:packages/lib",
    ] {
        let listing: serde_json::Value =
            serde_json::from_slice(&checked(&cwd, &["ls", spec], 0)).unwrap();
        assert_eq!(listing["dependencies"]["lib"]["version"], "1.0.0");
    }
    // Neither a mismatched install name nor the path of the link itself
    // may match, even if the latter exists as an actual symlink.
    fs::create_dir_all(root.join("node_modules")).unwrap();
    let link = root.join("node_modules/lib");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&member, &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&member, &link).unwrap();
    #[cfg(not(windows))]
    let absolute = member;
    // Use the same expanded root spelling as the working directory.
    // The operand must still name the member itself, not its symlink.
    #[cfg(windows)]
    let absolute = Path::new(member.to_str().unwrap().trim_start_matches(r"\\?\"));
    let args = ["list", "--no-package-lock-only", absolute.to_str().unwrap()];
    let listing: serde_json::Value = serde_json::from_slice(&checked(&root, &args, 0)).unwrap();
    assert_eq!(listing["dependencies"]["lib"]["version"], "1.0.0");
    for spec in ["bad@./packages/lib", "./node_modules/lib"] {
        let listing: serde_json::Value =
            serde_json::from_slice(&checked(&root, &["ls", "--no-package-lock-only", spec], 1))
                .unwrap();
        assert!(listing.get("dependencies").is_none());
    }
}

#[test]
fn file_operands_and_root_requests_match_actual_public_and_hidden_lock_urls() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let root = Path::new(dir.to_str().unwrap().trim_start_matches(r"\\?\"));
    let project = json!({"name":"app","version":"1.0.0","dependencies":{"lib":"file:art/lib.tgz"}});
    let package = json!({"version":"1.0.0","resolved":"file:art/lib.tgz"});
    let lock = json!({"name":"app","version":"1.0.0","requires":true,"lockfileVersion":3,
        "packages":{"":project,"node_modules/lib":package}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let physical = root.join("node_modules/lib");
    fs::create_dir_all(&physical).unwrap();
    fs::write(
        physical.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    let absolute = root.join("art").join("lib.tgz");
    let url = format!("file:{}", absolute.display());
    let named = format!("lib@{url}");
    let read = |args: &[&str], status| {
        serde_json::from_slice::<serde_json::Value>(&checked(root, args, status)).unwrap()
    };
    let virtual_tree = read(
        &[
            "ls",
            "--json",
            "--package-lock-only",
            absolute.to_str().unwrap(),
        ],
        0,
    );
    assert_eq!(virtual_tree["dependencies"]["lib"]["resolved"], url);
    for hidden in [false, true] {
        if hidden {
            let cache = json!({"name":"app","version":"1.0.0","requires":true,"lockfileVersion":3,"packages":{"node_modules/lib":package}});
            fs::write(
                root.join("node_modules/.package-lock.json"),
                cache.to_string(),
            )
            .unwrap();
        }
        for operand in ["./art/lib.tgz", &named] {
            let listing = read(&["ls", "--json", operand], 0);
            assert_eq!(listing["dependencies"]["lib"]["resolved"], url);
        }
        let why = read(&["why", "lib", "--json"], 0);
        assert!(why[0]["dependents"][0].get("error").is_none());
        assert_eq!(read(&["query", ":invalid"], 0), json!([]));
    }
    let mut changed = project;
    changed["dependencies"]["lib"] = json!("file:art/other.tgz");
    fs::write(root.join("package.json"), changed.to_string()).unwrap();
    let why = read(&["why", "lib", "--json"], 0);
    assert_eq!(why[0]["dependents"][0]["error"], "INVALID");
    let listing = read(&["ls", "--json"], 1);
    assert_eq!(listing["error"]["code"], "ELSPROBLEMS");
    assert!(
        read(&["ls", "--json", "./art/other.tgz"], 1)
            .get("dependencies")
            .is_none()
    );
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
    assert!(!absolute.exists());
}

#[test]
fn query_distinguishes_locked_urls_from_manifest_attributes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = json!({"name":"app","version":"1.0.0","dependencies":{"lib":"1"}});
    let url = "https://example.invalid/lib.tgz";
    let lock = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":project,"node_modules/lib":{"version":"1.0.0","resolved":url}}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let dir = root.join("node_modules/lib");
    fs::create_dir_all(&dir).unwrap();
    let read = |args: &[&str]| {
        serde_json::from_slice::<serde_json::Value>(&checked(root, args, 0)).unwrap()
    };
    for field in [
        None,
        Some(json!(url)),
        Some(json!(null)),
        Some(json!(false)),
        Some(json!(0)),
    ] {
        let mut package = json!({"name":"lib"});
        if let Some(value) = &field {
            package["resolved"] = value.clone();
        }
        package["version"] = json!("1.0.0");
        package["description"] = json!("before id");
        fs::write(dir.join("package.json"), package.to_string()).unwrap();
        let row = read(&["query", "#lib"]);
        assert_eq!(row[0]["resolved"], url);
        let location = row[0]
            .as_object()
            .unwrap()
            .keys()
            .position(|key| key == "resolved")
            .unwrap();
        assert_eq!(location == 1, field.is_some());
        let filtered = read(&["query", "[resolved]"]);
        assert_eq!(
            filtered.as_array().unwrap().len(),
            usize::from(field.as_ref().is_some_and(|v| v == url))
        );
    }
    let virtual_row = read(&["query", "[resolved]", "--package-lock-only"]);
    assert_eq!(virtual_row[0]["resolved"], url);
}

#[test]
fn legacy_peer_preference_changes_query_and_explain_but_not_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = json!({"name":"app","version":"1.0.0","dependencies":{"host":"1"},"peerDependencies":{"peer":"1"}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    let mut packages = json!({"":project});
    for name in ["host", "peer", "plugin"] {
        let location = format!("node_modules/{name}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let mut manifest = json!({"name":name,"version":"1.0.0"});
        let mut record = json!({"version":"1.0.0"});
        if name == "host" {
            manifest["peerDependencies"] = json!({"plugin":"1"});
            record["peerDependencies"] = json!({"plugin":"1"});
        }
        packages[location] = record;
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let lock = json!({"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let read = |args: &[&str]| {
        serde_json::from_slice::<serde_json::Value>(&checked(&root, args, 0)).unwrap()
    };

    for virtual_tree in [false, true] {
        let mut args = vec![
            "ls",
            "--all",
            "--json",
            "--legacy-peer-deps",
            "--strict-peer-deps",
        ];
        let mut peers = vec!["query", ".peer", "--legacy-peer-deps"];
        if virtual_tree {
            args.push("--package-lock-only");
            peers.push("--package-lock-only");
        }
        let listed = read(&args);
        assert_eq!(
            listed["dependencies"]["host"]["dependencies"]["plugin"]["version"],
            "1.0.0"
        );
        let rows = read(&peers);
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert!(
            rows.as_array()
                .unwrap()
                .iter()
                .all(|item| item["from"] == json!([]))
        );
    }
    fs::write(root.join(".npmrc"), "legacy-peer-deps=true\n").unwrap();
    assert_eq!(read(&["why", "plugin", "--json"])[0]["extraneous"], true);
    let explained = read(&[
        "why",
        "plugin",
        "--json",
        "--legacy-peer-deps=false",
        "--strict-peer-deps",
    ]);
    assert_eq!(explained[0]["dependents"][0]["type"], "peer");
    assert_eq!(
        read(&["query", ":root"])[0]["to"],
        json!(["node_modules/host"])
    );
    let expected = json!(["node_modules/peer", "node_modules/host"]);
    assert_eq!(
        read(&["query", ":root", "--no-legacy-peer-deps"])[0]["to"],
        expected
    );
    assert_eq!(
        read(&["query", ":root", "--legacy-peer-deps", "false"])[0]["to"],
        expected
    );
}

#[test]
fn inspection_force_warning_uses_final_effective_boolean_and_color() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(root.join(".npmrc"), "force=true\n").unwrap();
    for (args, warnings) in [
        (&["-f", "list", "--json", "--color=always"][..], 1),
        (&["ls", "--force", "--loglevel=error"][..], 0),
        (&["why", "prod", "--json", "--no-force"][..], 0),
        (
            &["query", ":root", "--force", "--no-force", "--force"][..],
            1,
        ),
        (&["query", ":root", "--no-force"][..], 0),
        (&["ls", "--json"][..], 1),
    ] {
        let output = invoke(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            &root,
            args,
            0,
            false,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(
            stderr.matches("Recommended protections disabled.").count(),
            warnings,
            "{args:?}"
        );
        assert_eq!(stderr.contains('\x1b'), args.contains(&"--color=always"));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            let expected = invoke(npm, &root, args, 0, false);
            assert_eq!(output.stdout, expected.stdout, "{args:?}");
            let expected = String::from_utf8(expected.stderr)
                .unwrap()
                .replace("npm warn ", "mod warn ")
                .replace("\x1b[1mnpm\x1b[22m", "\x1b[1mmod\x1b[22m");
            assert_eq!(stderr, expected, "{args:?}");
        }
    }
}

#[test]
fn inspection_accepts_shared_install_switches_without_losing_package_operands() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for cmd in [
        &["list", "prod", "--json"][..],
        &["why", "prod", "--json"][..],
        &["query", "#prod"][..],
    ] {
        let mut args = vec![
            "-y",
            "--foreground-scripts",
            "--bin-links",
            "--no-progress",
            "--prefer-dedupe",
            "--engine-strict",
            "--strict-allow-scripts",
            "--no-update-notifier",
        ];
        args.extend_from_slice(cmd);
        let output = checked(&root, &args, 0);
        assert_eq!(output, checked(&root, cmd, 0));
    }
}

#[test]
fn leading_inspection_booleans_and_negative_yes_aliases_preserve_the_command_boundary() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for args in [
        &["--no", "query", "#prod"][..],
        &["-n", "why", "prod", "--json"][..],
        &["--no-yes", "list", "--json"][..],
        &["--yes", "false", "ls", "--all", "--json"][..],
        &["--force", "false", "--bin-links", "true", "list", "--json"][..],
        &["--strict-peer-deps", "true", "ll", "--json"][..],
        &["--legacy-peer-deps", "false", "why", "prod", "--json"][..],
        &["--legacy-peer-deps", "false", "query", "#prod"][..],
    ] {
        let bytes = checked(&root, args, 0);
        let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            result.get("dependencies").is_some() || result[0]["name"] == "prod",
            "{args:?}"
        );
    }
}

#[test]
fn inspection_transport_options_preserve_operands_and_validate_final_values() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for cmd in [
        &["list", "prod", "--json"][..],
        &["why", "prod", "--json"][..],
        &["query", "#prod"][..],
    ] {
        let mut args = cmd.to_vec();
        args.extend([
            "--registry",
            "http://127.0.0.1:1/",
            "--cache",
            "./local-cache",
            "--fetch-timeout=2",
            "--fetch-retries=invalid",
            "--fetch-retries",
            "0",
            "--prefer-online",
            "--offline",
        ]);
        let baseline = checked(&root, cmd, 0);
        let native = run(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            &root,
            &args,
            0,
            false,
        );
        assert_eq!(native, baseline);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(native, run(npm, &root, &args, 0, false), "{args:?}");
        }
    }
    for (args, requirement) in [
        (
            &["ls", "prod", "--json", "--registry=bad"][..],
            "full url with \"http://\"",
        ),
        (
            &["why", "prod", "--json", "--no-cache"][..],
            "valid filesystem path",
        ),
        (
            &["query", "#prod", "--fetch-retries=false"][..],
            "numeric value",
        ),
    ] {
        let native = invoke(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            &root,
            args,
            0,
            false,
        );
        let stderr = String::from_utf8(native.stderr).unwrap();
        assert!(stderr.contains(requirement), "{args:?}: {stderr}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            let expected = invoke(npm, &root, args, 0, false);
            assert_eq!(native.stdout, expected.stdout, "{args:?}");
            assert_eq!(
                stderr,
                String::from_utf8(expected.stderr)
                    .unwrap()
                    .replace("npm warn ", "mod warn "),
                "{args:?}"
            );
        }
    }
}

#[test]
fn leading_fetch_numbers_do_not_consume_tree_commands_or_their_operands() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for cmd in [
        &["list", "prod", "--json"][..],
        &["why", "prod", "--json"][..],
        &["query", "#prod"][..],
    ] {
        let mut args = vec![
            "--cache",
            "local-cache",
            "--registry",
            "http://127.0.0.1:1/",
            "--fetch-timeout",
            "100",
            "--fetch-retries",
            "0",
            "--maxsockets=2",
        ];
        args.extend(cmd);
        let baseline = checked(&root, cmd, 0);
        assert_eq!(checked(&root, &args, 0), baseline);
        let mut args = vec!["--fetch-retries=invalid"];
        args.extend(cmd);
        assert_eq!(checked(&root, &args, 0), baseline);
    }
}

#[test]
fn listing_consumes_audit_level_and_inert_lock_preferences_without_changing_the_graph() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for cmd in [
        &["list", "prod", "--json"][..],
        &["why", "prod", "--json"][..],
        &["query", "#prod"][..],
    ] {
        let mut args = vec![
            "--audit-level",
            "moderate",
            "--omit-lockfile-registry-resolved",
            "--no-rebuild-bundle",
        ];
        args.extend(cmd);
        args.extend(["--audit-level=false", "--no-audit-level"]);
        assert_eq!(checked(&root, &args, 0), checked(&root, cmd, 0));
    }
    let args = &["ls", "--json", "--audit-level=invalid"];
    let output = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        &root,
        args,
        0,
        false,
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("one of: null, info, low, moderate, high, critical, none"));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        let expected = invoke(npm, &root, args, 0, false);
        assert_eq!(output.stdout, expected.stdout);
        assert_eq!(
            stderr,
            String::from_utf8(expected.stderr)
                .unwrap()
                .replace("npm warn ", "mod warn ")
        );
    }
}

#[test]
fn nested_missing_query_uses_the_link_constructor_before_filtering_edges() {
    let tmp = workspace();
    let root = tmp.path().canonicalize().unwrap();
    let member = root.join("packages/lib");
    let link = root.join("node_modules/lib");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&member, &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&member, &link).unwrap();
    assert_eq!(
        checked(&root, &["query", ":link:has(:missing)"], 0),
        b"[]\n"
    );

    // Only the root has a missing dependency. Its edge still gets visited
    // while :has is evaluating the workspace link's direct children.
    fs::write(root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"absent":"^1"}}"#).unwrap();
    for selector in [":has(:missing)", ":link:has(:missing)", ":has(> :missing)"] {
        compare(
            &root,
            &["query", selector],
            Some("must provide realpath for Link node"),
        );
    }
    let results: serde_json::Value =
        serde_json::from_slice(&checked(&root, &["query", ":root:has(> :missing)"], 0)).unwrap();
    assert_eq!(results[0]["name"], "app");
}

#[test]
fn query_distinguishes_attribute_case_flags_and_escaped_values_from_raw_keys() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for (query, matches) in [
        (r#"[name="APP"I]"#, true),
        ("[name=APP\ti]", true),
        (r#"[name="APP" s]"#, false),
        (r#"[name="app" S]"#, true),
        (r#"[name="a\70 p"]"#, true),
        (r#"[name=\000061pp]"#, true),
        (r#"[na\me="app"]"#, false),
        (r#":attr(dependencies, [prod="1" s])"#, true),
    ] {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", query], 0)).unwrap();
        assert_eq!(rows.len(), usize::from(matches), "{query}");
        if matches {
            assert_eq!(rows[0]["name"], "app", "{query}");
        }
    }
}

#[test]
fn query_semver_compares_empty_ranges_and_uses_first_attribute_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let app = json!({"name":"app","version":"1.0.0","dependencies":{"dep":""},"engines":{"node":""},
        "config":{"empty":"","release":"^2","inner":{"release":"^1"}}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    for (query, count) in [
        (":attr(dependencies,[dep])", 0),
        (":semver(1.2.3,:attr(dependencies,[dep]))", 1),
        (":semver(1.2.3,:attr(engines,[node]))", 1),
        (":semver(1.2.3,:attr(config,[empty]))", 1),
        (":semver(1.2.3,:attr(config,[missing]))", 0),
        (":semver(1.2.3,:attr(config,inner,[release]))", 0),
        (":semver(2.2.3,:attr(config,inner,[release]))", 1),
        (r#":attr(config,inner,[release="^1"])"#, 1),
    ] {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", query], 0)).unwrap();
        assert_eq!(rows.len(), count, "{query}");
    }
}

#[test]
fn query_hex_escapes_do_not_introduce_a_descendant_combinator() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for (escaped, plain) in [
        (r"#\70 rod", "#prod"),
        (r"#\000070rod", "#prod"),
        (r"#a\70 p > #p\72 od", "#app > #prod"),
        (r":type(\72 ange)", ":type(range)"),
        (
            r":attr(de\70 endencies,[prod])",
            ":attr(dependencies,[prod])",
        ),
    ] {
        let expected = checked(&root, &["query", plain], 0);
        assert_ne!(expected, b"[]\n", "{plain}");
        assert_eq!(
            checked(&root, &["query", escaped], 0),
            expected,
            "{escaped}"
        );
    }
}

#[test]
fn query_distinguishes_a_hoisted_workspace_link_from_its_target() {
    let tmp = workspace();
    let root = tmp.path().canonicalize().unwrap();
    let member = root.join("packages/lib");
    let consumer = root.join("packages/consumer");
    let child = root.join("node_modules/child");
    fs::create_dir_all(&consumer).unwrap();
    fs::create_dir_all(&child).unwrap();
    fs::write(
        consumer.join("package.json"),
        r#"{"name":"consumer","version":"1.0.0","dependencies":{"lib":"1"}}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","dependencies":{"child":"1"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
    for name in ["consumer", "lib"] {
        let target = root.join("packages").join(name);
        let link = root.join("node_modules").join(name);
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    }
    for (query, expected) in [
        ("#consumer > #lib:not(:empty)", None),
        ("#consumer > #lib:not(:type(range))", None),
        ("#consumer #lib:not(:empty)", Some("lib")),
        (":root > #lib:not(:empty)", Some("lib")),
        ("#consumer > #lib:empty", Some("lib")),
        ("#consumer > #lib > #child", Some("child")),
    ] {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", query], 0)).unwrap();
        assert_eq!(rows.len(), usize::from(expected.is_some()), "{query}");
        if let Some(name) = expected {
            assert_eq!(rows[0]["name"], name, "{query}");
        }
    }
}

#[test]
fn query_keeps_internal_store_links_until_location_ranking() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let modules = root.join("node_modules");
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"foo":"1","bar":"1"}}"#,
    )
    .unwrap();
    for name in ["foo", "bar", "child"] {
        let target = modules.join(format!(".store/{name}-hash/node_modules/{name}"));
        fs::create_dir_all(&target).unwrap();
        let mut pkg = json!({"name":name,"version":"1.0.0"});
        if name == "foo" {
            pkg["dependencies"] = json!({"bar":"1","child":"1"});
        }
        fs::write(target.join("package.json"), pkg.to_string()).unwrap();
        let mut links = Vec::new();
        if name != "child" {
            links.push(modules.join(name));
        }
        if name != "foo" {
            links.push(modules.join(".store/foo-hash/node_modules").join(name));
        }
        for link in links {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, link).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&target, link).unwrap();
        }
    }
    let locations = |query| {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", query], 0)).unwrap();
        rows.into_iter()
            .map(|item| item["location"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        locations(":root > *"),
        ["node_modules/bar", "node_modules/foo"]
    );
    assert_eq!(
        locations(":root > * > *"),
        [
            "node_modules/.store/foo-hash/node_modules/bar",
            "node_modules/.store/foo-hash/node_modules/child"
        ]
    );
    assert_eq!(
        locations(":root *"),
        [
            "node_modules/bar",
            "node_modules/.store/child-hash/node_modules/child",
            "node_modules/foo"
        ]
    );
    assert_eq!(
        locations(":root :not(:empty)"),
        ["node_modules/.store/foo-hash/node_modules/foo"]
    );
    assert_eq!(
        locations("#bar ~ *"),
        [
            "node_modules/.store/foo-hash/node_modules/child",
            "node_modules/foo"
        ]
    );
    assert!(locations(":link > :not(:link)").is_empty());
    assert_eq!(
        locations("*"),
        [
            "",
            "node_modules/bar",
            "node_modules/.store/child-hash/node_modules/child",
            "node_modules/.store/foo-hash",
            "node_modules/foo",
        ]
    );
    assert_eq!(
        locations(":root :not(:link)"),
        ["node_modules/.store/foo-hash/node_modules/foo"]
    );
    assert_eq!(locations("#foo-hash"), ["node_modules/.store/foo-hash"]);
    assert!(locations(":missing").is_empty());
}

#[test]
fn query_distinguishes_bare_pseudos_empty_nested_selectors_and_pending_combinators() {
    let tmp = dependency_project();
    let root = tmp.path().canonicalize().unwrap();
    for (query, count) in [
        (":is()", 4),
        (":is", 0),
        (":not()", 0),
        (":not", 4),
        (":root > :has()", 3),
        (":root >", 1),
        ("#none + #prod", 1),
        ("#prod,", 1),
        (":path", 0),
        (":path()", 4),
    ] {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", query], 0)).unwrap();
        assert_eq!(rows.len(), count, "{query}");
    }
    for (query, key) in [(":type", "nodes"), (":attr", "nodes"), (":attr()", "type")] {
        compare(
            &root,
            &["query", query],
            Some(&format!(
                "Cannot read properties of undefined (reading '{key}')"
            )),
        );
    }
}

#[test]
fn query_semver_validates_matcher_shape_before_matching_package_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"2.0.0"}"#,
    )
    .unwrap();
    for (query, count) in [
        (":semver(1.0.0,[version],eq,extra)", 1),
        (":semver(1.0.0,[version],lt extra)", 0),
        (r":semver(2.0.0,[version],\65 q)", 1),
        (":semver(2,[version].prod)", 1),
    ] {
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&checked(&root, &["query", query], 0)).unwrap();
        assert_eq!(rows.len(), count, "{query}");
    }
    for query in [
        ":semver(1,)",
        ":semver(,1)",
        ":semver(1,[version],)",
        ":semver(1,:attr())",
        ":attr(,[name])",
    ] {
        compare(
            &root,
            &["query", query],
            Some("Cannot read properties of undefined (reading 'type')"),
        );
    }
    for query in [":semver(bad,bar)", "#missing:attr(foo,bar)"] {
        let error: serde_json::Value =
            serde_json::from_slice(&checked(&root, &["query", query], 1)).unwrap();
        assert_eq!(error["error"]["code"], "EQUERYATTR");
    }
}

#[test]
fn query_warns_once_for_a_scoped_offline_metadata_miss() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let demo = root.join("node_modules/@scope/demo");
    fs::create_dir_all(&demo).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","dependencies":{"@scope/demo":"1"}}"#,
    )
    .unwrap();
    fs::write(
        demo.join("package.json"),
        r#"{"name":"@scope/demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "@scope:registry=http://127.0.0.1:1/path/\n",
    )
    .unwrap();
    for level in ["--loglevel=warn", "--loglevel=error"] {
        let args = ["query", ":outdated,:outdated(major)", level];
        let check = |cmd: Command, tool: &str| {
            let result = invoke(cmd, root, &args, 0, false);
            assert_eq!(result.stdout, b"[]\n");
            if level == "--loglevel=warn" {
                assert_eq!(
                    String::from_utf8(result.stderr).unwrap(),
                    format!(
                        "{tool} warn query could not retrieve packument for @scope/demo: request to http://127.0.0.1:1/path/@scope%2fdemo failed: cache mode is 'only-if-cached' but no cached response is available.\n"
                    )
                );
            } else {
                assert!(result.stderr.is_empty(), "{result:?}");
            }
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            check(npm, "npm");
        }
    }
}

#[test]
fn query_nested_attr_flattens_one_additional_array_per_pseudo() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(
        root.join("package.json"),
        json!({
            "name":"app","version":"1.0.0",
            "matrix":[[{"x":"hi"}]], "flat":[{"x":"hi"}],
            "deep":[{"info":[[{"x":"hi"}]]}],
            "config":{"x":"hi"}
        })
        .to_string(),
    )
    .unwrap();
    for (selector, matches) in [
        (":attr(matrix,:attr([x=hi]))", true),
        (":attr(matrix,[x])", false),
        (":attr(matrix,[],[x])", false),
        (":attr(flat,[x])", true),
        (":attr(flat,:attr([x=hi]))", true),
        (":attr(deep,:attr(info,[x]))", false),
        (":attr(deep,:attr(info,:attr([x=hi])))", true),
        (":attr(deep,info,:attr([x]))", true),
        (":attr(config.value,[x])", true),
        (r#":attr("config",[x])"#, false),
        (":attr([extra],config,[x])", true),
    ] {
        let output = checked(root, &["query", selector], 0);
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&output).unwrap();
        assert_eq!(rows.len(), usize::from(matches), "{selector}");
    }
}

#[test]
fn query_validates_attribute_punctuation_without_splitting_quoted_values() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(
        root.join("package.json"),
        json!({
            "name":"app","version":"1.0.0","sample":"a:b=c!,;"
        })
        .to_string(),
    )
    .unwrap();
    for (selector, summary) in [
        ("[name!=foo]", r#"Unexpected "!" found."#),
        (":attr(config,[name!=foo])", r#"Unexpected "!" found."#),
        ("[name=a:b]", r#"Unexpected ":" found."#),
        ("[name=a,b]", r#"Unexpected "," found."#),
        (
            "[name=a=b]",
            r#"Unexpected "=" found; an operator was already defined."#,
        ),
        (
            "[name==app]",
            "attributeOperators[operator] is not a function",
        ),
        ("[name=[]]", r#"Unexpected "[" found."#),
        (
            ":attr([])",
            "Cannot read properties of undefined (reading 'replace')",
        ),
    ] {
        compare(root, &["query", selector], Some(summary));
    }
    assert_eq!(checked(root, &["query", "[]"], 0), b"[]\n");
    for selector in [r#"[sample="a:b=c!,;"]"#, r"[sample=a\:b\=c\!\,\;]"] {
        let output = checked(root, &["query", selector], 0);
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&output).unwrap();
        assert_eq!(rows.len(), 1, "{selector}");
    }
}

#[test]
fn query_evaluates_attribute_operators_only_for_reached_values() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(
        root.join("package.json"),
        json!({
            "name":"app","version":"1.0.0","config":{},"empty":[],
            "mixed":[null,{"x":true}],"valid":[{"x":true},null],"unset":[null]
        })
        .to_string(),
    )
    .unwrap();
    for selector in [
        "#absent[name==app]",
        ":attr(absent,[name==app])",
        "[config==app]",
        "[empty==app]",
        ":attr(unset,[x])",
    ] {
        assert_eq!(checked(root, &["query", selector], 0), b"[]\n");
    }
    compare(
        root,
        &["query", ":attr(mixed,[x])"],
        Some("Cannot read properties of null (reading 'x')"),
    );
    compare(
        root,
        &["query", ":attr(mixed,y,[x])"],
        Some("Cannot read properties of null (reading 'y')"),
    );
    assert_ne!(checked(root, &["query", ":attr(valid,[x])"], 0), b"[]\n");
}

fn global_query_project(root: &Path) {
    let modules = if cfg!(windows) {
        "store/node_modules"
    } else {
        "store/lib/node_modules"
    };
    let parent = root.join(modules).join("parent");
    let child = parent.join("node_modules/child");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        parent.join("package.json"),
        r#"{"name":"parent","version":"1.0.0","dependencies":{"child":"^1"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
}

fn global_query_locations(root: &Path, prefix: &str, selector: &str) -> Vec<String> {
    let output = checked(
        root,
        &["query", selector, "--global", "--prefix", prefix],
        0,
    );
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&output).unwrap();
    rows.iter()
        .map(|row| row["location"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn query_global_top_matches_link_but_its_nested_child_does_not() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    global_query_project(&root);
    assert_eq!(
        global_query_locations(&root, "store", ":link"),
        ["node_modules/parent"]
    );
    assert_eq!(
        global_query_locations(&root, "store", ":link > *"),
        ["node_modules/parent/node_modules/child"]
    );
}

#[cfg(unix)]
#[test]
fn query_global_root_alias_and_target_are_both_in_inventory() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    global_query_project(&root);
    std::os::unix::fs::symlink("store", root.join("alias")).unwrap();
    let locations = |selector| global_query_locations(&root, "alias", selector);
    assert_eq!(locations(":link"), ["", "", "node_modules/parent"]);
    assert_eq!(locations(":root:empty"), [""]);
    assert_eq!(locations(":root > *"), ["node_modules/parent"]);
    assert_eq!(locations(":path(.)"), ["", ""]);
    assert_eq!(locations("[dependencies]"), ["", "node_modules/parent"]);
    assert_eq!(
        locations("*"),
        [
            "",
            "",
            "node_modules/parent",
            "node_modules/parent/node_modules/child"
        ]
    );
}

#[test]
fn global_inspection_resolves_parent_components_before_reading_the_prefix() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    global_query_project(&root);
    fs::create_dir_all(root.join("empty/lib")).unwrap();
    let store = "store/missing/..";
    assert_eq!(
        global_query_locations(&root, store, "#parent"),
        ["node_modules/parent"]
    );
    let listing = checked(&root, &["ls", "--json", "--global", "--prefix", store], 0);
    let result: serde_json::Value = serde_json::from_slice(&listing).unwrap();
    assert_eq!(result["dependencies"]["parent"]["version"], "1.0.0");
    assert!(result.get("resolved").is_none());
    compare(
        &root,
        &["why", "absent", "--json", "--global", "--prefix", store],
        Some("No dependencies found matching absent"),
    );
    let outdated = checked(
        &root,
        &[
            "outdated",
            "--json",
            "--global",
            "--prefix",
            "empty/missing/..",
        ],
        0,
    );
    assert_eq!(outdated, b"{}\n");
    for path in ["store/missing", "empty/missing"] {
        assert!(!root.join(path).exists());
    }
}

#[cfg(unix)]
#[test]
fn global_listing_distinguishes_a_link_root_from_its_physical_children() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    global_query_project(&root);
    std::os::unix::fs::symlink("store", root.join("alias")).unwrap();
    let listing = |flags: &[&str]| {
        let mut args = vec!["ls", "--global", "--prefix", "alias"];
        args.extend_from_slice(flags);
        String::from_utf8(checked(&root, &args, 0)).unwrap()
    };
    let link = root.join("alias/lib");
    let store = root.join("store/lib");
    let parent = store.join("node_modules/parent");
    let child = parent.join("node_modules/child");
    assert_eq!(
        listing(&["--no-unicode", "--no-color"]),
        format!("{} -> ./\n`-- parent@1.0.0\n\n", link.display())
    );
    assert_eq!(
        listing(&["--parseable"]),
        format!("{}\n{}\n", link.display(), parent.display())
    );
    assert_eq!(
        listing(&["parent", "--long", "--parseable"]),
        format!("{}:parent@1.0.0\n", parent.display())
    );
    assert_eq!(
        listing(&["--all", "--long", "--parseable"]),
        format!(
            "{}:lib@:{}\n{}:parent@1.0.0\n{}:child@1.0.0\n",
            link.display(),
            store.display(),
            parent.display(),
            child.display()
        )
    );
    let result: serde_json::Value =
        serde_json::from_str(&listing(&["--all", "--long", "--json"])).unwrap();
    assert_eq!(result["path"], json!(link));
    assert_eq!(result["_dependencies"], json!({}));
    let dep = &result["dependencies"]["parent"];
    assert_eq!(dep["path"], json!(parent));
    assert_eq!(dep["_dependencies"]["child"], "^1");
    assert_eq!(dep["dependencies"]["child"]["path"], json!(child));
}

#[cfg(unix)]
#[test]
fn query_global_directory_links_follow_their_installed_target() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let prefix = root.join("store/lib");
    let demo = prefix.join("vendor/demo");
    let child = demo.join("node_modules/child");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir_all(prefix.join("node_modules")).unwrap();
    fs::write(
        demo.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","dependencies":{"child":"^1"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink("../vendor/demo", prefix.join("node_modules/demo")).unwrap();
    let query = |selector| global_query_locations(&root, "store", selector);
    for selector in [
        ":link",
        ":type(directory)",
        ":path(vendor/demo)",
        ":root > *",
    ] {
        assert_eq!(query(selector), ["vendor/demo"], "{selector}");
    }
    for selector in [":type(range)", ":link > *", ":root > * > *"] {
        assert_eq!(
            query(selector),
            ["vendor/demo/node_modules/child"],
            "{selector}"
        );
    }
    assert_eq!(
        query(":empty"),
        ["vendor/demo", "vendor/demo/node_modules/child"]
    );
}

// workspaces/arborist/lib/calc-dep-flags.js propagates each combination
// past the shared package. Use both the hoisted node and its child so a
// late path that clears flags must also enqueue the child again.
#[test]
fn explain_propagates_all_pairs_of_dependency_flags_to_hoisted_descendants() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let kinds = ["prod", "dev", "optional", "peer", "peer-opt"];
    let mut providers = kinds.map(|name| json!({"name":name,"version":"1.0.0","dependencies":{}}));
    let mut names = Vec::new();
    let mut flags = Vec::new();
    let write = |pkg: &serde_json::Value| {
        let dir = root
            .join("node_modules")
            .join(pkg["name"].as_str().unwrap());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    };
    for (i, left) in kinds.iter().enumerate() {
        for (j, right) in kinds.iter().enumerate().skip(i) {
            let flag = match (*left, *right) {
                ("dev", "dev") => "dev",
                ("dev", "optional" | "peer-opt") => "devOptional",
                ("optional", "optional" | "peer-opt") => "optional",
                ("peer", "peer" | "peer-opt") => "peer",
                ("peer-opt", "peer-opt") => "extraneous",
                _ => "prod",
            };
            let shared = format!("shared-{left}-{right}");
            let child = format!("{shared}-child");
            providers[i]["dependencies"][&shared] = json!("1");
            providers[j]["dependencies"][&shared] = json!("1");
            write(&json!({"name":shared,"version":"1.0.0","dependencies":{(child.clone()):"1"}}));
            write(&json!({"name":child,"version":"1.0.0"}));
            names.extend([shared, child]);
            flags.extend([flag, flag]);
        }
    }
    for provider in &providers {
        write(provider);
    }
    fs::write(
        root.join("package.json"),
        json!({
            "name":"app","version":"1.0.0",
            "dependencies":{"prod":"1"},"devDependencies":{"dev":"1"},
            "optionalDependencies":{"optional":"1"},
            "peerDependencies":{"peer":"1","peer-opt":"1"},
            "peerDependenciesMeta":{"peer-opt":{"optional":true}}
        })
        .to_string(),
    )
    .unwrap();

    // loadActual attaches incoming edges as concurrent reads complete.
    // Compare the complete explanations without imposing a read order.
    fn order_incoming(row: &mut serde_json::Value) {
        if let Some(edges) = row
            .get_mut("dependents")
            .and_then(serde_json::Value::as_array_mut)
        {
            edges.sort_by(|a, b| {
                a["from"]["location"]
                    .as_str()
                    .cmp(&b["from"]["location"].as_str())
            });
            for edge in edges {
                order_incoming(&mut edge["from"]);
            }
        }
    }
    let mut args = vec!["why", "--json"];
    args.extend(names.iter().map(String::as_str));
    let explain = |cmd: Command| {
        let bytes = run(cmd, root, &args, 0, true);
        let mut rows: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(rows.len(), 30);
        for ((row, name), flag) in rows.iter_mut().zip(&names).zip(&flags) {
            assert_eq!(row["name"], name.as_str());
            if *flag == "extraneous" {
                assert_eq!(row["extraneous"], true, "{name}");
                assert!(row.get("dev").is_none());
            } else {
                assert!(row.get("extraneous").is_none());
                for key in ["dev", "optional", "devOptional", "peer"] {
                    assert_eq!(row[key], key == *flag, "{name} {key}");
                }
            }
            order_incoming(row);
        }
        rows
    };
    let actual = explain(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(actual, explain(npm));
    }
}

// npm/cli 7acc3775 load-virtual.js #loadNode and test/consistent-resolve.js.
// Short ls and query use Node.resolved. Long ls also spreads Node.package.
#[test]
fn virtual_inspection_normalizes_hosted_and_bare_archive_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let root = Path::new(dir.to_str().unwrap().trim_start_matches(r"\\?\"));
    let manifest = json!({"name":"demo","version":"1.0.0","dependencies":{"a":"1"}});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let archive = format!("file:{}", root.join("vendor").join("a.tgz").display());
    for (raw, expected) in [
        ("github:a/b#main", "git+ssh://git@github.com/a/b.git#main"),
        ("./vendor/a.tgz", archive.as_str()),
    ] {
        let lock = json!({"lockfileVersion":3,"packages":{
            "":manifest,"node_modules/a":{"version":"1.0.0","resolved":raw}
        }});
        let path = root.join("package-lock.json");
        fs::write(&path, lock.to_string()).unwrap();
        let read = |args: &[&str]| {
            serde_json::from_slice::<serde_json::Value>(&checked(root, args, 0)).unwrap()
        };
        let short = read(&["ls", "--json", "--package-lock-only"]);
        assert_eq!(short["dependencies"]["a"]["resolved"], expected);
        let long = read(&["ls", "--json", "--long", "--package-lock-only"]);
        assert_eq!(long["dependencies"]["a"]["resolved"], raw);
        let query = read(&["query", "*", "--package-lock-only"]);
        assert_eq!(query[1]["resolved"], expected);
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
        assert!(!root.join("vendor").exists());
        assert!(!root.join("node_modules").exists());
    }
}
