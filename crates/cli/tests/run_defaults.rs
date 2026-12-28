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
        r#"{"name":"project","scripts":{"hello":"echo hi","tab\tbuild":"x"},
            "bin":{"goodnight":"moon"}}"#,
    )
    .unwrap();
    for (name, hint) in [
        // npm/cli 7acc3775 test/lib/commands/run.js and utils/did-you-mean.js.
        ("helloo", "mod run hello"),
        ("helo", "mod run hello"),
        ("tab-build", "mod run tab\tbuild"),
        ("notevenclose", ""),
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
    fs::write(
        dir.path().join("print.cjs"),
        r#"
const path = require('node:path')
const fs = require('node:fs')
const assert = require('node:assert/strict')
const gyp = process.env.npm_config_node_gyp
assert.ok(path.isAbsolute(gyp))
assert.equal(fs.realpathSync(path.dirname(gyp)), fs.realpathSync('.'))
console.log(path.basename(gyp), process.env.npm_config_npm_version, process.env.npm_command)
"#,
    )
    .unwrap();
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

#[test]
fn isolated_env_hooks_respect_ignore_scripts_and_silent() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = json!({"name":"x","version":"1.2.3","scripts":{"preenv":"echo before the env","postenv":"echo after the env"}});
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    for args in [
        vec!["run", "env"],
        vec!["run", "env", "--silent"],
        vec!["run", "env", "--ignore-scripts"],
    ] {
        // The built-in env script prints its environment. Supply only the
        // platform variables needed to launch the shell.
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(dir.path()).args(&args).env_clear();
        for key in ["PATH", "SystemRoot", "COMSPEC", "PATHEXT", "TMP", "TEMP"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let lines = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        let event = lines.find("npm_lifecycle_event=env").unwrap();
        assert!(lines.contains("npm_package_version=1.2.3"));
        assert!(lines.contains("npm_package_name=x"));
        let before = lines.find("before the env");
        let after = lines.rfind("after the env");
        if args.contains(&"--ignore-scripts") {
            assert!(before.is_none() && after.is_none());
        } else {
            assert!(before.unwrap() < event && event < after.unwrap());
        }
        assert!(!lines.contains("> x@1.2.3 env"));
        let notices = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            notices.contains("mod notice run x@1.2.3 env"),
            !args.contains(&"--silent")
        );
    }
}

#[test]
fn list_empty_lifecycle_or_custom_only() {
    assert_eq!(invoke(Value::Null, &["run"]), "");
    assert_eq!(
        invoke(
            json!({"preversion":"echo doing the version dance"}),
            &["run"]
        ),
        "Lifecycle scripts included in foo@1.0.0:\n  preversion\n    echo doing the version dance\n"
    );
    assert_eq!(
        invoke(json!({"glorp":"echo doing the glerp glop"}), &["run"]),
        "Scripts available in foo@1.0.0 via `mod run`:\n  glorp\n    echo doing the glerp glop\n"
    );
}

#[test]
fn if_present_does_not_execute_missing_scripts() {
    assert_eq!(
        invoke(
            json!({"hello":"world"}),
            &["run", "goodbye", "--if-present"]
        ),
        ""
    );
}
