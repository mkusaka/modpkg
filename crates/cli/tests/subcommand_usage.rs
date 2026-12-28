//! Offline dispatch coverage for npm/cli lib/npm.js execCommandClass.
use serde_json::Value;
use std::{collections::BTreeMap, process::Command};

fn invoke(args: &[&str], success: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    String::from_utf8(if success { out.stdout } else { out.stderr }).unwrap()
}

#[test]
fn grouped_usage_selects_one_child_before_validation_or_io() {
    let groups: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../src/commands/help/subcommands.json")).unwrap();
    let mut total = 0;
    for (parent, group) in groups {
        for child in group[2].as_array().unwrap() {
            let action = child[0].as_str().unwrap();
            let title = child[1].as_str().unwrap();
            let syntax = child[2].as_str().unwrap();
            let output = invoke(&[&parent, action, "--usage"], true);
            let header = format!("{title}\n\nUsage:\nmod {parent} {action} {syntax}\n\nOptions:");
            assert!(output.contains(&header), "{output}");
            assert!(output.contains(&format!("Run \"mod help {parent}\"")));
            assert!(!output.contains("Subcommands:"));
            let mut flags = output.lines().filter_map(|line| {
                let name = line.strip_prefix("  ")?;
                if !name.starts_with('-') {
                    return None;
                }
                name.split('|')
                    .find_map(|part| part.strip_prefix("--"))
                    .and_then(|s| s.split_ascii_whitespace().next())
            });
            for flag in child[3].as_array().unwrap() {
                assert_eq!(flags.next(), flag[0].as_str(), "{output}");
            }
            assert_eq!(flags.next(), None, "{output}");
            assert_eq!(invoke(&["--usage", &parent, action], true), output);
            total += 1;
        }
    }
    assert_eq!(total, 11);
}

#[test]
fn abbreviation_and_option_values_do_not_replace_the_action() {
    let expected = invoke(&["stage", "view", "--usage"], true);
    let registry = "http://127.0.0.1:1/";
    for flag in ["--usage=true", "--help", "-?", "-H"] {
        let args = ["stag", "--registry", registry, flag, "view"];
        assert_eq!(invoke(&args, true), expected);
    }
    let message = invoke(&["stage", "missing", "--usage"], false);
    assert!(message.contains("Unknown subcommand: missing"), "{message}");
    assert!(message.contains("mod stage publish"), "{message}");
}

#[test]
fn positive_usage_values_do_not_become_subcommand_names() {
    for command in ["stage", "trust"] {
        let expected = invoke(&[command, "list", "--usage"], true);
        for flag in ["--help", "--usage", "-h", "-H", "-?"] {
            assert_eq!(invoke(&[command, flag, "true", "list"], true), expected);
            let inline = format!("{flag}=true");
            assert_eq!(invoke(&[command, &inline, "list"], true), expected);
        }
    }
}

#[test]
fn trust_usage_identifies_local_aliases_and_required_flags() {
    let output = invoke(&["trust", "github", "--usage"], true);
    for flag in [
        "--file (required)",
        "--repository|--repo",
        "--environment|--env",
        "--allow-stage-publish|--allow-staged-publish",
    ] {
        assert!(output.contains(flag), "{output}");
    }
}
