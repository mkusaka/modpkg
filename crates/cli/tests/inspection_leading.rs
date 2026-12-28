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
    let run = |mut cmd: Command| {
        let home = tempfile::tempdir().unwrap();
        cmd.current_dir(&root).env_clear();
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
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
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
