//! npm/cli test/bin/npx-cli.js (ISC), excluding Node's executable paths.
use modpkg_cli::npx::{Invocation, normalize};

fn rewrite(input: &[&str]) -> Invocation {
    let args: Vec<_> = input.iter().map(|s| s.to_string()).collect();
    normalize(&args)
}

#[test]
fn positional() {
    assert_eq!(rewrite(&["foo"]).argv, ["exec", "--", "foo"]);
}

#[test]
fn separator() {
    assert_eq!(rewrite(&["--", "foo"]).argv, ["exec", "--", "foo"]);
}

#[test]
fn option_value() {
    let result = rewrite(&["-x", "y", "foo", "-z"]);
    assert_eq!(result.argv, ["exec", "-x", "y", "--", "foo", "-z"]);
}

#[test]
fn no_install() {
    let result = rewrite(&["--x=y", "--no-install", "foo", "-z"]);
    let expected = ["exec", "--x=y", "--yes=false", "--", "foo", "-z"];
    assert_eq!(result.argv, expected);
}

#[test]
fn renamed_options() {
    let result = rewrite(&["-y", "--shell=bash", "-p", "foo", "-c", "asdf"]);
    assert_eq!(
        result.argv,
        [
            "exec",
            "--yes",
            "--script-shell=bash",
            "--package",
            "foo",
            "--call",
            "asdf"
        ]
    );
    assert!(result.warnings.is_empty());
}

#[test]
fn removed_options() {
    let result = rewrite(&[
        "--npm",
        "/some/npm/bin",
        "--node-arg=--harmony",
        "-n",
        "--require=foobar",
        "--reg=http://localhost:12345/",
        "-p",
        "foo",
        "--always-spawn",
        "--shell-auto-fallback",
        "--ignore-existing",
        "-q",
        "foobar",
    ]);
    assert_eq!(
        result.argv,
        [
            "exec",
            "--registry",
            "http://localhost:12345/",
            "--package",
            "foo",
            "--loglevel",
            "warn",
            "--",
            "foobar"
        ]
    );
    assert_eq!(
        result.warnings,
        [
            "npx: the --npm argument has been removed.",
            "npx: the --node-arg argument has been removed.",
            "npx: the --n argument has been removed.",
            "npx: the --always-spawn argument has been removed.",
            "npx: the --shell-auto-fallback argument has been removed.",
            "npx: the --ignore-existing argument has been removed.",
            "See `npm help exec` for more information"
        ]
    );
}

#[test]
fn child_flags_never_enable_install() {
    for args in [
        &["--offline", "task", "--yes", "--npm", "other"][..],
        &["--offline", "--", "task", "--yes", "--npm", "other"],
    ] {
        let result = rewrite(args);
        let expected = ["exec", "--offline", "--", "task", "--yes", "--npm", "other"];
        assert_eq!(result.argv, expected);
        assert!(result.warnings.is_empty());
    }
}

#[test]
fn npx_boundaries_match_the_pinned_adapter() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/npx-boundaries.json")).unwrap();
    for case in cases {
        let args: Vec<String> = serde_json::from_value(case["input"].clone()).unwrap();
        let result = normalize(&args);
        assert_eq!(serde_json::json!(result.argv), case["argv"], "{args:?}");
        assert_eq!(
            serde_json::json!(result.warnings),
            case["warnings"],
            "{args:?}"
        );
    }
}
