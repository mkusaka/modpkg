//! Executable checks against the pinned npm/cli lib/utils/cmd-list.js table.
use std::{collections::HashMap, fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "true")
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_registry", "https://registry.invalid/")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn all_aliases_dispatch_the_canonical_help() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut expected = HashMap::new();
    let mut aliases = 0;
    for line in include_str!("fixtures/command-list.tsv").lines() {
        let (name, target) = line.split_once('\t').unwrap();
        if name == target {
            continue;
        }
        aliases += 1;
        let help = expected
            .entry(target)
            .or_insert_with(|| run(root, &["help", target]));
        assert!(
            !help.is_empty() && !help.starts_with("No matches"),
            "{target}"
        );
        assert_eq!(run(root, &[name, "--help"]), help.as_str(), "{name}");
    }
    assert_eq!(aliases, 56);
    assert_eq!(root.read_dir().unwrap().count(), 0);
}

#[test]
fn usage_flags_select_topics_before_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let general = run(root, &["help"]);
    for flag in ["-?", "-H", "--usage", "--usage=true"] {
        assert_eq!(run(root, &[flag]), general);
    }
    for (alias, command) in [
        ("installTest", "install-test"),
        ("install-cl", "ci"),
        ("isntall", "install"),
        ("distTags", "dist-tag"),
        ("verison", "version"),
    ] {
        let expected = run(root, &["help", command]);
        assert_eq!(run(root, &[alias, "--offline", "--help"]), expected);
        let reference = run(root, &[command, "--usage"]);
        assert_eq!(run(root, &[alias, "--offline", "-H"]), reference);
        assert_eq!(run(root, &["--usage", alias]), reference);
        assert_eq!(run(root, &[alias, "--usage=true"]), reference);
        assert_eq!(run(root, &[alias, "-?"]), reference);
        assert_eq!(run(root, &[alias, "-h"]), reference);
    }
    assert_eq!(root.read_dir().unwrap().count(), 0);
}

#[test]
fn project_prefix_before_or_after_alias() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("nested project");
    let dep = child.join("node_modules/demo");
    fs::create_dir_all(&dep).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"outer"}"#).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"inner","version":"1.0.0","dependencies":{"demo":"1"}}"#,
    )
    .unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    for (name, command, terms) in [
        ("la", "ll", &[][..]),
        ("list", "ls", &[][..]),
        ("why", "explain", &["demo"][..]),
        ("quer", "query", &["#demo"][..]),
    ] {
        let invoke = |args: &[&str]| {
            let mut args = args.to_vec();
            args.extend_from_slice(terms);
            args.push("--json");
            run(root, &args)
        };
        let expected = invoke(&["--prefix", "nested project", command]);
        assert!(expected.contains("demo"), "{expected}");
        assert_eq!(invoke(&["-C", "nested project", name]), expected);
        assert_eq!(invoke(&[name, "-C=nested project"]), expected);
        assert_eq!(invoke(&[name, "--prefix", "nested project"]), expected);
    }
    for args in [
        ["prefix", "-C", "nested project"],
        ["-C", "nested project", "prefix"],
    ] {
        let path = run(root, &args);
        assert_eq!(
            Path::new(path.trim()).canonicalize().unwrap(),
            child.canonicalize().unwrap()
        );
    }
}
