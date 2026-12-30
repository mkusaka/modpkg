//! Config shorthand and boolean value handling from npm/cli and nopt.
use std::{fs, path::Path, process::Command};

fn read(root: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_lowercase();
        if name.starts_with("npm_config_") {
            cmd.env_remove(key);
        }
    }
    let output = cmd
        .args(args)
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "true")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    text.replace("\r\n", "\n")
}

#[test]
fn config_get_shorthands() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cases: &[(&[&str], &str)] = &[
        (&["c", "get", "location", "-L", "project"], "project"),
        (&["config", "get", "loglevel", "--dd"], "verbose"),
        (&["get", "loglevel", "-q"], "warn"),
        (&["config", "get", "global", "--local"], "false"),
        (&["get", "global", "-g=false"], "false"),
        (&["get", "long", "-l", "false"], "false"),
        (&["get", "parseable", "-p"], "true"),
        (&["get", "description", "--desc"], "true"),
        (&["get", "description", "--desc=false"], "false"),
        (
            &["c", "get", "save-dev", "save-exact", "-D", "-E"],
            "save-dev=true\nsave-exact=true",
        ),
        (
            &["get", "ignore-scripts", "--ignore-scripts", "false"],
            "false",
        ),
        (
            &["get", "registry", "--reg=http://127.0.0.1:1/"],
            "http://127.0.0.1:1/",
        ),
        (
            &[
                "get",
                "fund",
                "audit",
                "bin-links",
                "--no-fund",
                "--no-audit",
                "--no-bin-links",
            ],
            "fund=false\naudit=false\nbin-links=false",
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(read(root, args).trim(), *expected, "{args:?}");
    }
    assert!(!root.join(".npmrc").exists());
}

#[test]
fn list_reads_inline_json_and_keeps_private_values_redacted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let config = "//example.invalid/:_authToken=private-fixture\n";
    fs::write(root.join(".npmrc"), config).unwrap();
    let output = read(root, &["c", "ls", "--json=true", "-D", "-p"]);
    assert!(!output.contains("private-fixture"));
    let values: serde_json::Value = serde_json::from_str(&output).unwrap();
    for key in ["json", "save-dev", "parseable"] {
        assert_eq!(values[key], true, "{key}");
    }
    assert_eq!(fs::read_to_string(root.join(".npmrc")).unwrap(), config);
}
