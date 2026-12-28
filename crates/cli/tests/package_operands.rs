//! The first option terminator preserves literal package and field operands.
#[path = "support/registry.rs"]
mod registry;
use serde_json::json;
use std::{fs, net::TcpListener, process::Command};

fn invoke(mut cmd: Command, args: &[&str]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let view = args[0] == "info";
    let replies = if view {
        vec![(
            "200 OK",
            json!({
                "name":"demo", "dist-tags":{"latest":"1.0.0"},
                "versions":{"1.0.0":{"name":"demo","version":"1.0.0","--custom-field":"literal"}}
            }),
        )]
    } else {
        vec![]
    };
    let server = registry::serve(listener, replies);
    fs::write(
        root.join(".npmrc"),
        format!("registry=http://{address}/\nfetch-retries=0\nfetch-timeout=3000\nbrowser=false\n"),
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0"}"#,
    )
    .unwrap();
    let demo = root.join("node_modules/demo");
    fs::create_dir_all(&demo).unwrap();
    fs::write(
        demo.join("package.json"),
        json!({
            "name":"demo", "version":"1.0.0",
            "homepage":"https://example.invalid/docs",
            "funding":{"type":"individual","url":"https://example.invalid/support"}
        })
        .to_string(),
    )
    .unwrap();
    cmd.current_dir(root).env_clear();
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
            cmd.env(key, value);
        }
    }
    let result = cmd
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_globalconfig", root.join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
    let requests = server.join().unwrap();
    if view {
        assert!(requests[0].0 == "GET /demo", "{requests:?}");
    }
    String::from_utf8(result.stdout).unwrap()
}

fn compare(args: &[&str]) -> String {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args), "{args:?}");
    }
    actual
}

#[test]
fn info_can_read_a_field_starting_with_dashes() {
    assert_eq!(
        compare(&["info", "demo", "--", "--custom-field"]),
        "literal\n"
    );
}

#[test]
fn docs_and_fund_receive_literal_package_specs() {
    for (command, spec, path) in [
        ("docs", "./node_modules/demo", "docs"),
        ("fund", "demo", "support"),
    ] {
        let output = compare(&[
            command,
            "--offline",
            "--browser=false",
            "--json",
            "--",
            spec,
        ]);
        let record: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(record["url"], format!("https://example.invalid/{path}"));
    }
}

#[test]
fn outdated_does_not_consume_a_literal_omit_as_an_option() {
    let output = compare(&["outdated", "--offline", "--json", "--", "--omit"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&output).unwrap(),
        json!({})
    );
}
