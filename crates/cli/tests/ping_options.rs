//! npm/cli lib/commands/ping.js reads JSON settings and ignores operands.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn check(mut command: Command, args: &[&str], configured: bool, expected: bool) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("app");
    let nested = root.join("src");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), format!("json={configured}\n")).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mirror/", listener.local_addr().unwrap());
    let server = registry::serve(listener, vec![("200 OK", json!({"ok":true}))]);
    command.current_dir(nested).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let output = command
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_registry", &url)
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    assert_eq!(server.join().unwrap()[0].0, "GET /mirror/-/ping");
    let stderr = String::from_utf8(output.stderr).unwrap();
    if args.contains(&"--silent") {
        assert!(stderr.is_empty(), "{stderr}");
    } else if args.contains(&"--color=always") || args.contains(&"always") {
        assert!(
            stderr.contains(&format!(
                "\x1b[96mnotice\x1b[39m \x1b[94mPING\x1b[39m {url}"
            )),
            "{stderr}"
        );
        assert!(
            stderr.contains("\x1b[96mnotice\x1b[39m \x1b[94mPONG\x1b[39m "),
            "{stderr}"
        );
    } else {
        assert!(stderr.contains(&format!("notice PING {url}")), "{stderr}");
        assert!(stderr.contains("notice PONG "), "{stderr}");
    }
    if expected {
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        let elapsed = data["time"].as_u64().unwrap();
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!(
                "{}\n",
                serde_json::to_string_pretty(
                    &json!({"registry":url,"time":elapsed,"details":{"ok":true}})
                )
                .unwrap()
            )
        );
    } else {
        assert!(output.stdout.is_empty(), "{args:?}: {:?}", output.stdout);
        assert!(stderr.contains("notice PONG   \"ok\": true"), "{stderr}");
    }
}

fn compare(args: &[&str], configured: bool, expected: bool) {
    check(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        args,
        configured,
        expected,
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        check(npm, args, configured, expected);
    }
}

#[test]
fn ping_inherits_json_and_honors_explicit_cli_switches() {
    compare(&["ping"], true, true);
    compare(&["ping", "--json=false"], true, false);
    compare(&["--json=true", "ping"], false, true);
    compare(&["ping", "--json", "--no-json"], true, false);
}

#[test]
fn ping_ignores_json_and_registry_operands_after_the_separator() {
    compare(
        &["ping", "--", "--json", "--registry=http://127.0.0.1:1/"],
        false,
        false,
    );
}

#[test]
fn ping_notices_honor_forced_color_and_silent_mode() {
    compare(&["ping", "--color=always"], true, true);
    compare(
        &["--color", "always", "ping", "--offline", "--no-offline"],
        true,
        true,
    );
    compare(&["ping", "--silent"], true, true);
}
