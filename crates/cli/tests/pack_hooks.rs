//! Exercise libnpmpack and pacote hook environments on local directories only.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn isolated(command: &mut Command, root: &std::path::Path, home: &std::path::Path) {
    command.env_clear().current_dir(root);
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
    command
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("npm_config_userconfig", home.join(".npmrc"))
        .env("npm_config_color", "false");
}

fn hooks(mut command: Command, workspace: bool, shell: &[&str], ignored: bool) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    let app = if workspace {
        root.join("packages/member")
    } else {
        root.clone()
    };
    fs::create_dir_all(&app).unwrap();
    if workspace {
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","version":"1.0.0","workspaces":["packages/*"]}"#,
        )
        .unwrap();
    }
    fs::write(
        app.join("package.json"),
        json!({
            "name": "fixture", "version": "1.0.0",
            "scripts": {
                "prepack": "node hook.cjs", "prepare": "node hook.cjs", "postpack": "node hook.cjs"
            },
            "files": ["hook.cjs"]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        app.join("hook.cjs"),
        r#"const fs = require('node:fs')
const path = require('node:path')
const e = process.env
const same = p => p && fs.realpathSync(p) === fs.realpathSync(process.cwd())
const record = [
  e.npm_command, e.npm_lifecycle_event, e.npm_lifecycle_script, e.npm_config_dry_run,
  e.npm_package_name, same(path.dirname(e.npm_package_json)),
  same(e.npm_package_resolved), e.npm_package_from === 'file:' + process.cwd().replaceAll('\\', '/'),
  Boolean(e.npm_package_integrity?.startsWith('sha512-')),
  e.npm_config_offline, e.npm_config_json, e.COLOR, e.npm_config_script_shell,
  fs.realpathSync(e.npm_config_local_prefix) === fs.realpathSync(e.INIT_CWD),
  /^\d+\.\d+\.\d+/.test(e.npm_config_npm_version), e.npm_config_workspace ?? null
]
fs.appendFileSync('events', JSON.stringify(record) + '\n')
"#,
    ).unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::write(root.join(".npmrc"), "script-shell=missing-mod-pack-shell\n").unwrap();
    isolated(&mut command, &root, &home);
    command
        .args([
            "pack",
            "--offline",
            "--dry-run",
            "--no-foreground-scripts",
            "--json",
        ])
        .args(shell);
    if workspace {
        command.arg("--workspace=fixture");
    }
    if ignored {
        command.arg("--ignore-scripts");
    }
    let output = command.output().unwrap();
    assert_eq!(
        output.status.success(),
        ignored || !shell.is_empty(),
        "{output:?}"
    );
    let events = app.join("events");
    assert!(!root.join("fixture-1.0.0.tgz").exists());
    if ignored || shell.is_empty() {
        assert!(!events.exists());
        return vec![];
    }
    fs::read_to_string(events)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

#[test]
fn cli_shell_overrides_project_shell_and_hooks_receive_stage_metadata() {
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let inline = format!("--script-shell={shell}");
    for (workspace, flags) in [
        (false, &["--script-shell", shell][..]),
        (true, &[inline.as_str()][..]),
    ] {
        let actual = hooks(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            workspace,
            flags,
            false,
        );
        assert_eq!(
            actual,
            vec![
                json!([
                    "pack",
                    "prepack",
                    "node hook.cjs",
                    "true",
                    "fixture",
                    true,
                    null,
                    false,
                    false,
                    "true",
                    "true",
                    "0",
                    shell,
                    true,
                    true,
                    null
                ]),
                json!([
                    "pack",
                    "prepare",
                    "node hook.cjs",
                    "true",
                    "fixture",
                    true,
                    true,
                    false,
                    false,
                    "true",
                    "true",
                    "0",
                    shell,
                    true,
                    true,
                    null
                ]),
                json!([
                    "pack",
                    "postpack",
                    "node hook.cjs",
                    "true",
                    "fixture",
                    true,
                    true,
                    true,
                    true,
                    "true",
                    "true",
                    "0",
                    shell,
                    true,
                    true,
                    null
                ]),
            ]
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, hooks(npm, workspace, flags, false));
        }
    }
}

#[test]
fn configured_shell_is_used_only_when_scripts_are_enabled() {
    for ignored in [false, true] {
        hooks(Command::new(env!("CARGO_BIN_EXE_mod")), false, &[], ignored);
    }
}

#[test]
fn foreground_streams_and_repeated_command_notices_are_independent_of_json() {
    for (flags, foreground, notices) in [
        (&[][..], true, true),
        (&["--foreground-scripts"], true, true),
        (&["--no-foreground-scripts"], false, false),
        (&["--silent"], true, false),
    ] {
        let check = |mut command: Command, prefix: &str| {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("app");
            let home = dir.path().join("home");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&home).unwrap();
            fs::write(
                root.join("package.json"),
                r#"{"name":"hooks","version":"1.0.0","scripts":{"prepack":"echo HOOK","postpack":"echo HOOK"}}"#,
            ).unwrap();
            isolated(&mut command, &root, &home);
            let output = command
                .args(["pack", "--offline", "--json"])
                .args(flags)
                .output()
                .unwrap();
            assert!(output.status.success(), "{flags:?}: {output:?}");
            let stdout = String::from_utf8(output.stdout)
                .unwrap()
                .replace("\r\n", "\n");
            let document = if foreground {
                stdout
                    .strip_prefix("HOOK\nHOOK\n")
                    .unwrap_or_else(|| panic!("{flags:?}: {stdout}"))
            } else {
                &stdout
            };
            let report: Value = serde_json::from_str(document).unwrap();
            let bytes = fs::read(root.join("hooks-1.0.0.tgz")).unwrap();
            let expected = modpkg_libnpmpack::inspect(&bytes).unwrap();
            assert_eq!(report, json!({"hooks": expected}), "{flags:?}");
            let stderr = String::from_utf8(output.stderr)
                .unwrap()
                .replace("\r\n", "\n");
            let expected = if notices {
                format!(
                    "{prefix} notice run hooks@1.0.0 prepack\n{prefix} notice run echo HOOK\n{prefix} notice run hooks@1.0.0 postpack\n"
                )
            } else {
                String::new()
            };
            assert_eq!(stderr, expected, "{flags:?}");
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(npm, "npm");
        }
    }
}
