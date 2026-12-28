//! CLI-visible portion of npm/cli test/lib/load-all-commands.js.
//! Rust has no JS constructor, async arity or prototype to inspect.
use serde_json::Value;
use std::{collections::BTreeMap, process::Command};

#[test]
fn all_commands_render_pinned_usage_offline() {
    let topics: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../src/commands/help/topics.json")).unwrap();
    let groups: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../src/commands/help/subcommands.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut params = 0;
    let mut workspaces = 0;
    let mut no_params = 0;
    let mut loaded = std::collections::BTreeSet::new();
    for row in include_str!("fixtures/command-list.tsv").lines() {
        let (name, target) = row.split_once('\t').unwrap();
        if name != target {
            continue;
        }
        assert!(loaded.insert(name), "{name}");
        let metadata = topics.get(name).or_else(|| groups.get(name)).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("npm_config_offline", "true")
            .env("npm_config_registry", "http://127.0.0.1:1/")
            .args([name, "--usage"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {out:?}");
        assert!(out.stderr.is_empty(), "{name}: {out:?}");
        let usage = String::from_utf8(out.stdout).unwrap();
        let footer = format!("Run \"mod help {name}\" for more info\n");
        assert!(usage.ends_with(&footer), "{name}");
        assert_eq!(usage.matches("\nUsage:").count(), 1, "{name}");
        let description = metadata[0].as_str().unwrap();
        assert!(!description.is_empty());
        assert_eq!(usage.lines().next(), Some(description), "{name}");
        let synopsis = usage.split_once("\n\nUsage:\n").unwrap().1;
        if groups.contains_key(name) {
            for child in metadata[2].as_array().unwrap() {
                let action = child[0].as_str().unwrap();
                let syntax = child[2].as_str().unwrap();
                let line = format!("mod {name} {action} {syntax}");
                assert!(synopsis.lines().any(|s| s == line), "{line}");
            }
            continue;
        }
        let syntax = metadata[1].as_str().unwrap().replace("`npm ", "`mod ");
        for example in syntax.split('\n') {
            let line = format!("mod {name} {example}");
            assert!(synopsis.lines().any(|s| s == line.trim_end()), "{line}");
        }
        let mut flags = synopsis.lines().filter_map(|line| {
            let option = line.strip_prefix("  ")?;
            if option.starts_with(' ') {
                return None;
            }
            option.rsplit('|').next()?.strip_prefix("--")
        });
        no_params += usize::from(metadata[2].as_array().unwrap().is_empty());
        for param in metadata[2].as_array().unwrap() {
            assert_eq!(flags.next(), param.as_str(), "{name}");
            params += 1;
        }
        assert_eq!(flags.next(), None, "{name}");
        if metadata[3].as_bool().unwrap() {
            workspaces += 1;
        }
    }
    assert_eq!(loaded.len(), 68);
    assert!(no_params > 0);
    assert_eq!(topics.len() + groups.len(), 68);
    assert_eq!(params, 503);
    assert_eq!(workspaces, 38);
}
