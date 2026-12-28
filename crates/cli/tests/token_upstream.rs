//! Public ID handling from npm/cli test/lib/commands/token.js.
//! All data and responses are synthetic and bound to a disposable loopback port.
#[path = "support/registry.rs"]
mod registry;
use serde_json::json;
use std::{net::TcpListener, path::Path, process::Command};

fn command(d: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(d)
        .env("HOME", d)
        .env("USERPROFILE", d)
        .env("PREFIX", d)
        .env("NO_PROXY", "*");
    cmd
}
fn invoke(cmd: &mut Command, ok: bool) -> String {
    let o = cmd.output().unwrap();
    assert_eq!(o.status.success(), ok, "{o:?}");
    for (data, is_error) in [(&o.stdout, false), (&o.stderr, true)] {
        let text = String::from_utf8_lossy(data);
        for s in ["npm_fixture", "private-data"] {
            assert!(!text.contains(s), "{text}");
        }
        if !ok || is_error {
            assert!(!text.contains("abcd1234abcd1234"));
            assert!(!text.contains("abcd1256"));
        }
    }
    String::from_utf8(if ok { o.stdout } else { o.stderr }).unwrap()
}
fn run(args: &[&str], ok: bool, deletes: usize) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/repo/", listener.local_addr().unwrap());
    let mut replies = vec![(
        "200 OK",
        json!({"objects":[
            {"key":"abcd1234abcd1234","name":"abcd001","token":"npm_fixture1"},
            {"key":"abcd1256","name":"abcd002","token":"npm_fixture2"}
        ]}),
    )];
    for _ in 0..deletes {
        replies.push(("200 OK", json!({"data":"private-data"})));
    }
    let server = registry::serve(listener, replies);
    let text = invoke(
        command(tmp.path()).arg("token").args(args).args([
            "--registry",
            &registry,
            "--fetch-retries=0",
        ]),
        ok,
    );
    let recorded = server.join().unwrap();
    let expected = [
        "GET /repo/-/npm/v1/tokens",
        "DELETE /repo/-/npm/v1/tokens/token/abcd1234abcd1234",
        "DELETE /repo/-/npm/v1/tokens/token/abcd1256",
    ];
    assert_eq!(
        recorded
            .iter()
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>(),
        &expected[..=deletes]
    );
    text
}

#[test]
fn completion() {
    let d = tempfile::tempdir().unwrap();
    let complete = |words: &[&str], ok| {
        invoke(
            command(d.path())
                .env("COMP_CWORD", (2 + words.len()).to_string())
                .args(["completion", "--", "mod", "token"])
                .args(words)
                .arg(""),
            ok,
        )
    };
    assert_eq!(complete(&[], true), "list\nrevoke\ncreate\n");
    for action in ["list", "revoke", "create"] {
        assert_eq!(complete(&[action], true), "");
    }
    assert!(complete(&["foobar"], false).contains("foobar not recognized"));
}
#[test]
fn usage() {
    let d = tempfile::tempdir().unwrap();
    let fail = |args: &[&str]| invoke(command(d.path()).arg("token").args(args), false);
    assert!(fail(&["foobar"]).contains("foobar is not a recognized subcommand"));
    let missing = fail(&["rm"]);
    assert!(missing.contains("EUSAGE") && missing.contains("`<tokenKey>` argument is required"));
    assert!(fail(&["rm", "abcd1234"]).contains("EREGISTRY"));
    assert!(fail(&["revoke", "npm_fixture"]).contains("Unknown token id"));
}
#[test]
fn revoke_by_id() {
    assert_eq!(run(&["rm", "abcd1234"], true, 1), "Removed 1 token\n");
    assert_eq!(
        run(&["rm", "abcd1234", "abcd1256"], true, 2),
        "Removed 2 tokens\n"
    );
    assert_eq!(
        run(&["remove", "abcd1234", "--json", "--dry-run"], true, 0),
        "[\"abcd123\"]\n"
    );
    assert_eq!(
        run(&["delete", "abcd1234", "--parseable", "--dry-run"], true, 0),
        "abcd123\n"
    );
    assert_eq!(
        run(&["revoke", "abcd1234", "--dry-run"], true, 0),
        "Would remove 1 token\n"
    );
}
#[test]
fn ambiguous() {
    assert!(run(&["rm", "abcd"], false, 0).contains("Token ID \"abcd\" was ambiguous"));
    assert!(run(&["rm", "abcd1234", "abcd"], false, 0).contains("was ambiguous"));
    assert!(run(&["rm", "abcd1234", "fffffff"], false, 0).contains("Unknown token id"));
    assert!(run(&["rm", "abcd1234", "abcd123"], false, 0).contains("duplicate token id"));
}
#[test]
fn invalid_cidr() {
    let d = tempfile::tempdir().unwrap();
    for (cidr, msg) in [
        (
            "::1/128",
            "CIDR whitelist can only contain IPv4 addresses, ::1/128 is IPv6",
        ),
        (
            "apple/cider",
            "CIDR whitelist contains invalid CIDR entry: apple/cider",
        ),
    ] {
        let out = invoke(
            command(d.path()).args([
                "token",
                "create",
                "--access=read-only",
                "--name=test",
                "--cidr",
                cidr,
            ]),
            false,
        );
        assert!(out.contains("EINVALIDCIDR") && out.contains(msg), "{out}");
    }
}

#[test]
fn revoke_json() {
    assert_eq!(
        run(&["rm", "abcd1234", "--json"], true, 1),
        "[\"abcd1234abcd1234\"]\n"
    );
}

#[test]
fn revoke_parseable() {
    assert_eq!(
        run(&["rm", "abcd1234", "--parseable"], true, 1),
        "abcd1234abcd1234\n"
    );
}

#[test]
fn unknown_token_does_not_echo_the_argument() {
    let d = tempfile::tempdir().unwrap();
    let error = invoke(command(d.path()).args(["token", "rm", "0xnotreal"]), false);
    assert!(error.contains("Unknown token id"));
    assert!(!error.contains("0xnotreal"));
}

#[test]
fn revoke_by_value_uses_only_the_record_key_on_the_wire() {
    assert_eq!(run(&["rm", "npm_fixture1"], true, 1), "Removed 1 token\n");
    assert!(run(&["rm", "npm_fixture1", "abcd123"], false, 0).contains("duplicate token id"));
    let error = run(&["rm", "0xnotreal"], false, 0);
    assert!(error.contains("Unknown token id"));
    assert!(!error.contains("0xnotreal"));
}

#[test]
fn missing_revoke_operands_and_unknown_subcommands_include_the_reference() {
    // npm/cli test/lib/commands/token.js:50,205. These errors precede
    // registry access and must not interpolate arbitrary user input.
    let dir = tempfile::tempdir().unwrap();
    for sub in ["rm", "remove", "revoke", "delete", "foobar", "not.public"] {
        let out = command(dir.path())
            .args(["token", sub, "--json", "--silent", "--logs-max=0"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stderr.is_empty());
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &value["error"];
        assert_eq!(error["code"], "EUSAGE");
        let summary = error["summary"].as_str().unwrap();
        let prefix = match sub {
            "foobar" => "foobar is not a recognized subcommand.",
            "not.public" => "[redacted] is not a recognized subcommand.",
            _ => "`<tokenKey>` argument is required.",
        };
        assert!(summary.starts_with(prefix));
        assert!(summary.contains("\n\nUsage:\nmod token list\nmod token revoke <id|token>"));
        assert!(!summary.contains("not.public"));
    }
}

#[test]
fn invalid_cidr_json_separates_the_code_and_protects_unrecognized_input() {
    // npm/cli test/lib/commands/token.js:449,464. Invalid ranges stop
    // before prompting for a password or contacting the registry.
    let dir = tempfile::tempdir().unwrap();
    for (entry, reason) in [
        (
            "::1/128",
            "CIDR whitelist can only contain IPv4 addresses, ::1/128 is IPv6",
        ),
        (
            "apple/cider",
            "CIDR whitelist contains invalid CIDR entry: apple/cider",
        ),
        (
            "not-a-range",
            "CIDR whitelist contains invalid CIDR entry: [redacted]",
        ),
    ] {
        let out = command(dir.path())
            .args(["token", "create", "--cidr", entry])
            .args(["--json", "--offline", "--logs-max=0"])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = json!({"code":"EINVALIDCIDR","summary":reason,"detail":""});
        assert_eq!(report["error"], error);
        let stderr = String::from_utf8(out.stderr).unwrap();
        let prefix = format!("mod error code EINVALIDCIDR\nmod error {reason}\n");
        assert!(stderr.starts_with(&prefix));
        assert!(!stderr.contains("not-a-range"));
    }
}
