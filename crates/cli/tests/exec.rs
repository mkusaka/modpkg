//! Local scenarios from npm/cli test/lib/commands/exec.js and libnpmexec/test/local.js.
use std::{fs, path::Path, process::Command};

fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .arg("exec")
        .args(args)
        .output()
        .unwrap()
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js
// lockfile-version accepts numbers and null, including lifecycle commands.
#[test]
fn lockfile_choice_reaches_children_without_changing_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "lockfile-version=2\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"show":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        r#"const values = [process.env.npm_config_lockfile_version, ...process.argv.slice(2)]
console.log(JSON.stringify(values))"#,
    )
    .unwrap();
    let call = "--call=node show.cjs";
    let direct = [
        "run",
        "show",
        "--lockfile-version=1",
        "--",
        "--lockfile-version=3",
    ];
    for (args, expected) in [
        (&direct[..], r#"["1","--lockfile-version=3"]"#),
        (&["exec", "--lockfile-version", "3", call], r#"["3"]"#),
        (&["run", "show", "--no-lockfile-version"], r#"[""]"#),
        (&["exec", "--lockfile-version=4", call], r#"["2"]"#),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .arg("--silent")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.trim(), expected, "{args:?}");
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 workspaces/config/test/index.js "exclusive options
// conflict". Config validation precedes both lifecycle and exec spawns.
#[test]
fn save_type_conflicts_stop_run_and_exec_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"show":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        "require('fs').writeFileSync('ran', 'yes')",
    )
    .unwrap();
    for args in [
        &["run", "show", "--save-dev", "--save-peer=false"][..],
        &["exec", "-D", "--no-save-peer", "--call=node show.cjs"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let conflict = "--save-peer cannot be provided when using --save-dev";
        assert!(err.contains(conflict), "{err}");
        assert!(!root.join("ran").exists());
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "show", "--", "-D", "--save-peer"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(root.join("ran").exists());
}

// npm/cli 7acc3775 test/lib/commands/run.js "node-gyp config", exercised
// through workspaces/libnpmexec/lib/run-script.js and config/lib/set-envs.js.
#[test]
fn exec_forwards_the_configured_node_gyp_to_the_child() {
    let tmp = fixture();
    let root = tmp.path();
    let binary = root.join("custom node-gyp.js");
    fs::write(
        root.join("read-gyp.cjs"),
        "process.stdout.write(process.env.npm_config_node_gyp || '')",
    )
    .unwrap();
    let path = binary.to_str().unwrap();
    let inline = format!("--node-gyp={path}");
    for flags in [&["--node-gyp", path][..], &[inline.as_str()]] {
        let mut args = flags.to_vec();
        args.extend(["--call", "node read-gyp.cjs"]);
        let out = run(root, &args);
        assert!(out.status.success(), "{out:?}");
        let actual = String::from_utf8(out.stdout).unwrap();
        assert_eq!(Path::new(&actual), binary);
    }
}

// npm/cli 7acc3775 test/lib/commands/exec.js "--prefix" preserves runPath.
#[test]
fn exec_resolves_relative_node_gyp_from_the_invoking_directory() {
    let tmp = fixture();
    let root = tmp.path();
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    fs::write(app.join("package.json"), r#"{"name":"nested"}"#).unwrap();
    fs::write(
        root.join("show.cjs"),
        "process.stdout.write(process.env.npm_config_node_gyp || '')",
    )
    .unwrap();
    let out = run(
        root,
        &[
            "--prefix",
            "app",
            "--node-gyp=gyp.js",
            "--call",
            "node show.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let gyp = Path::new(stdout.trim());
    assert_eq!(gyp.file_name().unwrap(), "gyp.js");
    let parent = gyp.parent().unwrap().canonicalize().unwrap();
    assert_eq!(parent, root.canonicalize().unwrap());
}

// npm/cli 7acc3775 workspaces/config/lib/set-envs.js: nullable depth
// overrides an inherited project setting, while -- preserves child argv.
#[test]
fn scripts_receive_effective_depth_and_resets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "depth=5\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        r#"console.log(JSON.stringify([process.env.npm_config_depth, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let call = "--call=node show.cjs";
    for (args, expected) in [
        (
            vec!["--depth", "2", "test", "--", "--depth"],
            r#"["2","--depth"]"#,
        ),
        (vec!["--depth", "3", "exec", call], r#"["3"]"#),
        (vec!["exec", call, "--depth="], r#"["0"]"#),
        (vec!["run", "test", "--depth"], r#"["1"]"#),
        (vec!["run", "test", "--no-depth"], r#"[""]"#),
        (vec!["exec", call, "--depth=false"], r#"[""]"#),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .arg("--silent")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
    }
}

// npm/cli 7acc3775 config definitions os, cpu and libc are nullable
// strings. run.js and exec.js use the same config before spawning a child.
#[test]
fn platform_choices_reach_scripts_without_consuming_child_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "os=linux\ncpu=arm64\nlibc=musl\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"show":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_os, e.npm_config_cpu, e.npm_config_libc,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    for command in ["run", "exec"] {
        for (os, cpu, libc, expected) in [
            ("darwin", "x64", "glibc", ["darwin", "x64", "glibc"]),
            ("null", "false", "", ["", "", ""]),
        ] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .args(["--os", os, command, "--silent", "--cpu", cpu])
                .arg(format!("--libc={libc}"));
            let mut values = expected.to_vec();
            if command == "run" {
                cmd.args(["show", "--", "--os", "literal"]);
                values.extend(["--os", "literal"]);
            } else {
                cmd.arg("--call=node show.cjs");
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                serde_json::from_slice::<Vec<String>>(&out.stdout).unwrap(),
                values
            );
        }
    }
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::create_dir_all(dir.join("node_modules/@npmcli/foo")).unwrap();
    fs::write(
        dir.join("node_modules/@npmcli/foo/package.json"),
        r#"{"name":"@npmcli/foo","version":"1.2.3","bin":{"tool":"run.js"}}"#,
    )
    .unwrap();
    let bin = dir.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(bin.join("tool"),"#!/bin/sh\necho \"$npm_package_name $npm_lifecycle_event\"\nprintf '%s\\n' \"$@\"\nexit 7\n").unwrap();
        fs::set_permissions(bin.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    {
        // Match the Unix fixture for every argument count, including one
        // argument and the longer explicit-separator cases.
        fs::write(
            bin.join("tool.cmd"),
            "@echo off\r\nnode \"%~dp0argv.cjs\" %*\r\nexit /B 7\r\n",
        )
        .unwrap();
        fs::write(
            bin.join("argv.cjs"),
            "console.log(process.env.npm_package_name, process.env.npm_lifecycle_event);\n\
             for (const arg of process.argv.slice(2)) console.log(arg)",
        )
        .unwrap();
    }
    tmp
}

#[test]
fn local_bins_and_packages() {
    let tmp = fixture();
    let sub = tmp.path().join("sub");
    fs::create_dir(&sub).unwrap();
    for args in [
        vec!["--", "tool", "--json", "one two"],
        vec!["--loglevel", "silent", "tool", "--", "--json", "one two"],
        vec!["--silent", "--", "tool", "--json", "one two"],
        vec!["-q", "--yes", "false", "--", "tool", "--json", "one two"],
        // npm/cli 7acc3775 lib/commands/exec.js and the nullable yes definition.
        // nopt consumes null before deciding which operand is the executable.
        vec!["--yes", "null", "--", "tool", "--json", "one two"],
        vec!["--yes", "--yes=null", "--", "tool", "--json", "one two"],
        vec!["-n", "null", "--", "tool", "--json", "one two"],
        vec!["--no-production=null", "--", "tool", "--json", "one two"],
        vec!["--no-optional", "null", "--", "tool", "--json", "one two"],
        vec!["-c=tool --json \"one two\""],
        vec!["-n", "false", "--", "tool", "--json", "one two"],
        vec!["-p", "--offline=true", "--", "tool", "--json", "one two"],
        vec!["--offline", "false", "--", "tool", "--json", "one two"],
        vec!["--no-save", "false", "--", "tool", "--json", "one two"],
        vec!["--json", "false", "--", "tool", "--json", "one two"],
        vec!["@npmcli/foo@^1", "--", "--json", "one two"],
        vec!["--package=@npmcli/foo", "--", "tool", "--json", "one two"],
        vec![
            "--package",
            "@npmcli/foo@1.2.3",
            "-c",
            "tool --json \"one two\"",
        ],
    ] {
        let out = run(&sub, &args);
        assert_eq!(out.status.code(), Some(7), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "app npx\n--json\none two\n"
        );
    }
}

// npm/cli 7acc3775 test/lib/commands/exec.js "--prefix" and nopt's
// pre-separator path options apply on both sides of the executable.
#[test]
fn exec_lifts_paths_before_the_separator_and_rejects_missing_values() {
    let tmp = fixture();
    let root = tmp.path();
    for flag in ["--node-gyp", "--userconfig", "--globalconfig", "--cache"] {
        let inline = format!("{flag}=custom path");
        for options in [&[flag, "custom path"][..], &[inline.as_str()]] {
            let mut args = vec!["tool", "arg"];
            args.extend_from_slice(options);
            args.extend(["--", flag, "child"]);
            let out = run(root, &args);
            assert_eq!(out.status.code(), Some(7), "{args:?} {out:?}");
            let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
            assert_eq!(text, format!("app npx\narg\n{flag}\nchild\n"));
        }
        let out = run(root, &["tool", flag, "--", "child"]);
        assert!(!out.status.success(), "{flag} {out:?}");
        assert!(out.stdout.is_empty(), "{flag} {out:?}");
    }
}

#[test]
fn exec_consumes_interleaved_options_only_before_the_separator() {
    let tmp = fixture();
    for args in [
        vec!["tool", "arg", "--json", "false", "--", "--offline"],
        vec!["tool", "-p", "arg", "--offline=true", "--", "--offline"],
        vec!["tool", "arg", "--loglevel", "silent", "--", "--offline"],
        vec!["-d", "tool", "arg", "--", "--offline"],
        vec!["tool", "arg", "--verbose", "--", "--offline"],
        vec!["tool", "--before", "2021-01-01", "arg", "--", "--offline"],
        vec!["tool", "arg", "--min-release-age=2", "--", "--offline"],
        vec!["tool", "--cpu", "x64", "arg", "--", "--offline"],
        vec!["tool", "arg", "--os=linux", "--", "--offline"],
        vec!["tool", "arg", "--libc=musl", "--", "--offline"],
        vec![
            "tool",
            "--min-release-age-exclude",
            "exec",
            "arg",
            "--",
            "--offline",
        ],
        // npm/cli 7acc3775 workspaces/config/lib/definitions/index.js
        // maps quiet and silent to log levels before libnpmexec receives argv.
        vec!["tool", "arg", "--quiet", "--", "--offline"],
        vec!["tool", "-q", "arg", "--", "--offline"],
        vec!["tool", "arg", "--silent", "--", "--offline"],
        vec!["tool", "-s", "arg", "--", "--offline"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "app npx\narg\n--offline\n"
        );
    }
}

// npm/cli 7acc3775 lib/commands/exec.js and config definitions "omit":
// the parsed dependency choices belong to npm until the child separator.
#[test]
fn exec_lifts_dependency_choices_without_swallowing_the_binary() {
    let tmp = fixture();
    for options in [
        &["--omit=dev", "--include", "dev"][..],
        &["--only", "prod", "--also=dev"],
        &["--install-strategy", "hoisted", "--audit-level=high"],
        // npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js consumes
        // nullable dependency flags until the explicit separator.
        &["--production", "false", "--optional=true"],
        &["--no-production=null", "--no-optional", "null"],
        &["--dev", "false", "--production", "null"],
    ] {
        let mut args = vec!["--silent", "tool", "one"];
        args.extend_from_slice(options);
        args.extend(["two", "--", "--omit=dev", "--include", "dev"]);
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{args:?} {out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text, "app npx\none\ntwo\n--omit=dev\n--include\ndev\n");
    }
    for flag in ["--omit", "--include", "--audit-level", "--install-strategy"] {
        let out = run(tmp.path(), &["-q", "tool", flag, "--", "child"]);
        assert_eq!(out.status.code(), Some(7), "{flag} {out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text, "app npx\nchild\n");
        let err = String::from_utf8(out.stderr).unwrap();
        let expected = format!("{}=true set in command line options", &flag[2..]);
        assert!(err.contains(&expected), "{err}");
    }
}

// npm/cli 7acc3775 lib/commands/exec.js passes config.package separately
// from args. The executable is still the first positional operand.
#[test]
fn exec_collects_package_options_on_either_side_of_the_binary() {
    let tmp = fixture();
    for args in [
        &["tool", "--package=@npmcli/foo", "one"][..],
        &["tool", "one", "--package", "@npmcli/foo@1.2.3"],
        &[
            "--package=@npmcli/foo",
            "tool",
            "--package=@npmcli/foo@1",
            "one",
        ],
    ] {
        let mut argv = args.to_vec();
        argv.extend(["--", "--package=child", "two"]);
        let out = run(tmp.path(), &argv);
        assert_eq!(out.status.code(), Some(7), "{argv:?} {out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text, "app npx\none\n--package=child\ntwo\n");
    }
    // A missing version must fail before the otherwise runnable tool starts.
    let out = run(tmp.path(), &["tool", "--package=@npmcli/foo@^2"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}

#[test]
fn exec_preserves_log_shorthands_after_the_separator() {
    let tmp = fixture();
    let out = run(
        tmp.path(),
        &[
            "tool",
            "--",
            "-d",
            "--verbose",
            "-s",
            "-q",
            "--quiet",
            "--silent",
        ],
    );
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
        "app npx\n-d\n--verbose\n-s\n-q\n--quiet\n--silent\n"
    );
}

#[test]
fn child_receives_project_switches_without_writing_project_files() {
    let tmp = fixture();
    fs::write(
        tmp.path().join("show.cjs"),
        "const e = process.env; console.log(JSON.stringify([e.npm_config_yes,
         e.npm_config_dry_run, e.npm_config_save, e.npm_config_package_lock_only]))",
    )
    .unwrap();
    let out = run(
        tmp.path(),
        &[
            "--yes=false",
            "--dry-run",
            "--no-save",
            "--package-lock-only",
            "--call",
            "node show.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let vars = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
    assert_eq!(vars, serde_json::json!(["", "true", "", "true"]));
    assert!(!tmp.path().join("package-lock.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/exec.js "registry package with dry-run set".
// The project switches belong to npm. They do not suppress the selected bin.
#[test]
fn exec_consumes_project_switches_between_child_operands() {
    let tmp = fixture();
    let manifest = tmp.path().join("package.json");
    let before = fs::read(&manifest).unwrap();
    for flags in [
        &["--dry-run", "true", "--no-save", "--package-lock-only"][..],
        &["--audit=false", "--no-fund", "--no-update-notifier"],
        &["--save-exact", "--ignore-scripts", "true"],
        &["--global-style=false", "--no-legacy-bundling"],
        &["--allow-same-version", "--no-git-tag-version"],
        &["-m", "release %s", "--tag-version-prefix=rel"],
        &["--preid", "rc", "--sign-git-tag"],
    ] {
        let mut args = vec!["tool", "one"];
        args.extend_from_slice(flags);
        args.extend(["two", "--", "--dry-run", "--no-save"]);
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{args:?} {out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text, "app npx\none\ntwo\n--dry-run\n--no-save\n");
        assert_eq!(fs::read(&manifest).unwrap(), before);
        assert!(!tmp.path().join("package-lock.json").exists());
    }
}

#[test]
fn missing_and_invalid_inputs_do_not_execute() {
    let tmp = fixture();
    for args in [
        vec!["--call", "tool", "arg"],
        vec!["--", "missingtool"],
        vec!["--package=@npmcli/foo@^2", "tool"],
        vec!["--", "../.bin/tool"],
        vec!["-c"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
#[cfg(unix)]
fn forwards_metacharacters_literally() {
    let tmp = fixture();
    let name = "tool '$(touch invoked)";
    let bin = tmp.path().join("node_modules/.bin");
    fs::rename(bin.join("tool"), bin.join(name)).unwrap();
    let arg = "it's $(touch invoked) && echo injected";
    let out = run(tmp.path(), &["--", name, arg]);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("app npx\n{arg}\n")
    );
    assert!(!tmp.path().join("invoked").exists());
}

#[test]
fn workspace_self_bin_and_forwarded_flags() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    let child = root.join("packages/demo");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"demo","bin":{"tool":"tool.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("tool.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_command, e.npm_package_name,
    require('path').relative(process.cwd(), e.npm_package_json), ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    for args in [
        vec!["-w", "demo", "--", "tool", "-w", "another", "--workspaces"],
        vec![
            "--workspace=demo",
            "tool",
            "--",
            "-w",
            "another",
            "--workspaces",
        ],
        vec![
            "tool",
            "--workspace=demo",
            "--",
            "-w",
            "another",
            "--workspaces",
        ],
        vec!["tool", "-w", "demo", "--", "-w", "another", "--workspaces"],
        // npm/cli 7acc3775 test/lib/commands/exec.js "runs in workspace path".
        // Both selectors are parsed before the executable receives its argv.
        vec![
            "tool",
            "--no-workspaces=false",
            "--include-workspace-root",
            "false",
            "--",
            "-w",
            "another",
            "--workspaces",
        ],
        vec![
            "--include-workspace-root",
            "tool",
            "--workspaces",
            "--no-include-workspace-root",
            "--",
            "-w",
            "another",
            "--workspaces",
        ],
    ] {
        let out = run(root, &args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!([
                "exec",
                "root",
                "package.json",
                "-w",
                "another",
                "--workspaces"
            ])
        );
    }
    // npm/cli 7acc3775 workspaces/config/lib/set-envs.js projects npm
    // switches into the environment, leaving only explicit child switches.
    fs::write(
        child.join("tool.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_foreground_scripts,
    e.npm_config_workspaces_update, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let out = run(
        root,
        &[
            "-w",
            "demo",
            "tool",
            "--foreground-scripts",
            "true",
            "--no-workspaces-update",
            "--if-present",
            "--",
            "--if-present",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!(["true", "", "--if-present"])
    );
    for args in [
        vec!["tool", "-w", "missing"],
        vec!["tool", "--workspace"],
        vec!["tool", "--workspace=demo", "--no-workspaces"],
    ] {
        let out = run(root, &args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty());
        let message = String::from_utf8_lossy(&out.stderr);
        let expected = if args.contains(&"--no-workspaces") {
            "Cannot use --no-workspaces and --workspace"
        } else {
            "No workspaces found"
        };
        assert!(message.contains(expected), "{args:?}: {message}");
        if expected == "No workspaces found" {
            let selector = if args.contains(&"missing") {
                "missing"
            } else {
                "true"
            };
            assert_eq!(
                message.replace("\r\n", "\n"),
                format!("mod error No workspaces found:\nmod error   --workspace={selector}\n")
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn script_shell_precedence() {
    let tmp = fixture();
    fs::write(
        tmp.path().join(".npmrc"),
        "script-shell=/not/a/real/shell\n",
    )
    .unwrap();
    assert!(!run(tmp.path(), &["-c", "echo ok"]).status.success());
    let result = run(
        tmp.path(),
        &[
            "--script-shell=/bin/sh",
            "-c",
            "echo $npm_command $npm_config_script_shell",
        ],
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"exec /bin/sh\n");
    for reset in [
        "--no-script-shell",
        "--script-shell=",
        "--script-shell=null",
        "--script-shell=false",
    ] {
        let result = run(tmp.path(), &["-c", "echo ok", reset]);
        assert!(result.status.success(), "{reset} {result:?}");
        assert_eq!(result.stdout, b"ok\n");
    }
}

#[test]
fn registry_requires_yes_and_uses_persistent_cache() {
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    let source = root.join("source");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&source).unwrap();
    let original = r#"{"name":"app","version":"1.0.0"}"#;
    fs::write(project.join("package.json"), original).unwrap();
    fs::write(project.join(".npmrc"), "yes=true\n").unwrap();
    let mut pkg = json!({"name":"demo","version":"1.0.0","bin":{"example":"tool.cjs","alias":"tool.cjs"},"scripts":{"postinstall":"exit 9"}});
    fs::write(source.join("package.json"), pkg.to_string()).unwrap();
    fs::write(source.join("tool.cjs"),"#!/usr/bin/env node\nconsole.log(JSON.stringify([process.env.npm_package_name,__dirname,process.cwd(),...process.argv.slice(2)]))\n").unwrap();
    let archive = modpkg_libnpmpack::Package::load(&source)
        .unwrap()
        .archive(
            &modpkg_libnpmpack::Options {
                dry_run: true,
                destination: source.clone(),
                ignore_scripts: true,
                foreground: false,
                workspace_prefix: None,
                global_ignore_file: None,
            },
            &[],
        )
        .unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let call = |args: &[&str]| {
        let mut flags = vec![
            "--registry",
            &base,
            "--cache",
            "../cache",
            "--fetch-retries=0",
            "--fetch-timeout=2000",
        ];
        flags.extend_from_slice(args);
        run(&project, &flags)
    };
    for args in [
        vec!["demo@1"],
        vec!["--yes", "--no-install", "demo@1"],
        vec!["--yes", "file:./dir"],
        vec!["--yes", "--package=demo", "--call", "example", "extra"],
    ] {
        assert!(!call(&args).status.success());
        assert_eq!(
            server.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    pkg["dist"] =
        json!({"tarball":format!("{base}/pkg.tgz"),"integrity":archive.contents["integrity"]});
    let meta = json!({"name":"demo","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":pkg}});
    let ambiguous = json!({
        "name": "ambiguous",
        "dist-tags": {"latest": "1.0.0"},
        "versions": {"1.0.0": {
            "name": "ambiguous",
            "version": "1.0.0",
            "bin": {"a": "a.js", "b": "b.js"},
            "dist": {
                "tarball": format!("{base}/must-not-fetch.tgz"),
                "integrity": archive.contents["integrity"]
            }
        }}
    });
    let worker = thread::spawn(move || {
        for (path, body) in [
            ("/ambiguous", ambiguous.to_string().into_bytes()),
            ("/demo", meta.to_string().into_bytes()),
            ("/pkg.tgz", archive.data),
        ] {
            let deadline = Instant::now() + Duration::from_secs(6);
            let stream = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(Instant::now() < deadline, "missing GET {path}");
                thread::sleep(Duration::from_millis(5))
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0)
            }
            assert!(head.starts_with(&format!("GET {path} ")));
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            reader.get_mut().write_all(&body).unwrap();
        }
    });
    let failed = call(&["--yes", "--silent", "--json", "--", "ambiguous@1"]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stderr.is_empty());
    let error: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(
        error["error"]["summary"],
        "could not determine executable to run"
    );
    let key = modpkg_libnpmexec::cache::cache_key(&["ambiguous@1".into()]);
    assert!(!root.join("cache/_npx").join(key).exists());
    for args in [
        vec!["--yes", "--save-prefix=~", "--", "demo@1", "a b", "--json"],
        vec![
            "--yes",
            "--offline",
            "--save-prefix",
            "~",
            "--",
            "demo@1.0.0",
            "a b",
            "--json",
        ],
        vec![
            "--yes",
            "--offline",
            "--save-exact",
            "--",
            "demo@1.0.0",
            "a b",
            "--json",
        ],
        vec![
            "-y",
            "--offline",
            "--package=demo",
            "--save-exact",
            "--",
            "example",
            "a b",
            "--json",
        ],
    ] {
        let output = call(&args);
        assert!(output.status.success(), "{output:?}");
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(log.contains("mod notice run app@1.0.0 npx"), "{log}");
        #[cfg(unix)]
        {
            let bin = if args.contains(&"--save-exact") && args.contains(&"demo@1.0.0") {
                "alias"
            } else {
                "example"
            };
            assert!(
                log.contains(&format!("mod notice run '{bin}' a b --json")),
                "{log}"
            );
        }
        assert!(!log.contains("_npx"), "{log}");
        assert_eq!(data[0], "app");
        let hash = if args.contains(&"demo@1") {
            "9381359718393ae9".to_owned()
        } else if args.contains(&"demo@1.0.0") {
            modpkg_libnpmexec::cache::cache_key(&["demo@1.0.0".into()])
        } else {
            "26c669cd0814ac40".to_owned()
        };
        let dir = root.join("cache/_npx").join(&hash);
        let metadata: Value =
            serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap();
        assert!(metadata.get("private").is_none());
        let saved = if !args.contains(&"--package=demo") {
            "~1.0.0"
        } else {
            "1.0.0"
        };
        assert_eq!(metadata["dependencies"], json!({"demo": saved}));
        let lock: Value =
            serde_json::from_slice(&fs::read(dir.join("package-lock.json")).unwrap()).unwrap();
        assert_eq!(lock["name"], hash);
        assert_eq!(
            lock["packages"][""]["dependencies"],
            metadata["dependencies"]
        );
        let cached = dir.join("node_modules/demo");
        assert_eq!(
            Path::new(data[1].as_str().unwrap()).canonicalize().unwrap(),
            cached.canonicalize().unwrap()
        );
        assert!(cached.join("package.json").is_file());
        assert_eq!(
            fs::canonicalize(data[2].as_str().unwrap()).unwrap(),
            project.canonicalize().unwrap()
        );
        assert_eq!(data[3], "a b");
        assert_eq!(data[4], "--json");
        assert_eq!(
            fs::read_to_string(project.join("package.json")).unwrap(),
            original
        );
        assert!(!project.join("node_modules").exists());
        assert!(!project.join("package-lock.json").exists());
    }
    worker.join().unwrap();
}

#[test]
fn forwarded_prefix_after_binary_is_not_an_exec_option() {
    let tmp = fixture();
    for args in [
        vec!["--", "tool", "--prefix", "absent"],
        vec!["tool", "--prefix", "absent"],
        vec!["--package", "@npmcli/foo", "tool", "--prefix", "absent"],
        vec!["@npmcli/foo@1", "--prefix", "absent"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "app npx\n--prefix\nabsent\n"
        );
    }
}

// npm/cli 7acc3775 test/lib/commands/exec.js "--prefix": localPrefix
// selects metadata, while callExec keeps runPath at the invocation directory.
#[test]
fn exec_resolves_explicit_config_files_before_prefix_and_keeps_child_flags() {
    let tmp = fixture();
    let root = tmp.path();
    let cwd = root.join("caller");
    fs::create_dir(&cwd).unwrap();
    fs::write(cwd.join("user settings"), "tag=from-user\n").unwrap();
    fs::write(cwd.join("global settings"), "tag=from-global\n").unwrap();
    fs::write(cwd.join("empty"), "").unwrap();
    fs::write(
        cwd.join("probe.cjs"),
        "process.stdout.write(process.env.npm_config_tag || '')",
    )
    .unwrap();
    for (args, expected) in [
        (
            &[
                "--userconfig",
                "user settings",
                "exec",
                "--globalconfig=global settings",
            ][..],
            "from-user",
        ),
        (
            &[
                "exec",
                "--globalconfig",
                "global settings",
                "--userconfig=empty",
            ],
            "from-global",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&cwd)
            .env_remove("npm_config_tag")
            .env_remove("NPM_CONFIG_TAG")
            .args(args)
            .args(["--prefix", "..", "--offline", "--call", "node probe.cjs"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
    }
    for flag in ["--userconfig", "--globalconfig", "--cache"] {
        let missing = run(root, &[flag, "--offline", "--", "tool"]);
        assert_eq!(missing.status.code(), Some(1), "{missing:?}");
        assert!(missing.stdout.is_empty());
        let out = run(root, &[flag, "--", "tool"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
        let out = run(root, &["--", "tool", flag, "child"]);
        assert_eq!(out.status.code(), Some(7), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text, format!("app npx\n{flag}\nchild\n"));
    }
}

// npm/cli 7acc3775 test/lib/commands/exec.js "--prefix" with the
// path-valued cache option resolved from the caller, before localPrefix.
#[test]
fn exec_cache_stays_relative_to_the_invoking_directory() {
    let tmp = fixture();
    let root = tmp.path();
    let cwd = root.join("caller");
    let cache = cwd.join("my cache");
    fs::create_dir_all(&cache).unwrap();
    fs::write(
        cwd.join("probe.cjs"),
        "process.stdout.write(process.env.npm_config_cache || '')",
    )
    .unwrap();
    for args in [
        &["--cache", "my cache", "exec"][..],
        &["exec", "--cache=my cache"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&cwd)
            .args(args)
            .args(["--prefix", "..", "--offline", "--call", "node probe.cjs"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let path = String::from_utf8(out.stdout).unwrap();
        let actual = Path::new(&path).canonicalize().unwrap();
        assert_eq!(actual, cache.canonicalize().unwrap());
        assert!(!root.join("my cache").exists());
    }
}

#[test]
fn local_bin_with_directory_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({
        "name": "@npmcli/local-pkg-allow-directory-test",
        "version": "1.0.0",
        "bin": {"a": "local-bin-test.js"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let scope = root.join("node_modules/@npmcli");
    fs::create_dir_all(scope.join("some-other-pkg-with-same-scope")).unwrap();
    fs::write(
        root.join("local-bin-test.js"),
        "console.log(JSON.stringify(['LOCAL PKG', ...process.argv.slice(2)]))",
    )
    .unwrap();
    for policy in ["--allow-directory=none", "--allow-directory=root"] {
        let out = run(root, &[policy, "--", "a", "argument-a"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!(["LOCAL PKG", "argument-a"])
        );
    }
    let denied = run(root, &["--allow-directory=none", "--", "file:."]);
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
}

#[test]
fn explicit_directory_uses_the_configured_exec_cache() {
    let tmp = fixture();
    let root = tmp.path();
    let dir = root.join("local");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"a","bin":"index.js","scripts":{"prepare":"exit 1"}}"#,
    )
    .unwrap();
    fs::write(dir.join("index.js"), "console.log(process.argv[2])").unwrap();
    // npm/cli 7acc3775 lib/commands/exec.js passes flatOptions to
    // libnpmexec. A directory policy can follow the spec, up to --.
    for args in [
        ["--allow-directory", "none", "exec", "file:./local"],
        ["exec", "file:./local", "--allow-directory", "none"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("EALLOWDIRECTORY"));
        assert!(!root.join("cache/_npx").exists());
    }
    for arg in ["first", "second", "--allow-directory=none"] {
        let out = run(root, &["--cache=cache", "--", "file:./local", arg]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), arg);
    }
    let cache = root.join("cache/_npx");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    let mut entries = fs::read_dir(cache).unwrap();
    let entry = entries.next().unwrap().unwrap().path();
    assert_eq!(
        entry.join("node_modules/a").canonicalize().unwrap(),
        dir.canonicalize().unwrap()
    );
}

// npm/cli workspaces/libnpmexec/test/registry.js. Seed the real offline cache,
// including the URL index, so no registry access or downloaded scripts are needed.
mod registry {
    use super::*;
    use serde_json::{Value, json};

    const NAME: &str = "@npmcli/create-index";

    fn record(root: &Path, url: &str, bytes: &[u8]) -> String {
        let path = root.join("cache/_cacache");
        let sri = modpkg_ssri::from_data(bytes, "sha512").unwrap();
        let digest = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
        modpkg_cacache::write(&path, &digest, bytes).unwrap();
        modpkg_cacache::entry_index::record(&path, url, &digest, bytes.len()).unwrap();
        digest.to_string()
    }

    fn advertise(root: &Path, pkg: &Value, name: &str) {
        let mut manifest = pkg.clone();
        manifest["bin"] = json!({(name):"bin-file.js"});
        let bins = modpkg_bin_links::bins(&manifest);
        assert_eq!(bins.len(), 1);
        assert_eq!(bins[0].0, name);
        let version = pkg["version"].as_str().unwrap();
        let packument = json!({
            "name":NAME,"dist-tags":{"latest":version},"versions":{(version):manifest}
        });
        record(
            root,
            "https://registry.invalid/@npmcli%2fcreate-index",
            packument.to_string().as_bytes(),
        );
    }

    fn seed(root: &Path, name: &str, version: &str) -> Value {
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(root.join("package.json"), r#"{"name":"host"}"#).unwrap();
        let mut pkg = json!({"name":NAME,"version":version,"bin":{(name):"bin-file.js"}});
        fs::write(src.join("package.json"), pkg.to_string()).unwrap();
        fs::write(
            src.join("bin-file.js"),
            r#"#!/usr/bin/env node
const value = 'packages-' + require('./package.json').version
require('fs').writeFileSync('output.json', JSON.stringify({value, args: process.argv.slice(2)}))
"#,
        )
        .unwrap();
        let archive = modpkg_libnpmpack::Package::load(&src)
            .unwrap()
            .archive(
                &modpkg_libnpmpack::Options {
                    dry_run: true,
                    destination: src.clone(),
                    ignore_scripts: true,
                    foreground: false,
                    workspace_prefix: None,
                    global_ignore_file: None,
                },
                &[],
            )
            .unwrap();
        let url = format!("https://registry.invalid/{NAME}/-/create-index-{version}.tgz");
        let integrity = record(root, &url, &archive.data);
        pkg["dist"] = json!({"tarball":url,"integrity":integrity});
        advertise(root, &pkg, name);
        pkg
    }

    fn execute(root: &Path, flags: &[&str], version: &str, args: &[&str]) {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["exec", "--yes", "--offline"])
            .args(flags)
            .args(["--", NAME])
            .args(args)
            .env("npm_config_registry", "https://registry.invalid/")
            .env("npm_config_cache", root.join("cache"))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let output = root.join("output.json");
        let actual: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(
            actual,
            json!({"value":format!("packages-{version}"),"args":args})
        );
        fs::remove_file(output).unwrap();
        assert!(!root.join("cli170-marker").exists());
        assert!(!root.join("node_modules").exists());
    }

    // npm/cli 7acc3775 lib/commands/exec.js passes flatOptions through
    // libnpmexec to pacote. Only the first exclusion matches the package.
    #[test]
    fn exec_applies_release_cutoffs_before_installing_cached_packages() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = seed(root, "create-index", "1.0.0");
        let packument = json!({
            "name":NAME, "dist-tags":{"latest":"1.0.0"},
            "time":{"1.0.0":"2023-01-01T00:00:00Z"},
            "versions":{"1.0.0":pkg}
        });
        record(
            root,
            "https://registry.invalid/@npmcli%2fcreate-index",
            packument.to_string().as_bytes(),
        );
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--before", "2021-01-01", "exec", "--yes", "--offline"])
            .args(["--", NAME])
            .env("npm_config_registry", "https://registry.invalid/")
            .env("npm_config_cache", root.join("cache"))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(!root.join("output.json").exists());
        execute(
            root,
            &[
                "--before=2021-01-01",
                "--min-release-age-exclude",
                "@npmcli/*",
                "--min-release-age-exclude=other",
            ],
            "1.0.0",
            &["--before", "literal"],
        );
    }

    #[test]
    fn executes_normalized_bin_names_literally() {
        let args = [
            "an argument",
            "literal&argument",
            "literal^argument",
            "\"quoted\"",
        ];
        for name in [
            "two words",
            "bin&echo cli170-injected",
            "bin^name",
            "bin(name)",
            "bin'name",
            "bin;name",
            "bin=name",
            "if",
            #[cfg(unix)]
            "bin!name",
            #[cfg(unix)]
            "bin$(echo injected>cli170-marker)",
            #[cfg(unix)]
            "bin`echo injected>cli170-marker`",
            #[cfg(unix)]
            "bin';echo injected>cli170-marker;#",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            seed(tmp.path(), name, "1.0.0");
            execute(tmp.path(), &[], "1.0.0", &args);
        }
    }

    #[test]
    fn verified_cache_ignores_registry_bin_changes() {
        for name in [
            "renamed-bin",
            "create-index&echo injected>cli170-marker",
            "create-index$(echo injected>cli170-marker)",
            "create-index%CLI170_COMMAND%",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let pkg = seed(root, "create-index", "1.0.0");
            execute(root, &[], "1.0.0", &[]);
            let modules = root.join("cache/_npx/e7ce50d8d2d8ec11/node_modules");
            let script = modules.join(NAME).join("bin-file.js");
            let original = fs::File::open(&script).unwrap();
            advertise(root, &pkg, name);
            execute(root, &[], "1.0.0", &["cached argument"]);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(
                    original.metadata().unwrap().ino(),
                    fs::metadata(&script).unwrap().ino()
                );
            }
            drop(original);
            assert!(!modules.join(".bin").join(name).exists());
        }
    }

    #[test]
    fn project_install_flags_still_populate_exec_cache() {
        for flag in ["--dry-run", "--package-lock-only"] {
            let tmp = tempfile::tempdir().unwrap();
            seed(tmp.path(), "create-index", "2.0.0");
            execute(tmp.path(), &[flag], "2.0.0", &[]);
            let cache = tmp.path().join("cache/_npx/e7ce50d8d2d8ec11/node_modules");
            assert!(cache.join(NAME).join("bin-file.js").is_file());
        }
    }
}

#[test]
fn calls_use_the_selected_workspace_directories_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (dir, name) in [("", "root"), ("p/a", "a"), ("p/b", "b")] {
        let path = root.join(dir);
        fs::create_dir_all(&path).unwrap();
        let mut manifest = serde_json::json!({"name":name,"version":"1.0.0"});
        if dir.is_empty() {
            manifest["workspaces"] = serde_json::json!(["p/*"]);
        }
        fs::write(path.join("package.json"), manifest.to_string()).unwrap();
        fs::write(
            path.join("name.cjs"),
            "console.log(require('./package.json').name)",
        )
        .unwrap();
    }
    let check = |args: &[&str], expected: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(args)
            .args(["--call", "node name.cjs"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.lines().collect::<Vec<_>>(), expected, "{args:?}");
        let log = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            log.lines().collect::<Vec<_>>(),
            [
                "mod notice run root@1.0.0 npx",
                "mod notice run node name.cjs"
            ],
            "{args:?}"
        );
    };
    fs::write(
        root.join("p/b/options.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_foreground_scripts, e.npm_config_if_present,
    e.npm_config_workspaces_update, e.npm_config_workspace, e.npm_lifecycle_event]))"#,
    )
    .unwrap();
    let out = run(
        root,
        &[
            "--silent",
            "-w",
            "b",
            "--foreground-scripts",
            "true",
            "--if-present",
            "--no-workspaces-update",
            "-c",
            "node options.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!(["true", null, "", null, "npx"])
    );
    check(&["--ws", "true", "x"], &["a", "b"]);
    check(&["exec", "--workspaces", "false"], &["root"]);
    check(&["-w", "b", "x", "--iwr", "true"], &["root", "b"]);
    check(
        &["exec", "--no-workspaces", "false", "--iwr", "true"],
        &["root", "a", "b"],
    );
}

#[cfg(unix)]
#[test]
fn local_exec_notices_use_the_logical_bin_and_respect_loglevel() {
    let tmp = fixture();
    for args in [
        vec!["--", "tool", "--json", "one two"],
        vec!["--package=@npmcli/foo", "--", "tool", "--json", "one two"],
        vec!["@npmcli/foo@^1", "--", "--json", "one two"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{args:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            "mod notice run npx\nmod notice run 'tool' --json one two\n"
        );
    }
    for level in ["--silent", "--quiet"] {
        let out = run(tmp.path(), &[level, "--", "tool", "--json", "one two"]);
        assert_eq!(out.status.code(), Some(7));
        assert!(out.stderr.is_empty(), "{out:?}");
    }
}

#[cfg(unix)]
#[test]
fn exec_credentials_are_passed_to_the_child_but_not_logged() {
    let tmp = fixture();
    for args in [
        vec!["--", "tool", "--token", "private value"],
        vec!["--", "tool", "--password=private", "value"],
        vec!["--call", "tool --otp 'private value'"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7));
        assert!(String::from_utf8_lossy(&out.stdout).contains("private"));
        let log = String::from_utf8(out.stderr).unwrap();
        assert_eq!(log, "mod notice run npx\nmod notice run ***\n");
    }
}

#[test]
fn missing_explicit_call_shell_reports_spawn_failure_before_running_a_child() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let shell = root.join("absent-shell");
    let member = root.join("member");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","workspaces":["member"]}"#,
    )
    .unwrap();
    fs::write(member.join("package.json"), r#"{"name":"member"}"#).unwrap();
    for selector in [&[][..], &["-w", "member"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["exec", "--offline", "--silent", "--json"])
            .args(selector)
            .arg("--script-shell")
            .arg(&shell)
            .args(["-c", "echo forbidden > marker"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(if cfg!(windows) { -4058 } else { 254 }),
            "{out:?}"
        );
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOENT");
        assert_eq!(
            report["error"]["summary"],
            format!("spawn {} ENOENT", shell.display())
        );
        assert!(!report.to_string().contains("forbidden"));
        assert!(!root.join("marker").exists() && !member.join("marker").exists());
    }
}

#[test]
fn prefix_selects_metadata_but_workspace_selects_the_execution_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["child"]}"#,
    )
    .unwrap();
    fs::write(child.join("package.json"), r#"{"name":"child"}"#).unwrap();
    for path in [root, child.as_path()] {
        fs::write(
            path.join("probe.cjs"),
            r#"const path = require('node:path')
const env = process.env
console.log(JSON.stringify([
    require('./package.json').name, env.npm_package_name,
    path.relative(process.cwd(), env.npm_package_json),
    path.relative(process.cwd(), env.npm_config_local_prefix),
    path.relative(env.INIT_CWD, process.cwd())
]))"#,
        )
        .unwrap();
    }
    for (mut args, expected) in [
        (
            vec!["--prefix", "child"],
            ["root", "child", "package.json", "child", ""],
        ),
        (
            vec!["--prefix", ".", "-w", "child"],
            ["child", "root", "package.json", "..", "child"],
        ),
    ] {
        args.extend(["--offline", "--silent", "-c", "node probe.cjs"]);
        let out = run(root, &args);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        assert_eq!(
            serde_json::from_slice::<Vec<String>>(&out.stdout).unwrap(),
            expected
        );
    }
}

#[test]
fn absent_prefix_never_executes_or_edits_in_the_callers_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("package.json");
    let original = r#"{"name":"caller"}"#;
    fs::write(&manifest, original).unwrap();
    fs::write(
        root.join("mark.cjs"),
        "require('fs').writeFileSync('ran','')",
    )
    .unwrap();
    for (args, operation) in [
        (vec!["exec", "-c", "node mark.cjs"], "lstat"),
        (vec!["exec", "--workspaces", "-c", "node mark.cjs"], "open"),
        (vec!["pkg", "delete", "name"], "open"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([
                "--prefix",
                "absent/nested",
                "--silent",
                "--json",
                "--offline",
            ])
            .args(&args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} {out:?}");
        assert!(out.stderr.is_empty());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &report["error"];
        assert_eq!(error["code"], "ENOENT", "{args:?} {out:?}");
        let summary = error["summary"].as_str().unwrap();
        assert!(summary.contains(&format!(", {operation} '")), "{summary}");
        if operation == "lstat" {
            assert!(summary.ends_with("absent'"), "{summary}");
        } else {
            assert!(summary.ends_with("package.json'"), "{summary}");
        }
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
        assert!(!root.join("absent").exists());
        assert!(!root.join("ran").exists());
    }
}

// libnpmexec no-arguments case through the CLI.
#[cfg(unix)]
#[test]
fn no_arguments_inherit_stdin_and_shell_status_without_a_tty() {
    use std::{io::Write, process::Stdio};
    let tmp = fixture();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"name":"app","workspaces":["child"]}"#,
    )
    .unwrap();
    let child = tmp.path().join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("package.json"), r#"{"name":"child"}"#).unwrap();
    for (args, shell, cwd) in [
        (&[][..], "sh", tmp.path()),
        (&["--"][..], "sh", tmp.path()),
        (&["--call="][..], "sh", tmp.path()),
        (&["--package=@npmcli/foo"][..], "sh", tmp.path()),
        (
            &["--package=@npmcli/foo@1.2.3", "--no"][..],
            "sh",
            tmp.path(),
        ),
        (&["--script-shell=/bin/sh"][..], "/bin/sh", tmp.path()),
        (&["--workspace=child"][..], "sh", child.as_path()),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .arg("exec")
            .args(args)
            .env("CI", "true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        command.stdin.take().unwrap().write_all(b"echo \"$npm_command $npm_package_name $npm_lifecycle_event $npm_lifecycle_script\"\npwd -P\nexit 17\n").unwrap();
        let out = command.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(17), "{args:?} {out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!(
                "exec app npx {shell}\n{}\n",
                cwd.canonicalize().unwrap().display()
            )
        );
    }
}

#[test]
fn exec_accepts_forced_color_before_and_after_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    let probe = tmp.path().join("probe.cjs");
    fs::write(probe, "console.log(process.env.COLOR)").unwrap();
    for (options, color) in [
        (&["--color", "always", "exec"][..], "1"),
        (&["exec", "--color=always"], "1"),
        (&["exec", "--no-color"], "0"),
        (&["exec", "--color", "false"], "0"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(options)
            .args(["--silent", "--offline", "-c", "node probe.cjs"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{options:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), color);
    }
}

#[test]
fn exec_config_switches_reach_the_child_without_changing_its_arguments() {
    let tmp = fixture();
    fs::write(
        tmp.path().join("config.cjs"),
        r#"
const keys = ['prefer_online', 'legacy_peer_deps', 'strict_peer_deps', 'engine_strict',
  'bin_links', 'package_lock', 'install_links', 'save_dev', 'long', 'all']
console.log(JSON.stringify(keys.map(key => process.env['npm_config_' + key])))
"#,
    )
    .unwrap();
    let out = run(
        tmp.path(),
        &[
            "--no-progress",
            "--unicode=false",
            "--prefer-online",
            "--legacy-peer-deps",
            "--strict-peer-deps=true",
            "--engine-strict",
            "--bin-links",
            "false",
            "--no-package-lock",
            "--install-links",
            "--save-dev",
            "--long",
            "--all",
            "-c",
            "node config.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let actual: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        actual,
        serde_json::json!([
            "true", "true", "true", "true", "", "", "true", "true", "true", "true"
        ])
    );
    let out = run(
        tmp.path(),
        &[
            "tool",
            "one",
            "--no-package-lock",
            "--long",
            "true",
            "--",
            "--long",
        ],
    );
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
        "app npx\none\n--long\n"
    );
}

#[test]
fn exec_force_exports_the_selected_value_and_warns_once() {
    let dir = fixture();
    for (flags, expected, warn) in [
        (vec!["-f"], "true", true),
        (vec!["--force", "--silent"], "true", false),
        (vec!["--force", "false"], "", false),
        (vec!["--force", "--no-force"], "", false),
    ] {
        let mut args = flags.clone();
        args.extend(["-c", "node -p \"process.env.npm_config_force || ''\""]);
        let out = run(dir.path(), &args);
        assert!(out.status.success(), "{flags:?} {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            stderr
                .matches("mod warn using --force Recommended protections disabled.")
                .count(),
            usize::from(warn),
            "{flags:?} {out:?}"
        );
    }
}

#[test]
fn exec_exports_explicit_call_and_repeated_registry_requests() {
    let dir = fixture();
    fs::write(
        dir.path().join("child.cjs"),
        r#"
const e = process.env
console.log(JSON.stringify([e.npm_config_package,e.npm_config_call,e.npm_config_tag,
  e.npm_config_scope,e.npm_config_install_strategy,e.npm_config_audit_level]))
"#,
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--package",
            "@npmcli/foo",
            "--package=@npmcli/foo@1.2.3",
            "--tag",
            "next",
            "--scope=demo",
            "--install-strategy",
            "nested",
            "--audit-level",
            "high",
            "-c",
            "node child.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let values: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        values,
        serde_json::json!([
            "@npmcli/foo\n\n@npmcli/foo@1.2.3",
            "node child.cjs",
            "next",
            "demo",
            "nested",
            "high"
        ])
    );
    // npm/cli 7acc3775 workspaces/config/lib/parse-field.js trims the
    // individual --package values and --call before libnpmexec runs.
    for args in [
        &["--package", " @npmcli/foo ", "-c", " node child.cjs "][..],
        &["--package= @npmcli/foo ", "--call= node child.cjs "],
        &["--package= @npmcli/foo ", "-c= node child.cjs "],
        &[
            "--package=\u{feff}@npmcli/foo\u{feff}",
            "--call=\u{feff}node child.cjs\u{feff}",
        ],
    ] {
        let out = run(dir.path(), args);
        assert!(out.status.success(), "{args:?} {out:?}");
        let values: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(values[0], "@npmcli/foo");
        assert_eq!(values[1], "node child.cjs");
    }
    let out = run(dir.path(), &["--call", "node child.cjs --token=example"]);
    assert!(out.status.success(), "{out:?}");
    let values: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(values[1].is_null());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("example"));
}

#[test]
fn invalid_exec_options_do_not_replace_explicit_child_arguments() {
    let dir = fixture();
    fs::write(
        dir.path().join(".npmrc"),
        "install-strategy=nested\nomit[]=dev\ncall=echo ignored\npackage[]=ignored\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("check.cjs"),
        r#"
const e = process.env
console.log(JSON.stringify([e.npm_config_call,e.npm_config_package,e.npm_config_install_strategy,
  e.npm_config_omit,e.npm_config_scope,e.npm_config_tag,e.npm_config_audit_level]))
"#,
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--offline",
            "--scope=@demo",
            "--tag=next",
            "--install-strategy=linked",
            "--install-strategy=bad",
            "--omit=prod",
            "--audit-level=wrong",
            "--audit-level=low",
            "--loglevel=warn",
            "-c",
            "node check.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        r#"["node check.cjs",null,"nested","","@demo","next","low"]"#
    );
    let warnings = String::from_utf8(out.stderr).unwrap();
    assert!(warnings.contains("install-strategy=\"bad\""), "{warnings}");
    assert!(warnings.contains("omit=\"prod\""), "{warnings}");
    assert_eq!(warnings.lines().count(), 4, "{warnings}");
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js scalar String
// lookahead, extending test/lib/commands/exec.js positional arguments.
#[test]
fn bare_exec_strings_do_not_swallow_other_flags_or_the_separator() {
    let tmp = fixture();
    for flag in ["--scope", "--tag", "--user-agent", "--save-prefix"] {
        for args in [
            &["--silent", flag, "--offline", "tool", "--", "arg"][..],
            &["--silent", "tool", flag, "--offline", "--", "arg"],
            &["--silent", "tool", flag, "--", "arg"],
        ] {
            let out = run(tmp.path(), args);
            assert_eq!(out.status.code(), Some(7), "{args:?} {out:?}");
            let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
            assert_eq!(text, "app npx\narg\n");
        }
    }
}

#[test]
fn missing_choice_does_not_consume_the_exec_argument_separator() {
    let dir = fixture();
    for flag in ["--omit", "--only", "--audit-level", "--install-strategy"] {
        let out = run(
            dir.path(),
            &[
                "--offline",
                "--loglevel=warn",
                flag,
                "--",
                "tool",
                "--tag=next",
                "--audit-level=bad",
            ],
        );
        assert_eq!(out.status.code(), Some(7), "{flag} {out:?}");
        assert_eq!(
            String::from_utf8(out.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            ["app npx", "--tag=next", "--audit-level=bad"]
        );
        let warnings = String::from_utf8(out.stderr).unwrap();
        assert!(
            warnings.contains(&format!("{}=true set in command line options", &flag[2..])),
            "{warnings}"
        );
        assert_eq!(warnings.lines().count(), 2, "{warnings}");
    }
}

#[test]
fn launcher_runtime_formats_the_script_user_agent_without_an_extra_node_probe() {
    let dir = fixture();
    fs::write(
        dir.path().join("show-agent.cjs"),
        "console.log(process.env.npm_config_user_agent)",
    )
    .unwrap();
    let host = modpkg_npm_install_checks::Environment::current();
    for (ci, suffix) in [("false", ""), ("true", " ci/github-actions/dotcom-hosted")] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["exec", "--silent", "--offline", "-c", "node show-agent.cjs"])
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.0.1")
            .env_remove("npm_config_user_agent")
            .env("CI", ci)
            .env("GITHUB_ACTIONS", "true")
            .env("GITHUB_SERVER_URL", "https://github.com")
            .env("RUNNER_ENVIRONMENT", "github-hosted")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!(
                "npm/12.2.3 node/v24.0.1 {} {} workspaces/false{suffix}",
                host.os, host.cpu
            )
        );
    }
}

#[test]
fn launcher_agent_reflects_explicit_and_implicit_workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["child"]}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"app","scripts":{"check":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("show.cjs"),
        "console.log(process.env.npm_config_user_agent)",
    )
    .unwrap();
    for (cmd, args) in [
        ("run", vec!["check"]),
        ("exec", vec!["-c", "node show.cjs"]),
    ] {
        for (cwd, flags, expected) in [
            (root, vec!["--workspace=app"], true),
            (root, vec!["--workspaces"], true),
            (child.as_path(), vec![], true),
            (child.as_path(), vec!["--workspaces=false"], false),
        ] {
            let result = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(cwd)
                .arg(cmd)
                .arg("--silent")
                .args(&flags)
                .args(&args)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("CI", "false")
                .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.0.1")
                .env_remove("npm_config_user_agent")
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert!(
                String::from_utf8_lossy(&result.stdout)
                    .trim()
                    .ends_with(&format!("workspaces/{expected}")),
                "{cmd} {flags:?} {result:?}"
            );
        }
    }
}

#[test]
fn direct_script_commands_use_the_installed_node_version() {
    let dir = fixture();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"example","scripts":{"check":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("show.cjs"),
        "console.log(process.env.npm_config_user_agent.includes(' node/'+process.version+' '))",
    )
    .unwrap();
    for args in [
        &["run", "--silent", "check"][..],
        &["exec", "--offline", "--silent", "-c", "node show.cjs"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(args)
            .env_remove("MODPKG_LAUNCHER_NODE_VERSION")
            .env_remove("npm_config_user_agent")
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");
    }
}

#[test]
fn launcher_preserves_github_runner_type_when_another_ci_name_wins() {
    let dir = fixture();
    fs::write(
        dir.path().join("ci.cjs"),
        "console.log(process.env.npm_config_user_agent)",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["exec", "--offline", "--silent", "-c", "node ci.cjs"])
        .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.0.1")
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("CI", "true")
        .env("GITHUB_ACTIONS", "1")
        .env("GITLAB_CI", "1")
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env("RUNNER_ENVIRONMENT", "self-hosted")
        .env_remove("npm_config_user_agent")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .ends_with(" ci/gitlab-ci/dotcom-selfhosted"),
        "{out:?}"
    );
}

#[test]
fn explicit_user_agent_templates_reach_owner_and_script_children() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"),r#"{"name":"agent-test","version":"1.0.0","scripts":{"postinstall":"node show.cjs","show":"node show.cjs"}}"#).unwrap();
    fs::write(
        root.join("show.cjs"),
        "console.log(JSON.stringify(process.env.npm_config_user_agent))",
    )
    .unwrap();
    for cmd in [
        &["exec", "-c", "node show.cjs"][..],
        &["run", "show"],
        &["install"],
        &["ci"],
    ] {
        for (flags, expected) in [
            (
                &["--user-agent", "test/{node-version} {workspaces}"][..],
                r#""test/v22.1.0 false""#,
            ),
            (
                &["--user-agent=custom/{npm-version}"][..],
                r#""custom/12.2.3""#,
            ),
            (&["--user-agent="][..], r#""""#),
            (&["--user-agent"][..], r#""""#),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .arg(cmd[0])
                .args(flags)
                .args(["--silent", "--offline", "--no-audit"])
                .args(&cmd[1..])
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("MODPKG_LAUNCHER_NODE_VERSION", "v22.1.0")
                .env_remove("npm_config_user_agent")
                .output()
                .unwrap();
            assert!(out.status.success(), "{cmd:?} {flags:?} {out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                expected,
                "{cmd:?} {flags:?}"
            );
        }
    }
}

// npm/cli test/lib/commands/exec.js "call with args".
#[test]
fn call_with_args_uses_effective_error_output_settings() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();

    for args in [
        &["--call", "foo", "bar"][..],
        &["tool", "--call", "foo"],
        &["tool", "-c", "foo"],
        &["tool", "--call=foo"],
        &["tool", "-c=foo"],
    ] {
        let out = run(root, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EUSAGE");
    }
    let literal = run(root, &["--json=false", "tool", "--", "--call", "foo"]);
    assert_eq!(literal.status.code(), Some(7), "{literal:?}");
    let stdout = String::from_utf8(literal.stdout).unwrap();
    assert_eq!(stdout.replace("\r\n", "\n"), "app npx\n--call\nfoo\n");

    let out = run(
        root,
        &[
            "--json",
            "false",
            "--loglevel=notice",
            "--call",
            "foo",
            "bar",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("mod error code EUSAGE"));
}

// npm/cli 7acc3775 lib/npm.js execCommandClass checks developer engines
// before lib/commands/exec.js validates the call or runs a child.
#[test]
fn developer_engines_gate_exec_calls_before_any_child() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = r#"{"name":"app","devEngines":{"runtime":{"name":"node","version":"0.0.1"}}}"#;
    fs::write(root.join("package.json"), app).unwrap();
    let call = "--call=echo done > ran";
    let direct = &["--offline", call][..];
    for args in [direct, &["--offline", call, "--", "tool"]] {
        let out = run(root, args);
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("EBADDEVENGINES"), "{stderr}");
        assert!(!root.join("ran").exists());
    }
    let out = run(root, &["--offline", "--force", call]);
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let intro = "The developer of this package has specified";
    assert_eq!(stderr.matches(intro).count(), 1, "{stderr}");
    assert_eq!(fs::read_to_string(root.join("ran")).unwrap().trim(), "done");
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js consumes known
// options after the exec name until the first explicit separator.
#[test]
fn exec_string_switches_after_the_tool_stop_at_the_separator() {
    let tmp = fixture();
    for flags in [
        &["--no-tag", "--no-scope", "false"][..],
        &["--no-user-agent=true", "--no-save-prefix=false"],
        &["--save-prefix", "~"],
    ] {
        let mut args = vec!["--offline", "tool", "before"];
        args.extend_from_slice(flags);
        args.extend(["--", "--no-tag", "child"]);
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{args:?} {out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text, "app npx\nbefore\n--no-tag\nchild\n");
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js getManifest and
// node_modules/pacote/lib/fetcher.js canUse reject blocked top-level specs.
#[test]
fn exec_checks_archive_policies_before_cache_resolution_or_calls() {
    let tmp = fixture();
    let root = tmp.path();
    let file = "./missing.tgz";
    let remote = "https://example.invalid/private.tgz?hidden=value";
    for (kind, spec) in [
        ("file", file),
        ("remote", remote),
        ("git", "github:example/demo"),
    ] {
        let flag = format!("--allow-{kind}");
        let code = format!("EALLOW{}", kind.to_uppercase());
        for args in [
            &[flag.as_str(), "none", "exec", "--offline", spec][..],
            &["exec", "--offline", spec, &flag, "none"],
            &[
                "exec",
                "--offline",
                &flag,
                "none",
                "--package",
                spec,
                "-c",
                "echo ran > ran",
            ],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(args)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{args:?} {out:?}");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(&code), "{stderr}");
            assert!(!stderr.contains("hidden=value"), "{stderr}");
            assert!(!root.join("ran").exists());
        }
    }
    let out = run(root, &["--offline", remote]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("EALLOWREMOTE"));
    let out = run(root, &["--offline", "tool", "--", "--allow-file=none"]);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("--allow-file=none"));
}

// npm/cli 7acc3775 lib/commands/exec.js and node_modules/nopt/lib/nopt-lib.js.
// Extend test/lib/commands/exec.js with valid call-only release configuration.
#[test]
fn exec_forwards_release_configuration_without_executing_a_version_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let before = r#"{"name":"demo","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), before).unwrap();
    let probe = r#"const e = process.env
console.log(JSON.stringify([e.npm_config_preid, e.npm_config_tag_version_prefix,
  e.npm_config_allow_same_version, e.npm_config_git_tag_version, e.npm_config_message]))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args([
            "--no-git-tag-version",
            "--preid",
            "rc",
            "exec",
            "--offline",
            "--allow-same-version",
            "--tag-version-prefix=rel",
            "-m",
            "release %s",
            "-c",
            "node probe.cjs",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.trim(), r#"["rc","rel","true","","release %s"]"#);
    let out = run(
        root,
        &[
            "--no-preid",
            "--no-tag-version-prefix",
            "-c",
            "node probe.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with(r#"["false","false","#), "{stdout}");
    let out = run(root, &["-c", "node probe.cjs", "--preid", "--"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with(r#"["true","#), "{stdout}");
    let saved = fs::read_to_string(root.join("package.json")).unwrap();
    assert_eq!(saved, before);
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 lib/commands/exec.js and workspaces/config/lib/set-envs.js.
// Both diagnostics are also config for the child process.
#[test]
fn exec_keeps_diagnostics_in_the_child_environment() {
    let tmp = fixture();
    let script = r#"const e = process.env
console.log(JSON.stringify([e.npm_config_logs_max, e.npm_config_timing]))"#;
    fs::write(tmp.path().join("probe.cjs"), script).unwrap();
    let out = run(
        tmp.path(),
        &[
            "--cache",
            "./cache",
            "--silent",
            "--offline",
            "--logs-max",
            "0",
            "--timing",
            "true",
            "-c",
            "node probe.cjs",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let actual: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(actual, serde_json::json!(["0", "true"]));
}
