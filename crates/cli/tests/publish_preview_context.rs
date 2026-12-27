//! Offline portions of npm/cli test/lib/commands/publish.js:28,63 and
//! stage/index.js:243. No credentials or registry writes are required.
use serde_json::json;
use std::{fs, io::ErrorKind, net::TcpListener, path::Path, process::Command};

const EVENTS: [&str; 6] = [
    "prepublishOnly",
    "prepack",
    "prepare",
    "postpack",
    "publish",
    "postpublish",
];

fn preview(dir: &Path, command: &str, flags: &[&str]) -> (String, String) {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let key_name = key.to_string_lossy().to_ascii_lowercase();
        if key_name.starts_with("npm_") {
            cli.env_remove(key);
        }
    }
    if command == "stage" {
        cli.arg("stage");
    }
    let out = cli
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("npm_command", "outer")
        .args(["publish", "--dry-run", "--offline"])
        .arg("--foreground-scripts=false")
        .args(flags)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!dir.join("npmcli-test-package-1.0.0.tgz").exists());
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn preview_uses_final_config_and_forwards_command_through_pack() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let registry = format!("http://{}/", listener.local_addr().unwrap());
    for command in ["publish", "stage"] {
        for change in ["initial", "prepare", "postpack"] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            let mut pkg = json!({
                "name":"@npmcli/test-package",
                "version":"1.0.0",
                "scripts":{"prepublish":"node probe.cjs"}
            });
            for event in EVENTS {
                pkg["scripts"][event] = "node probe.cjs".into();
            }
            let config = json!({"registry":registry,"tag":"next","other":"hidden-value"});
            if change == "initial" {
                pkg["publishConfig"] = config.clone();
            }
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            fs::write(
                dir.join("settings.json"),
                json!({"event":change,"config":config}).to_string(),
            )
            .unwrap();
            fs::write(
                dir.join("probe.cjs"),
                r#"const fs = require('node:fs')
const { npm_command, npm_lifecycle_event: event, npm_config_dry_run } = process.env
fs.appendFileSync('hooks', [npm_command, event, npm_config_dry_run].join(':') + '\n')
const settings = require('./settings.json')
if (settings.event === event) {
  const pkg = require('./package.json')
  pkg.publishConfig = settings.config
  fs.writeFileSync('package.json', JSON.stringify(pkg))
}"#,
            )
            .unwrap();
            let (out, log) = preview(dir, command, &[]);
            let (verb, suffix) = if command == "stage" {
                ("Staging", " (staged)")
            } else {
                ("Publishing", "")
            };
            assert_eq!(out.trim(), format!("+ @npmcli/test-package@1.0.0{suffix}"));
            let target = format!("{verb} to {registry} with tag next");
            assert!(log.contains(&target), "{log}");
            let warning = r#"Unknown publishConfig config "other""#;
            assert_eq!(log.matches(warning).count(), 1);
            assert!(!log.contains("hidden-value"));
            let lines = EVENTS.map(|event| format!("{command}:{event}:true\n"));
            let hooks = fs::read_to_string(dir.join("hooks")).unwrap();
            assert_eq!(hooks, lines.concat());
        }
    }
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[cfg(unix)]
#[test]
fn explicit_shell_reaches_nested_pack_hooks() {
    for command in ["stage", "publish"] {
        let dir = tempfile::tempdir().unwrap();
        let mut pkg = json!({"name":"probe","version":"1.0.0","scripts":{}});
        for event in ["prepack", "prepare", "postpack"] {
            pkg["scripts"][event] =
                r#"test -n "$BASH_VERSION" && echo "$npm_lifecycle_event" >> shell"#.into();
        }
        fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
        preview(dir.path(), command, &["--script-shell=/bin/bash"]);
        assert_eq!(
            fs::read_to_string(dir.path().join("shell")).unwrap(),
            "prepack\nprepare\npostpack\n"
        );
    }
}
