//! npm flatOptions.color is true for --color=always or for a color-enabled TTY.
#[path = "support/registry.rs"]
mod registry;
use serde_json::json;
use std::{fs, net::TcpListener, process::Command};

fn output(mut cmd: Command, args: &[&str], color: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("app");
    fs::create_dir(&dir).unwrap();
    let root = dir.as_path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"demo":"^1.0.0"}}"#,
    )
    .unwrap();
    let demo = root.join("node_modules/demo");
    fs::create_dir_all(&demo).unwrap();
    fs::write(
        demo.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","funding":"https://example.invalid/donate"}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let replies = if args[0] == "fund" {
        vec![]
    } else {
        vec![(
            "200 OK",
            json!({
                "name":"demo", "dist-tags":{"latest":"1.1.0"},
                "versions":{"1.1.0":{
                    "name":"demo","version":"1.1.0","engines":{"node":">=20"},
                    "dist":{"tarball":"https://example.invalid/demo.tgz","shasum":"1234"}
                }}
            }),
        )]
    };
    let server = registry::serve(listener, replies);
    fs::write(
        root.join(".npmrc"),
        format!("registry=http://{address}/\nfetch-retries=0\nfetch-timeout=3000\nunicode=false\n"),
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
    let out = cmd
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_globalconfig", root.join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .args(args)
        .arg(color)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(i32::from(args[0] == "outdated")),
        "{args:?} {out:?}"
    );
    for (request, _) in server.join().unwrap() {
        assert!(request == "GET /demo", "{request}");
    }
    String::from_utf8(out.stdout).unwrap()
}

fn compare(args: &[&str], needle: &str) {
    for (flag, enabled) in [("--color=true", false), ("--color=always", true)] {
        let actual = output(Command::new(env!("CARGO_BIN_EXE_mod")), args, flag);
        assert!(actual.contains(needle), "{args:?} {actual:?}");
        assert_eq!(actual.contains("\x1b["), enabled, "{args:?} {actual:?}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, output(npm, args, flag), "{args:?} {flag}");
        }
    }
}

#[test]
fn view_object_colors_require_a_tty_or_always() {
    compare(&["view", "demo", "engines"], ">=20");
}

#[test]
fn outdated_table_colors_require_a_tty_or_always() {
    compare(&["outdated"], "1.1.0");
}

#[test]
fn fund_tree_colors_require_a_tty_or_always() {
    compare(&["fund"], "https://example.invalid/donate");
}
