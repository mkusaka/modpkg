//! npm/cli workspaces/config/lib/set-envs.js with run, ci and lifecycle hooks.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn probe(args: &[&str], inherited_ignore: bool) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut pkg = json!({"name":"env","version":"1.0.0","scripts":{}});
    for event in [
        "preprobe",
        "probe",
        "postprobe",
        "preinstall",
        "postinstall",
    ] {
        pkg["scripts"][event] = "node probe.cjs".into();
    }
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock = json!({
        "name":"env","version":"1.0.0","lockfileVersion":3,
        "packages":{"":{"name":"env","version":"1.0.0","hasInstallScript":true}}
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(
        root.join(".npmrc"),
        "call=private-fixture\n//example.invalid/:_authToken=private-fixture\n",
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const fs = require("node:fs")
const env = process.env
const row = {
  event: env.npm_lifecycle_event, command: env.npm_command, args: process.argv.slice(2)
}
for (const key of ["if_present", "ignore_scripts", "foreground_scripts", "offline",
                   "force", "fund", "audit", "bin_links", "prefer_offline", "strict_peer_deps",
                   "allow_scripts", "workspace"]) {
  row[key] = env["npm_config_" + key]
}
if (Object.values(env).includes('private-fixture')) throw Error('private setting leaked')
fs.appendFileSync("trace", JSON.stringify(row) + "\n")"#,
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_lowercase();
        if name.starts_with("npm_") {
            cmd.env_remove(key);
        }
    }
    if inherited_ignore {
        cmd.env("npm_config_ignore_scripts", "true");
    }
    let out = cmd
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    fs::read_to_string(root.join("trace"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn explicit_run_ignores_only_surrounding_hooks() {
    let args = [
        "run",
        "probe",
        "--ignore-scripts",
        "--if-present",
        "--offline",
        "--",
        "--force",
    ];
    assert_eq!(
        probe(&args, false),
        [json!({
            "event":"probe","command":"run","args":["--force"],
            "ignore_scripts":"true","offline":"true"
        })]
    );
}

#[test]
fn pre_and_post_hooks_receive_nondefault_settings_without_arguments() {
    let args = [
        "--no-audit",
        "--no-fund",
        "run",
        "probe",
        "--no-bin-links",
        "--strict-peer-deps",
        "--prefer-offline",
        "--foreground-scripts",
        "--offline",
        "--if-present",
        "--no-ignore-scripts",
        "-f",
        "--",
        "--no-fund",
    ];
    let expected = ["preprobe", "probe", "postprobe"].map(|event| {
        let supplied = if event == "probe" {
            vec!["--no-fund"]
        } else {
            vec![]
        };
        json!({
            "event":event,"command":"run","args":supplied,
            "foreground_scripts":"true","offline":"true","force":"true",
            "fund":"","audit":"","bin_links":"","prefer_offline":"true","strict_peer_deps":"true"
        })
    });
    assert_eq!(probe(&args, false), expected);
}

#[test]
fn cli_resets_an_inherited_nondefault_for_every_hook() {
    let args = ["run", "probe", "--offline", "--no-ignore-scripts"];
    let expected = ["preprobe", "probe", "postprobe"].map(|event| {
        json!({"event":event,"command":"run","args":[],"ignore_scripts":"","offline":"true"})
    });
    assert_eq!(probe(&args, true), expected);
}

#[test]
fn clean_install_uses_the_same_child_config_export_rules() {
    let args = [
        "ci",
        "--offline",
        "--no-audit",
        "--no-fund",
        "--foreground-scripts",
    ];
    let expected = ["preinstall", "postinstall"].map(|event| {
        json!({
            "event":event,"command":"ci","args":[],
            "foreground_scripts":"true","offline":"true","fund":"","audit":""
        })
    });
    assert_eq!(probe(&args, false), expected);
}
