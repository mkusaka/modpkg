//! Local terminal help scenarios from npm/cli test/lib/commands/help.js.
use std::process::Command;

fn invoke(args: &[&str], ok: bool) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn list_commands() {
    let out = invoke(&["--help"], true);
    assert!(out.contains("mod install"));
    assert!(out.contains("mod ci"));
    assert!(out.contains("Compatibility is partial"));
    assert_eq!(invoke(&["help"], true), out);
}
#[test]
fn single_topic_and_alias() {
    let out = invoke(&["help", "run"], true);
    assert!(out.contains("--workspace"));
    assert_eq!(invoke(&["help", "run-script"], true), out);
    assert_eq!(invoke(&["run", "--help"], true), out);
    assert!(invoke(&["help", "exec"], true).contains("No automatic package downloads"));
    assert_eq!(
        invoke(&["help", "unknown"], true).trim(),
        "No matches in help for: unknown"
    );
}

#[test]
fn search_multiple_terms_long_output_and_misses() {
    let text = invoke(&["help-search", "DEPENdencies", "offline"], true);
    assert!(text.starts_with("Top hits for \"DEPENdencies\" \"offline\""));
    let first = text.lines().nth(2).unwrap();
    assert!(first.contains("DEPENdencies:") && first.contains("offline:"));
    assert!(text.lines().filter(|s| s.starts_with("mod help ")).count() <= 10);
    let text = invoke(&["help-search", "--long", "--sbom-format"], true);
    assert!(text.contains("mod help sbom"));
    assert!(text.contains("software bill of materials"));
    assert_eq!(
        invoke(&["help-search", "zzz_not_found"], true).trim(),
        "No matches in help for: zzz_not_found"
    );
    invoke(&["help-search"], false);
}

#[test]
fn startup_shortcuts_preserve_aliases_and_exact_output() {
    let help = invoke(&[], false);
    for flag in ["-h", "--help", "help"] {
        assert_eq!(invoke(&[flag], true), help);
    }
    assert!(!help.lines().any(|line| line.ends_with(' ')));
    let version = format!("{}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["-v", "--version"] {
        assert_eq!(invoke(&[flag], true), version);
    }
    assert_eq!(
        invoke(&["help", "installTest"], true),
        invoke(&["help", "install-test"], true)
    );
    assert_eq!(
        invoke(&["i", "--help"], true),
        invoke(&["install", "--help"], true)
    );
}
#[test]
fn multiple_args_use_help_search() {
    assert_eq!(
        invoke(&["help", "run", "script"], true),
        invoke(&["help-search", "run", "script"], true)
    );
}
#[test]
fn missing_topic_uses_help_search() {
    assert_eq!(
        invoke(&["help", "asdfasdf"], true).trim(),
        "No matches in help for: asdfasdf"
    );
}
#[test]
fn sections_and_wildcards() {
    assert_eq!(
        invoke(&["help", "1", "un*"], true),
        invoke(&["help", "undeprecate"], true)
    );
    assert_eq!(
        invoke(&["help", "1", "i"], true),
        invoke(&["help", "install"], true)
    );
}

#[test]
fn help_completion_takes_one_topic() {
    for (index, line, words) in [
        ("2", "mod help ", vec!["mod", "help", ""]),
        ("3", "mod help whoami ", vec!["mod", "help", "whoami", ""]),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .env("COMP_CWORD", index)
            .env("COMP_LINE", line)
            .env("COMP_POINT", line.len().to_string())
            .args(["completion", "--"])
            .args(words)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        if index == "2" {
            assert_eq!(text.lines().next(), Some("help"));
            assert!(text.lines().any(|line| line == "whoami"));
            assert_eq!(text.lines().filter(|line| *line == "install").count(), 1);
        } else {
            assert!(text.is_empty())
        }
    }
}

#[test]
fn usage_modes() {
    let short = invoke(&["help", "--viewer=man", "--no-long"], true);
    assert!(short.contains("access,") && short.contains("approve-scripts,"));
    assert!(!short.contains("(in a browser)"));
    let browser = invoke(&["help", "--viewer", "browser"], true);
    assert!(browser.contains("mod help <command> (in a browser)"));
    let long = invoke(&["-l"], true);
    assert!(long.contains("Install project dependencies or add packages."));
    assert_eq!(long, invoke(&["--long"], true));
    assert_eq!(long, invoke(&["help", "--long"], true));
}

#[test]
fn usage_shorthands_select_the_command_reference() {
    let expected = invoke(&["ls", "--usage"], true);
    assert!(expected.contains("List installed packages"));
    for flag in ["-h", "-H", "-?"] {
        assert_eq!(invoke(&["ls", flag], true), expected);
        assert_eq!(invoke(&[flag, "list"], true), expected);
    }
    let native = invoke(&["help", "ls"], true);
    assert_eq!(invoke(&["ls", "--help=true"], true), native);
    for command in ["trust", "stage"] {
        let usage = invoke(&[command, "list", "--usage"], true);
        assert_eq!(invoke(&["-H", command, "list"], true), usage);
        assert_eq!(invoke(&[command, "list", "-?"], true), usage);
    }
}

#[test]
fn leading_option_values_do_not_hide_the_command_reference() {
    for (command, args) in [
        ("ls", &["--usage", "true", "list"][..]),
        ("ls", &["--json", "false", "--usage", "list"]),
        ("ls", &["--viewer", "man", "--usage", "list"]),
        ("install", &["--install-strategy", "nested", "--usage", "i"]),
        ("ci", &["--viewer", "man", "install-cl", "-H"]),
        ("run", &["-?", "true", "rum", "--", "--no-usage"]),
    ] {
        let expected = invoke(&[command, "--usage"], true);
        assert_eq!(invoke(args, true), expected, "{args:?}");
    }
}
