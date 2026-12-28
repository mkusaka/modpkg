//! Color option handling in npm/cli run.js, lib/npm.js and config definitions.
//! CI supplies the pinned npm CLI only for a differential second pass.
use serde_json::json;
use std::{env, fs, path::Path, process::Command};

fn output(dir: &Path, oracle: Option<&Path>, args: &[&str]) -> String {
    let mut cmd = if let Some(path) = oracle {
        let mut cmd = Command::new("node");
        cmd.arg(path);
        cmd
    } else {
        Command::new(env!("CARGO_BIN_EXE_mod"))
    };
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
    assert!(out.status.success(), "{args:?} {oracle:?} {out:?}");
    assert!(out.stderr.is_empty(), "{args:?} {oracle:?} {out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

#[test]
fn color_values_do_not_become_workspace_scripts_or_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let oracle = env::var_os("MODPKG_NPM_ORACLE").map(std::path::PathBuf::from);
    if let Some(path) = oracle.as_deref() {
        assert!(path.is_absolute());
        assert_eq!(output(root, Some(path), &["--version"]).trim(), "12.2.3");
    }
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
