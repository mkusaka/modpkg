//! npm/cli test/lib/commands/run.js implicit scripts and listing.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn invoke(scripts: Value, args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({"name":"foo","version":"1.0.0","scripts":scripts});
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn restart_uses_stop_start_and_hooks() {
    let scripts = json!({"prerestart":"echo before","stop":"echo stop","start":"echo start","postrestart":"echo after"});
    assert_eq!(
        invoke(scripts.clone(), &["restart", "-s"]),
        "before\nstop\nstart\nafter\n"
    );
    assert_eq!(
        invoke(scripts, &["restart", "-s", "--ignore-scripts"]),
        "stop\nstart\n"
    );
    assert_eq!(
        invoke(json!({"start":"echo start"}), &["restart", "-s"]),
        "start\n"
    );
    assert_eq!(
        invoke(
            json!({"restart":"echo restart","start":"echo start"}),
            &["restart", "-s"]
        ),
        "restart\n"
    );
}

#[test]
fn list_and_parse() {
    let scripts = json!({"build":"echo build","test":"echo test","bad":false});
    assert_eq!(
        invoke(scripts.clone(), &["run"]),
        "Lifecycle scripts included in foo@1.0.0:\n  test\n    echo test\navailable via `mod run`:\n  build\n    echo build\n"
    );
    assert_eq!(
        invoke(scripts.clone(), &["run", "--parseable"]),
        "build:echo build\ntest:echo test\n"
    );
    let data: Value = serde_json::from_str(&invoke(scripts, &["run", "--json"])).unwrap();
    assert_eq!(data, json!({"build":"echo build","test":"echo test"}));
    assert_eq!(
        invoke(json!({"test":"echo test"}), &["run", "--silent"]),
        ""
    );
}

#[test]
fn explicit_env_wins() {
    assert_eq!(
        invoke(json!({"env":"echo custom"}), &["run", "env", "-s"]),
        "custom\n"
    );
}

#[cfg(unix)]
#[test]
fn script_shell_and_environment() {
    assert_eq!(
        invoke(
            json!({"a":"echo $npm_command $npm_lifecycle_event $npm_package_name"}),
            &["run", "a", "-s", "--script-shell=/bin/sh"]
        ),
        "run a foo\n"
    );
}

#[test]
fn missing_script_suggestions() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"project","scripts":{"hello":"echo hi"},"bin":{"goodnight":"moon"}}"#,
    )
    .unwrap();
    for (name, hint) in [
        ("helloo", "mod run hello"),
        ("goodneght", "mod exec goodnight"),
        ("stat", "mod start"),
        ("goodbye", ""),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["run", name])
            .output()
            .unwrap();
        assert!(!out.status.success());
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            message.contains(&format!("Missing script: \"{name}\"")),
            "{message}"
        );
        assert_eq!(
            message.contains("Did you mean"),
            !hint.is_empty(),
            "{message}"
        );
        assert!(message.contains(hint), "{message}");
    }
}

#[test]
fn aliases_and_node_gyp_config() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node print.cjs"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("print.cjs"),"console.log(process.env.npm_config_node_gyp, process.env.npm_config_npm_version, process.env.npm_command)").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["--node-gyp", "custom.js", "-s", "tst"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "custom.js 12.2.3 test"
    );
}
