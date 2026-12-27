//! Partial command matrix from npm/cli test/lib/docs.js. The independent
//! fixture comes from tap-snapshots/test/lib/docs.js.test.cjs at
//! 7acc37758c66bd6c7fb04d80e21b61c2e886a71a (Artistic-2.0).
use std::collections::BTreeMap;
use std::process::Command;

#[test]
fn command_reference_matches_pinned_usage() {
    let cases: BTreeMap<String, String> =
        serde_json::from_str(include_str!("fixtures/docs-commands.json")).unwrap();
    assert_eq!(cases.len(), 19);
    let tmp = tempfile::tempdir().unwrap();
    for (name, expected) in cases {
        let help = |markdown: bool| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
            command
                .current_dir(tmp.path())
                .env_clear()
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .arg("help");
            if markdown {
                command.arg("7");
            }
            let output = command.arg(&name).output().unwrap();
            assert!(output.status.success(), "{name}: {output:?}");
            assert!(output.stderr.is_empty(), "{name}: {output:?}");
            String::from_utf8(output.stdout)
                .unwrap()
                .replace("\r\n", "\n")
        };
        let terminal = help(false);
        let markdown = help(true);
        let usage = markdown.split("\n\n#### ").next().unwrap().trim_end();
        let keys = markdown
            .lines()
            .filter(|line| line.starts_with("#### "))
            .collect::<Vec<_>>()
            .join("\n");
        let keys = if keys.is_empty() { "NO PARAMS" } else { &keys };
        let actual = format!("{}\n\n{usage}\n\n{keys}", terminal.trim_end());
        let expected = expected
            .replace("\nnpm ", "\nmod ")
            .replace("\"npm help ", "\"mod help ")
            .replace("`npm ", "`mod ");
        assert_eq!(actual, expected, "{name}");
    }
}
