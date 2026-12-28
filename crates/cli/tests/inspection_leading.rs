//! npm/cli test/lib/commands/ls.js:501,1990,3129 plus leading alias options.
use std::{fs, process::Command};

fn compare(args: &[&str], status: i32) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("probe");
    let dep = root.join("node_modules/dep");
    fs::create_dir_all(&dep).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"probe","version":"1.0.0","dependencies":{"dep":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"dep","version":"1.0.0"}"#,
    )
    .unwrap();
    invoke(&root, args, status, None)
}

fn invoke(root: &std::path::Path, args: &[&str], status: i32, error: Option<&str>) -> String {
    let run = |mut cmd: Command| {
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
        let output = cmd
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .env("npm_config_userconfig", home.path().join("user.npmrc"))
            .env("npm_config_globalconfig", home.path().join("global.npmrc"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
        if let Some(code) = error {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(code),
                "{args:?}: {output:?}"
            );
        } else {
            assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
        }
        String::from_utf8(output.stdout).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm), "{args:?}");
    }
    actual
}

#[test]
fn absent_filters_have_mode_specific_status_without_diagnostics() {
    let plain = compare(&["--unicode", "false", "list", "absent"], 1);
    assert!(plain.starts_with("probe@1.0.0 "));
    assert!(plain.ends_with("\n\x60-- (empty)\n\n"));
    let json = compare(&["--json", "true", "list", "absent"], 1);
    assert_eq!(
        json,
        "{\n  \"version\": \"1.0.0\",\n  \"name\": \"probe\"\n}\n"
    );
    assert_eq!(compare(&["--parseable", "true", "list", "absent"], 0), "\n");
    assert_eq!(compare(&["ls", "--all", "--parseable", "absent"], 0), "\n");
}

#[test]
fn leading_option_pairs_preserve_the_alias_and_first_filter() {
    let listed = compare(
        &[
            "--depth",
            "0",
            "--parseable",
            "true",
            "--package-lock-only",
            "false",
            "la",
            "dep",
        ],
        0,
    );
    assert_eq!(listed.lines().count(), 1);
    assert!(listed.trim_end().ends_with(":dep@1.0.0"));
    let explained = compare(&["--color", "false", "--json", "true", "why", "dep"], 0);
    let doc: serde_json::Value = serde_json::from_str(&explained).unwrap();
    assert_eq!(doc[0]["location"], "node_modules/dep");
}

#[test]
fn dot_and_project_name_do_not_select_the_root_itself() {
    // npm/cli test/lib/commands/ls.js:422 snapshots the text. Also check
    // the real CLI exit status and both structured output modes.
    let plain = compare(&["ls", "--no-unicode", "--depth=0", "."], 1);
    assert!(plain.ends_with("\n\x60-- (empty)\n\n"));
    let json = compare(&["ls", "probe", "--json"], 1);
    assert_eq!(
        json,
        "{\n  \"version\": \"1.0.0\",\n  \"name\": \"probe\"\n}\n"
    );
    assert_eq!(compare(&["--parseable", "list", "probe"], 0), "\n");
}

#[test]
fn long_json_missing_dependency_preserves_the_complete_problem_tree() {
    // npm/cli test/lib/commands/ls.js:2959. Retain the original graph
    // and verify the full serialized result, including the shared dog.
    let cases: serde_json::Value = serde_json::from_str(include_str!("fixtures/ls.json")).unwrap();
    let files = &cases["fixtures"]["2959"];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("test-npm-ls");
    for (name, entry) in files["node_modules"].as_object().unwrap() {
        let dir = root.join("node_modules").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), entry["package.json"].to_string()).unwrap();
    }
    fs::write(root.join("package.json"), files["package.json"].to_string()).unwrap();
    let actual = invoke(
        &root,
        &["--json", "--all", "--long", "list"],
        1,
        Some("ELSPROBLEMS"),
    );
    let doc: serde_json::Value = serde_json::from_str(&actual).unwrap();
    assert_eq!(doc["error"]["code"], "ELSPROBLEMS");
    assert_eq!(doc["error"]["summary"], cases["cases"]["2959"]["message"]);
    assert_eq!(doc["dependencies"]["ipsum"]["required"], "^1.0.0");
    assert_eq!(
        doc["dependencies"]["foo"]["dependencies"]["dog"]["version"],
        "1.0.0"
    );
}

#[test]
fn missing_empty_range_defaults_only_the_required_field() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("probe");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"probe","version":"1.0.0","dependencies":{"missing":""}}"#,
    )
    .unwrap();
    let actual = invoke(&root, &["ls", "--json", "--long"], 1, Some("ELSPROBLEMS"));
    let doc: serde_json::Value = serde_json::from_str(&actual).unwrap();
    let problem = "missing: missing@, required by probe@1.0.0";
    assert_eq!(doc["_dependencies"]["missing"], "");
    assert_eq!(
        doc["dependencies"]["missing"],
        serde_json::json!({"required":"*","missing":true,"problems":[problem]})
    );
    assert_eq!(
        doc["error"],
        serde_json::json!({"code":"ELSPROBLEMS","summary":problem,"detail":""})
    );
}

#[test]
fn package_option_values_are_not_commands_or_filters() {
    let paths = compare(&["--package", "why", "list", "--parseable"], 0);
    assert_eq!(paths.lines().count(), 2);
    for args in [
        &["--package", "list", "--json", "why", "dep"][..],
        &["--package=ls", "why", "--json", "--", "dep"][..],
    ] {
        let output = compare(args, 0);
        let doc: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(doc[0]["location"], "node_modules/dep");
    }
}

#[test]
fn literal_package_after_separator_remains_a_filter() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("probe");
    let child = root.join("node_modules/--package");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"probe","version":"1.0.0","dependencies":{"--package":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"--package","version":"1.0.0"}"#,
    )
    .unwrap();
    let lines = invoke(&root, &["--parseable", "list", "--", "--package"], 0, None);
    assert_eq!(lines, "\n");
    let summary = "No dependencies found matching --package";
    let output = invoke(
        &root,
        &["why", "--json", "--", "--package"],
        1,
        Some(summary),
    );
    let doc: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(
        doc["error"],
        serde_json::json!({"summary":summary,"detail":""})
    );
}

#[test]
fn broken_root_keeps_dependency_problems_and_the_json_error() {
    // npm/cli test/lib/commands/ls.js:3915 with a second diagnostic.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("probe");
    let demo = root.join("node_modules/demo");
    fs::create_dir_all(&demo).unwrap();
    fs::write(root.join("package.json"), "{broken json").unwrap();
    fs::write(
        demo.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    let actual = invoke(&root, &["--json", "ls"], 1, Some("EJSONPARSE"));
    let doc: serde_json::Value = serde_json::from_str(&actual).unwrap();
    let issues = doc["problems"].as_array().unwrap();
    assert_eq!(issues.len(), 2);
    assert!(
        issues[0]
            .as_str()
            .unwrap()
            .starts_with("extraneous: demo@1.0.0 ")
    );
    assert!(
        issues[1]
            .as_str()
            .unwrap()
            .ends_with(": Failed to parse root package.json")
    );
    assert_eq!(doc["invalid"], true);
    assert_eq!(doc["dependencies"]["demo"]["extraneous"], true);
    assert_eq!(doc["dependencies"]["demo"]["problems"][0], issues[0]);
    assert_eq!(doc["error"]["code"], "EJSONPARSE");
    assert_eq!(doc["error"]["summary"], "Failed to parse root package.json");
}
