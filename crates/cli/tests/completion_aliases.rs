//! Static shell completion parity with npm/cli lib/commands/completion.js.
//! Use the complete shell protocol and a project with no registry access.
use std::process::Command;

fn complete(args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let line = format!("mod {}", args.join(" "));
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("COMP_CWORD", args.len().to_string())
        .env("COMP_POINT", line.len().to_string())
        .env("COMP_LINE", line)
        .args(["completion", "--", "mod"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn aliases_and_abbreviations_after_global_options() {
    assert_eq!(
        complete(&["--offline", "stag", ""]),
        "publish\nlist\nview\napprove\nreject\ndownload\n"
    );
    assert_eq!(complete(&["--json", "ogr", ""]), "set\nrm\nls\n");
    assert_eq!(complete(&["--silent", "distTags", "r"]), "rm\n");
    assert_eq!(
        complete(&["-d", "verison", "pre"]),
        "premajor\npreminor\nprepatch\nprerelease\n"
    );
    assert_eq!(complete(&["--ws", "stag", "li"]), "list\n");
    assert_eq!(complete(&["-s", "trus", "git"]), "github\ngitlab\n");
    assert_eq!(complete(&["--workspace", "trust", "stage", "li"]), "list\n");
    assert_eq!(
        complete(&["-C", "here", "trust", "git"]),
        "github\ngitlab\n"
    );
    assert_eq!(complete(&["-c", "trust", "stage", "li"]), "list\n");
}

#[test]
fn custom_flags_after_shorthands_and_negations() {
    let registry = "http://127.0.0.1:1/";
    assert_eq!(
        complete(&["--reg", registry, "trust", "github", "--rep"]),
        "--repository\n--repo\n"
    );
    assert_eq!(
        complete(&["trust", "--registry", registry, "github", "--en"]),
        "--environment\n--env\n"
    );
    assert_eq!(
        complete(&["trus", "github", "--no-no-a"]),
        "--no-no-allow-publish\n--no-no-allow-stage-publish\n--no-no-allow-staged-publish\n"
    );
    assert_eq!(complete(&["--reg", registry, "stag"]), "stage\n");
    assert_eq!(complete(&["--offline", "stag"]), "");
    assert_eq!(complete(&["trust", "--json", "git"]), "");
    assert_eq!(complete(&["--reg", "stag"]), "");
    assert_eq!(complete(&["trust", "github", "--", "--rep"]), "");
    assert_eq!(complete(&["--ws", "install", "--go"]), "");
}
