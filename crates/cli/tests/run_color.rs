//! Color option handling in npm/cli run.js, lib/npm.js and config definitions.
//! CI supplies the pinned npm CLI only for a differential second pass.
use serde_json::json;
use std::{env, fs, path::Path, process::Command};

fn streams(dir: &Path, oracle: Option<&Path>, args: &[&str]) -> (String, String) {
    streams_with_status(dir, oracle, args, 0)
}

fn streams_with_status(
    dir: &Path,
    oracle: Option<&Path>,
    args: &[&str],
    status: i32,
) -> (String, String) {
    let mut cmd = if let Some(path) = oracle {
        let mut cmd = Command::new("node");
        cmd.arg(path);
        cmd
    } else {
        Command::new(env!("CARGO_BIN_EXE_mod"))
    };
    // Make the command-line diagnostics independent of the host npm configuration.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_cache", dir.join("cache"))
        .env("npm_config_offline", "true")
        .env("npm_config_update_notifier", "false")
        .env_remove("FORCE_COLOR")
        .env_remove("NO_COLOR")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(status),
        "{args:?} {oracle:?} {out:?}"
    );
    let normalize = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    (normalize(out.stdout), normalize(out.stderr))
}

fn output(dir: &Path, oracle: Option<&Path>, args: &[&str]) -> String {
    let (stdout, stderr) = streams(dir, oracle, args);
    assert!(stderr.is_empty(), "{args:?} {oracle:?} {stderr:?}");
    stdout
}

fn pinned_oracle(root: &Path) -> Option<std::path::PathBuf> {
    let oracle = env::var_os("MODPKG_NPM_ORACLE").map(std::path::PathBuf::from);
    if let Some(path) = oracle.as_deref() {
        assert!(path.is_absolute());
        assert_eq!(output(root, Some(path), &["--version"]).trim(), "12.2.3");
    }
    oracle
}

#[test]
fn color_values_do_not_become_workspace_scripts_or_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let oracle = pinned_oracle(root);
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    for name in ["a", "b", "c"] {
        let dir = root.join("packages").join(name);
        fs::create_dir_all(&dir).unwrap();
        let mut pkg = json!({"name": name, "version":"1.0.0"});
        if name != "b" {
            for event in ["preverify", "verify", "postverify"] {
                pkg["scripts"][event] = json!("node probe.cjs");
            }
            fs::write(
                dir.join("probe.cjs"),
                r#"const e = process.env
console.log(JSON.stringify([e.npm_package_name,e.npm_lifecycle_event,e.COLOR,...process.argv.slice(2)]))
"#,
            )
            .unwrap();
        }
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    for (command, color) in [
        (&["--color", "always", "run"][..], "1"),
        (&["run", "--color", "false"], "0"),
        (&["run", "--color=true"], "0"),
        (&["run", "--color"], "0"),
    ] {
        let mut args = command.to_vec();
        args.extend([
            "--silent",
            "--workspaces",
            "--if-present",
            "verify",
            "--",
            "--color",
            "always",
        ]);
        let mut expected = String::new();
        for member in ["a", "c"] {
            for event in ["preverify", "verify", "postverify"] {
                let row = if event == "verify" {
                    json!([member, event, color, "--color", "always"])
                } else {
                    json!([member, event, color])
                };
                expected.push_str(&format!("{row}\n"));
            }
        }
        let actual = output(root, None, &args);
        assert_eq!(actual, expected, "{args:?}");
        if let Some(path) = oracle.as_deref() {
            assert_eq!(actual, output(root, Some(path), &args), "{args:?}");
        }
    }
}

#[test]
fn script_listing_uses_tty_detection_unless_color_is_forced() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"build":"echo build"}}"#,
    )
    .unwrap();
    let plain = output(root, None, &["run", "--no-color"]);
    assert!(!plain.contains('\x1b'));
    assert_eq!(output(root, None, &["rum", "--color", "true"]), plain);
    assert_eq!(output(root, None, &["--color", "false", "run"]), plain);
    let forced = output(root, None, &["run", "--color=always"]);
    assert!(forced.contains('\x1b'));
    assert_eq!(output(root, None, &["run", "--color", "always"]), forced);
}

#[test]
fn lifecycle_notices_are_deduplicated_on_stderr_with_independent_color() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let oracle = pinned_oracle(root);
    fs::write(
        root.join("package.json"),
        json!({"name":"app","version":"1.0.0","scripts":{
            "prebuild":"node probe.cjs",
            "build":"node probe.cjs",
            "postbuild":"node probe.cjs"
        }})
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        "console.log(process.env.npm_lifecycle_event)",
    )
    .unwrap();
    for (color, level) in [
        ("true", "notice"),
        ("always", "notice"),
        ("always", "warn"),
        ("false", "error"),
    ] {
        let args = [
            "run",
            "build",
            "--color",
            color,
            "--loglevel",
            level,
            "--",
            "a b",
        ];
        let (stdout, stderr) = streams(root, None, &args);
        assert_eq!(stdout, "prebuild\nbuild\npostbuild\n");
        let prefix = if color == "always" {
            "\x1b[1mmod\x1b[22m \x1b[96mnotice\x1b[39m \x1b[94mrun\x1b[39m"
        } else {
            "mod notice run"
        };
        let mut expected = String::new();
        if level == "notice" {
            for message in [
                "app@1.0.0 prebuild",
                "node probe.cjs",
                "app@1.0.0 build",
                "node probe.cjs a b",
                "app@1.0.0 postbuild",
            ] {
                expected.push_str(&format!("{prefix} {message}\n"));
            }
        }
        assert_eq!(stderr, expected, "{args:?}");
        if let Some(path) = oracle.as_deref() {
            let (out, err) = streams(root, Some(path), &args);
            assert_eq!(out, stdout, "{args:?}");
            assert_eq!(err, stderr.replace("mod", "npm"), "{args:?}");
        }
    }
}

// npm/run-script v11.0.0 lib/run-script-pkg.js and npm/cli lib/utils/format.js.
#[test]
fn run_notices_escape_controls_without_changing_the_lifecycle_event() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let oracle = pinned_oracle(root);
    let event = "check\tbell\x07\x1b[2J\x7f\u{85}";
    fs::write(
        root.join("package.json"),
        json!({"name":"app","version":"1.0.0","scripts":{(event):"node probe.cjs"}}).to_string(),
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        "console.log(JSON.stringify(process.env.npm_lifecycle_event))",
    )
    .unwrap();
    let args = ["run", event, "--no-color"];
    let (stdout, stderr) = streams(root, None, &args);
    assert_eq!(stdout, format!("{}\n", json!(event)));
    assert_eq!(
        stderr,
        concat!(
            "mod notice run app@1.0.0 check\tbell^G^[[2J^?^E\n",
            "mod notice run node probe.cjs\n"
        )
    );
    if let Some(path) = oracle.as_deref() {
        let (out, err) = streams(root, Some(path), &args);
        assert_eq!(out, stdout);
        assert_eq!(err, stderr.replace("mod", "npm"));
    }
}

#[test]
fn verbose_notices_repeat_hooks_and_keep_credentials_out_of_the_log() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        json!({"name":"app","scripts":{
            "prebuild":"node empty.cjs",
            "build":"node empty.cjs",
            "postbuild":"node empty.cjs"
        }})
        .to_string(),
    )
    .unwrap();
    fs::write(root.join("empty.cjs"), "").unwrap();
    let (stdout, stderr) = streams(
        root,
        None,
        &[
            "run",
            "build",
            "--no-color",
            "--loglevel=verbose",
            "--",
            "https://fixture:fictional@example.invalid/path",
        ],
    );
    assert!(stdout.is_empty());
    assert_eq!(stderr.matches("mod notice run node empty.cjs").count(), 3);
    assert!(stderr.contains("https://fixture:***@example.invalid/path"));
    assert!(!stderr.contains("fictional"));
}

#[test]
fn failed_workspace_reports_the_actual_hook_and_runs_subsequent_members() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let oracle = pinned_oracle(root);
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    for name in ["a", "b"] {
        let dir = root.join("packages").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("fail.cjs"), "process.exit(17)").unwrap();
        fs::write(
            dir.join("pass.cjs"),
            "console.log(process.env.npm_package_name)",
        )
        .unwrap();
        let mut pkg = json!({
            "name":name,"version":"1.0.0","scripts":{"build":"node pass.cjs"}
        });
        if name == "a" {
            pkg["scripts"]["prebuild"] = json!("node fail.cjs");
        }
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    for color in ["false", "always"] {
        let args = [
            "run",
            "build",
            "--workspaces",
            "--color",
            color,
            "--loglevel=error",
            "--",
            "main argument",
        ];
        let (stdout, stderr) = streams_with_status(root, None, &args, 17);
        assert_eq!(stdout, "b\n");
        assert_eq!(stderr.contains('\x1b'), color == "always");
        let status = if color == "always" {
            "\x1b[94mcode\x1b[39m \x1b[33m17\x1b[39m\n"
        } else {
            "mod error code 17\n"
        };
        assert!(stderr.contains(status), "{stderr}");
        assert!(!stderr.contains("main argument"));
        assert!(stderr.ends_with(" node fail.cjs\n\n"), "{stderr}");
        if let Some(path) = oracle.as_deref() {
            let (out, err) = streams_with_status(root, Some(path), &args, 17);
            assert_eq!(stdout, out);
            let expected = if color == "always" {
                err.replace("\x1b[1mnpm\x1b[22m", "\x1b[1mmod\x1b[22m")
            } else {
                err.replace("npm error ", "mod error ")
            };
            assert_eq!(stderr, expected, "{args:?}");
        }
    }
}

#[test]
fn failed_command_escapes_forwarded_arguments_and_redacts_credentials() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["member"]}"#,
    )
    .unwrap();
    let dir = root.join("member");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"build":"node fail.cjs"}}"#,
    )
    .unwrap();
    fs::write(dir.join("fail.cjs"), "process.exit(17)").unwrap();
    let (_, stderr) = streams_with_status(
        root,
        None,
        &[
            "run",
            "build",
            "-w",
            "app",
            "--no-color",
            "--loglevel=error",
            "--",
            "a b",
            "",
            "https://fixture:fictional@example.invalid/path",
        ],
        17,
    );
    assert!(!stderr.contains("fictional"));
    let suffix = if cfg!(windows) {
        "/d /s /c node fail.cjs ^\"a^ b^\" \"\""
    } else {
        "-c node fail.cjs 'a b' ''"
    };
    assert!(
        stderr.ends_with(&format!(
            "{suffix} https://fixture:***@example.invalid/path\n"
        )),
        "{stderr}"
    );
}
