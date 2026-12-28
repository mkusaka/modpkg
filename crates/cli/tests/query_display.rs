//! Compare npm/cli query.js #output and BaseCommand.checkExpected on pipes.
use std::{fs, process::Command};

fn query(
    mut cmd: Command,
    root: &std::path::Path,
    selector: &str,
    flags: &[&str],
    status: i32,
) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    cmd.current_dir(root).env_clear();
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
    let result = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_offline", "true")
        .args(["query", selector])
        .args(flags)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(status), "{flags:?} {result:?}");
    result
}

fn check(flags: &[&str], config: &str, expected: Option<&str>, color: bool) {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"query-display","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.path().join(".npmrc"), config).unwrap();
    let run = |cmd: Command| {
        let result = query(cmd, root.path(), "#not-installed", flags, 1);
        assert_eq!(result.stdout, b"[]\n", "{flags:?} {result:?}");
        String::from_utf8(result.stderr).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    let prefix = if color {
        "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94mquery\x1b[39m"
    } else {
        "mod warn query"
    };
    assert_eq!(
        actual,
        expected
            .map(|message| format!("{prefix} {message}\n"))
            .unwrap_or_default(),
        "{flags:?}"
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm).replacen("npm", "mod", 1), "{flags:?}");
    }
}

#[test]
fn forced_color_styles_only_the_query_warning() {
    check(
        &["--color=always", "--expect-result-count=1"],
        "",
        Some("Expected 1 result, got 0"),
        true,
    );
    check(
        &["--color", "true", "--expect-results"],
        "",
        Some("Expected results, got 0"),
        false,
    );
    check(
        &["--no-color", "--expect-result-count=2"],
        "color=always\n",
        Some("Expected 2 results, got 0"),
        false,
    );
}

#[test]
fn silent_or_error_level_keeps_json_and_failure_status() {
    check(&["--silent", "--expect-results"], "", None, false);
    check(
        &["--loglevel", "error", "--expect-result-count=2"],
        "",
        None,
        false,
    );
    check(&["--expect-results"], "loglevel=silent\n", None, false);
}

#[test]
fn query_root_uses_javascript_object_key_order_and_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    fs::create_dir(&root).unwrap();
    let manifest = r#"{"name":"app","version":"1.0.0","extra":[{"x":2.0,"10":"ten","01":"other","2":3.0}],"7":"seven"}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    let run = |cmd| {
        let output = query(cmd, &root, ":root", &["--color=always"], 0);
        assert!(output.stderr.is_empty(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    let doc: serde_json::Value = serde_json::from_str(&actual).unwrap();
    assert_eq!(doc.as_array().unwrap().len(), 1);
    let item = &doc[0];
    assert_eq!(item.as_object().unwrap().keys().next().unwrap(), "7");
    let extra = &item["extra"][0];
    assert_eq!(
        extra
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["2", "10", "x", "01"]
    );
    assert_eq!(extra["x"].as_i64(), Some(2));
    assert_eq!(extra["2"].as_i64(), Some(3));
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm));
    }
}

#[test]
fn configured_and_cli_counts_use_javascript_numbers() {
    check(
        &["--expect-result-count=1.5"],
        "",
        Some("Expected 1.5 results, got 0"),
        false,
    );
    check(
        &["--expect-result-count=1e0", "--offline"],
        "",
        Some("Expected 1 result, got 0"),
        false,
    );
    check(
        &["--expect-result-count=-1"],
        "",
        Some("Expected -1 results, got 0"),
        false,
    );
    check(
        &[],
        "expect-result-count=2.5\n",
        Some("Expected 2.5 results, got 0"),
        false,
    );
}

#[test]
fn contradictory_expectations_fail_in_argument_order() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    for (flags, message) in [
        (
            ["--no-expect-results", "--expect-result-count=0"],
            "--expect-result-count cannot be provided when using --expect-results",
        ),
        (
            ["--expect-result-count=0", "--no-expect-results"],
            "--expect-results cannot be provided when using --expect-result-count",
        ),
    ] {
        let run = |cmd| {
            let output = query(cmd, root.path(), "#not-installed", &flags, 1);
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(stderr.contains(message), "{flags:?}: {stderr}");
        };
        run(Command::new(env!("CARGO_BIN_EXE_mod")));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            run(npm);
        }
    }
}

#[test]
fn nested_query_uses_project_configuration_and_only_the_first_selector() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    let nested = root.join("src/nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "expect-result-count=1\n").unwrap();
    fs::write(nested.join(".npmrc"), "expect-result-count=0\n").unwrap();
    for (flags, status) in [
        (vec![], 1),
        (vec![":root"], 1),
        (vec![":root", "--expect-result-count=0"], 0),
        (vec![":root", "--prefix=."], 0),
    ] {
        let run = |cmd| {
            let output = query(cmd, &nested, "#not-installed", &flags, status);
            assert_eq!(output.stdout, b"[]\n", "{flags:?}");
            String::from_utf8(output.stderr).unwrap()
        };
        let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
        assert_eq!(
            actual,
            if status == 1 {
                "mod warn query Expected 1 result, got 0\n"
            } else {
                ""
            },
            "{flags:?}"
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, run(npm).replacen("npm", "mod", 1), "{flags:?}");
        }
    }
}

#[test]
fn result_count_distinguishes_explicit_null_and_invalid_values() {
    for (flag, expected) in [
        ("--expect-result-count", "1 result"),
        ("--no-expect-result-count", "null results"),
        ("--expect-result-count=false", "null results"),
        ("--expect-result-count=null", "null results"),
        ("--expect-result-count=1e3000", "Infinity results"),
        ("--expect-result-count=-Infinity", "-Infinity results"),
    ] {
        check(
            &[flag],
            "",
            Some(&format!("Expected {expected}, got 0")),
            false,
        );
    }
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    for flags in [
        ["--expect-result-count=1", "--expect-result-count=bad"],
        ["--no-expect-results", "--expect-result-count=bad"],
    ] {
        let run = |cmd| {
            let output = query(cmd, root.path(), "#not-installed", &flags, 0);
            assert_eq!(output.stdout, b"[]\n");
            String::from_utf8(output.stderr)
                .unwrap()
                .replace("npm warn ", "mod warn ")
        };
        let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
        assert_eq!(
            actual,
            concat!(
                "mod warn invalid config expect-result-count=\"bad\" set in command line options\n",
                "mod warn invalid config Must be one of: null, numeric value\n",
            )
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, run(npm));
        }
    }
}
