//! Command matrix from npm/cli test/lib/docs.js. The independent
//! fixture comes from tap-snapshots/test/lib/docs.js.test.cjs at
//! 7acc37758c66bd6c7fb04d80e21b61c2e886a71a (Artistic-2.0).
use std::collections::BTreeMap;
use std::process::Command;

const DEFAULT_TOPICS: &[&str] = &[
    "completion",
    "deprecate",
    "doctor",
    "edit",
    "explain",
    "explore",
    "get",
    "help",
    "help-search",
    "ping",
    "prefix",
    "restart",
    "root",
    "set",
    "start",
    "stop",
    "test",
    "undeprecate",
    "whoami",
];

#[test]
fn command_reference_matches_pinned_usage() {
    let cases: BTreeMap<String, String> =
        serde_json::from_str(include_str!("fixtures/docs-commands.json")).unwrap();
    assert_eq!(cases.len(), 70);
    let tmp = tempfile::tempdir().unwrap();
    for (name, expected) in cases {
        let page = format!("npm-{name}");
        let help = |args: &[&str]| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
            command
                .current_dir(tmp.path())
                .env_clear()
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .arg("help")
                .args(args);
            let output = command.output().unwrap();
            assert!(output.status.success(), "{name}: {output:?}");
            assert!(output.stderr.is_empty(), "{name}: {output:?}");
            String::from_utf8(output.stdout)
                .unwrap()
                .replace("\r\n", "\n")
        };
        if matches!(name.as_str(), "npm" | "npx") {
            let usage = help(&["1", &name]);
            let actual = format!("{}\n\nNO PARAMS", usage.trim_end());
            assert_eq!(actual, expected.replace("\nnpm\n", "\nmod\n"), "{name}");
            continue;
        }
        let terminal = help(&["1", &page]);
        let markdown = help(&["7", &page]);
        if DEFAULT_TOPICS.contains(&name.as_str()) {
            assert_eq!(help(&[&name]), terminal, "{name}");
            assert_eq!(help(&["7", &name]), markdown, "{name}");
        }
        let usage = markdown
            .split("\n\n### ")
            .next()
            .unwrap()
            .split("\n\n#### ")
            .next()
            .unwrap()
            .trim_end();
        let keys = markdown
            .lines()
            .filter(|line| line.starts_with("#### "))
            .collect::<Vec<_>>()
            .join("\n");
        let keys = if keys.is_empty() { "NO PARAMS" } else { &keys };
        let actual = format!("{}\n\n{usage}\n\n{keys}", terminal.trim_end());
        let expected = expected
            .replace("\nnpm ", "\nmod ")
            .replace("\"npm ", "\"mod ")
            .replace("`npm ", "`mod ");
        assert_eq!(actual, expected, "{name}");
    }
}
