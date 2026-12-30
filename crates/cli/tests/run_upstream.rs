//! npm/cli test/lib/commands/{run,start,stop,test,restart}.js.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn command(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(root).env("npm_config_offline", "true");
    cmd
}
fn manifest(root: &Path, pkg: Value) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
}
fn success(result: Output) -> String {
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout)
        .unwrap()
        .replace("\r\n", "\n")
}
fn output(root: &Path, args: &[&str]) -> String {
    success(command(root).args(args).output().unwrap())
}
fn failure(root: &Path, args: &[&str]) -> String {
    let out = command(root).args(args).output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n")
}
// npm/cli test/lib/commands/test.js and config definitions/index.js.
#[test]
fn test_consumes_log_shorthands_before_the_child_separator() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"scripts":{"test":"node probe.cjs"}}));
    fs::write(
        root.join("probe.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_loglevel,...process.argv.slice(2)]))",
    )
    .unwrap();
    for (flag, level) in [
        ("-d", "info"),
        ("--d", "info"),
        ("--dd", "verbose"),
        ("--verbose", "verbose"),
        ("--ddd", "silly"),
    ] {
        let stdout = output(root, &["test", flag, "--", flag]);
        let actual: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(actual, json!([level, flag]), "{flag}");
    }
}

#[test]
fn lifecycle_aliases_forward_positional_arguments_with_script_shell() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let shell = if cfg!(windows) {
        std::env::var("COMSPEC").unwrap()
    } else {
        "sh".into()
    };
    for name in ["start", "restart", "stop", "test"] {
        manifest(
            root,
            json!({"name":"x","version":"1.2.3","scripts":{(name): format!("node ./test-{name}.js")}}),
        );
        fs::write(
            root.join(format!("test-{name}.js")),
            "console.log(process.env.npm_lifecycle_event, JSON.stringify(process.argv.slice(2)))",
        )
        .unwrap();
        assert_eq!(
            output(
                root,
                &[name, "foo", "--loglevel=silent", "--script-shell", &shell]
            ),
            format!("{name} [\"foo\"]\n")
        );
    }
}
#[test]
fn missing_package_json() {
    let temp = tempfile::tempdir().unwrap();
    for args in [vec!["run"], vec!["run", "test"]] {
        assert!(failure(temp.path(), &args).contains("ENOENT"));
    }
}
#[test]
fn no_implicit_server_start() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"name":"x","version":"1.2.3"}));
    fs::write(
        root.join("server.js"),
        "require('fs').writeFileSync('ran','yes')",
    )
    .unwrap();
    for args in [vec!["run", "start"], vec!["start"]] {
        assert!(failure(root, &args).contains("Missing script: \"start\""));
    }
    assert!(output(root, &["start", "--if-present"]).is_empty());
    assert!(!root.join("ran").exists());
}

#[test]
fn default_env_and_override() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"name":"x","version":"1.2.3"}));
    let mut isolated = command(root);
    isolated.env_clear();
    for key in ["PATH", "SystemRoot", "COMSPEC", "PATHEXT", "TMP", "TEMP"] {
        if let Some(value) = std::env::var_os(key) {
            isolated.env(key, value);
        }
    }
    let result = isolated.args(["run", "env"]).output().unwrap();
    let notices = String::from_utf8_lossy(&result.stderr).replace("\r\n", "\n");
    let out = success(result);
    let cmd = if cfg!(windows) { "SET" } else { "env" };
    assert!(notices.contains(&format!(
        "mod notice run x@1.2.3 env\nmod notice run {cmd}\n"
    )));
    for line in [
        "npm_lifecycle_event=env",
        "npm_package_name=x",
        "npm_package_version=1.2.3",
    ] {
        assert!(
            out.lines().any(|s| s.eq_ignore_ascii_case(line)),
            "missing {line}"
        );
    }
    manifest(
        root,
        json!({"name":"x","version":"1.2.3","scripts":{"env":"echo hello"}}),
    );
    assert_eq!(output(root, &["run", "env", "--silent"]).trim(), "hello");
}

// npm/cli test/lib/commands/run.js "default windows env" and is-windows.js.
// Observe the chosen command before spawn without requiring a Git Bash
// installation or dumping the test runner's environment.
#[test]
fn default_env_uses_shell_detection_and_respects_an_explicit_script() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let native = if cfg!(windows) { "SET" } else { "env" };
    for (system, term, scripts, expected) in [
        ("MSYS", "", json!({}), native),
        ("MINGW64", "", json!({}), "env"),
        ("UCRT64", "", json!({"env":""}), "env"),
        ("", "cygwin", json!({}), "env"),
        ("", "cygwin", json!({"env":"echo custom"}), "echo custom"),
    ] {
        manifest(root, json!({"name":"x","scripts":scripts}));
        let out = command(root)
            .env("MSYSTEM", system)
            .env("TERM", term)
            .args([
                "run",
                "env",
                "--no-color",
                "--loglevel=notice",
                "--script-shell",
            ])
            .arg(root.join("missing-shell"))
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n");
        assert!(
            stderr.contains(&format!("mod notice run {expected}\n")),
            "{system} {term}: {stderr}"
        );
    }
}

fn complete(root: &Path, fish: bool, named: bool) -> String {
    let mut cmd = command(root);
    cmd.args(["completion", "--", "mod", "run"]);
    if named {
        cmd.arg("hello");
    }
    success(
        cmd.arg("")
            .env("COMP_CWORD", if named { "3" } else { "2" })
            .env("COMP_FISH", fish.to_string())
            .output()
            .unwrap(),
    )
}
#[test]
fn complete_scripts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    assert_eq!(complete(root, false, false), "");
    manifest(root, json!({}));
    assert_eq!(complete(root, false, false), "");
    manifest(
        root,
        json!({"scripts":{"hello":"echo hello","world":"echo world"}}),
    );
    assert_eq!(complete(root, false, true), "");
    assert_eq!(complete(root, false, false), "hello\nworld\n");
    assert_eq!(
        complete(root, true, false),
        "hello\techo hello\nworld\techo world\n"
    );
    manifest(
        root,
        json!({"scripts":{"demo":"echo hello\n123456789012345678901234567890"}}),
    );
    assert_eq!(
        complete(root, true, false),
        "demo\techo hello 1234567890123456789\n"
    );
}

fn workspaces() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    manifest(
        tmp.path(),
        json!({"name":"x","version":"1.2.3","workspaces":["packages/*"]}),
    );
    for (name, scripts) in [
        ("a", json!({"glorp":"echo a doing the glerp glop"})),
        ("b", json!({"glorp":"echo b doing the glerp glop"})),
        (
            "c",
            json!({"test":"exit 0","posttest":"echo posttest","lorem":"echo c lorem"}),
        ),
        ("d", json!({"test":"exit 0","posttest":"echo posttest"})),
        ("e", json!({"test":"exit 0","start":"echo start something"})),
        ("noscripts", json!(null)),
    ] {
        let mut pkg = json!({"name":name});
        if name != "e" {
            pkg["version"] = json!(if name == "b" { "2.0.0" } else { "1.0.0" });
        }
        if !scripts.is_null() {
            pkg["scripts"] = scripts;
        }
        manifest(&tmp.path().join("packages").join(name), pkg);
    }
    tmp
}

#[test]
fn workspace_completion() {
    let t = workspaces();
    assert_eq!(complete(t.path(), false, false), "");
    assert_eq!(
        complete(&t.path().join("packages/c"), false, false),
        "test\nposttest\nlorem\n"
    );
}

#[test]
fn workspace_listing() {
    let t = workspaces();
    let root = t.path();
    let sections = [
        "Scripts available in a@1.0.0 via `mod run`:\n  glorp\n    echo a doing the glerp glop\n",
        "Scripts available in b@2.0.0 via `mod run`:\n  glorp\n    echo b doing the glerp glop\n",
        "Lifecycle scripts included in c@1.0.0:\n  test\n    exit 0\n  posttest\n    echo posttest\navailable via `mod run`:\n  lorem\n    echo c lorem\n",
        "Lifecycle scripts included in d@1.0.0:\n  test\n    exit 0\n  posttest\n    echo posttest\n",
        "Lifecycle scripts included in e:\n  test\n    exit 0\n  start\n    echo start something\n",
    ];
    // The last workspace has no scripts, so the prior section still gets its separator.
    let all = sections.join("\n") + "\n";
    assert_eq!(output(root, &["run", "--workspaces"]), all);
    assert_eq!(
        output(root, &["run", "-w", "a", "-w", "b"]),
        sections[..2].join("\n")
    );
    assert_eq!(output(root, &["run", "-w", "./packages/a"]), sections[0]);
    assert_eq!(output(root, &["run", "-w", "./packages"]), all);
    assert_eq!(
        output(root, &["run", "--workspaces", "--loglevel=silent"]),
        ""
    );
    let scripts = output(root, &["run", "--workspaces", "--json"]);
    let mut expected = json!({});
    let mut plain = String::new();
    for name in ["a", "b", "c", "d", "e", "noscripts"] {
        let pkg: Value = serde_json::from_slice(
            &fs::read(root.join("packages").join(name).join("package.json")).unwrap(),
        )
        .unwrap();
        let commands = pkg.get("scripts").cloned().unwrap_or_else(|| json!({}));
        for (key, value) in commands.as_object().unwrap() {
            plain.push_str(&format!("{name}:{key}:{}\n", value.as_str().unwrap()));
        }
        expected[name] = commands;
    }
    assert_eq!(scripts, format!("{expected:#}\n"));
    assert_eq!(output(root, &["run", "--workspaces", "--parseable"]), plain);
    let colored = output(root, &["run", "--workspaces", "--color=always"]);
    let mut expected = all
        .replace(
            "Lifecycle scripts",
            "\x1b[0m\x1b[1mLifecycle scripts\x1b[22m\x1b[0m",
        )
        .replace("Scripts", "\x1b[0m\x1b[1mScripts\x1b[22m\x1b[0m")
        .replace("mod run", "\x1b[34mmod run\x1b[39m");
    for id in ["a@1.0.0", "b@2.0.0", "c@1.0.0", "d@1.0.0", "e"] {
        expected = expected.replace(&format!("in {id}"), &format!("in \x1b[36m{id}\x1b[39m"));
    }
    for line in all.lines().filter(|s| s.starts_with("    ")) {
        expected = expected.replace(line, &format!("    \x1b[2m{}\x1b[22m", line.trim()));
    }
    assert_eq!(colored, expected);
}

#[test]
fn missing_workspaces() {
    let t = workspaces();
    assert!(
        failure(t.path(), &["run", "-w", "foo", "-w", "bar"]).contains(
            "mod error No workspaces found:\nmod error   --workspace=foo --workspace=bar"
        )
    );
    manifest(t.path(), json!({"name":"foo","version":"1.0.0"}));
    assert!(failure(t.path(), &["run", "--workspaces"]).contains("No workspaces found!"));
}

#[test]
fn missing_in_all_or_some_workspaces() {
    let t = workspaces();
    for (event, ids, options) in [
        (
            "missing-script",
            vec![
                "a@1.0.0",
                "b@2.0.0",
                "c@1.0.0",
                "d@1.0.0",
                "e",
                "noscripts@1.0.0",
            ],
            vec!["--workspaces"],
        ),
        (
            "test",
            vec!["a@1.0.0", "b@2.0.0"],
            vec!["-w", "a", "-w", "b", "-w", "c", "-w", "d"],
        ),
    ] {
        let out = command(t.path())
            .args(["run", event])
            .args(options)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let errors = String::from_utf8(out.stderr)
            .unwrap()
            .replace("\r\n", "\n")
            .replace('\\', "/");
        assert_eq!(
            errors.matches("Lifecycle script").count(),
            ids.len(),
            "{errors}"
        );
        for id in ids {
            let name = id.split('@').next().unwrap();
            assert!(
                errors.contains(&format!(
                    "Lifecycle script `{event}` failed with error:\nmod error workspace {id}\nmod error location "
                )),
                "{errors}"
            );
            assert!(
                errors.contains(&format!(
                    "/packages/{name}\nmod error Missing script: \"{event}\""
                )),
                "{errors}"
            );
            assert!(
                errors.contains(&format!("mod run --workspace={id}\n")),
                "{errors}"
            );
        }
        if event == "missing-script" {
            assert!(out.stdout.is_empty());
        } else {
            assert_eq!(
                String::from_utf8(out.stdout)
                    .unwrap()
                    .lines()
                    .filter(|s| *s == "posttest")
                    .count(),
                2
            );
        }
    }
}

#[test]
fn single_failed_workspace() {
    let t = workspaces();
    manifest(
        &t.path().join("packages/c"),
        json!({"name":"c","version":"1.0.0","scripts":{"test":"node -e \"process.exit(17)\""}}),
    );
    let out = command(t.path())
        .args(["run", "test", "-w", "c"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(17));
    let errors = String::from_utf8(out.stderr).unwrap().replace('\\', "/");
    assert!(
        errors.contains(
            "Lifecycle script `test` failed with error:\nmod error code 17\nmod error path "
        ),
        "{errors}"
    );
    assert!(errors.contains("/packages/c\nmod error workspace c@1.0.0\nmod error location "));
    assert!(errors.contains("/packages/c\nmod error command failed\nmod error command "));
    assert!(
        errors.ends_with(" node -e \"process.exit(17)\"\n"),
        "{errors}"
    );
}

// The default restart script runs "npm stop --if-present && npm start".
// Exercise its command boundaries natively, without invoking another CLI.
#[test]
fn default_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut scripts = json!({});
    for name in [
        "prerestart",
        "prestop",
        "stop",
        "start",
        "poststart",
        "postrestart",
    ] {
        scripts[name] = json!("node child.js");
    }
    manifest(
        root,
        json!({"name":"x","version":"1.2.3","scripts":scripts}),
    );
    fs::write(root.join("child.js"), "console.log(process.env.npm_command,process.env.npm_lifecycle_event,JSON.stringify(process.argv.slice(2)))").unwrap();
    assert_eq!(
        output(root, &["restart", "-s", "foo"]),
        "restart prerestart []\nstop prestop []\nstop stop []\nstart start [\"foo\"]\nstart poststart []\nrestart postrestart []\n"
    );
    manifest(
        root,
        json!({"scripts":{"stop":"node -e \"process.exit(19)\"","start":"echo should-not-run"}}),
    );
    let out = command(root).args(["restart", "-s"]).output().unwrap();
    assert_eq!(out.status.code(), Some(19));
    assert!(out.stdout.is_empty());
    manifest(root, json!({"name":"x","version":"1.2.3"}));
    assert!(failure(root, &["run", "restart"]).contains("Missing script: \"start\""));
}

#[test]
fn missing_workspace_does_not_consume_forwarded_flags_or_stop_later_members() {
    let t = workspaces();
    let root = t.path();
    let observer = root.join("packages/b");
    manifest(
        &observer,
        json!({"name":"b","version":"2.0.0","scripts":{
            "preprobe":"node record.cjs",
            "probe":"node record.cjs",
            "postprobe":"node record.cjs"
        }}),
    );
    fs::write(
        observer.join("record.cjs"),
        "console.log(JSON.stringify([process.env.npm_lifecycle_event,...process.argv.slice(2)]))",
    )
    .unwrap();
    for optional in [false, true] {
        let mut cmd = command(root);
        cmd.args(["run", "probe", "--silent", "-w", "a", "-w", "b"]);
        if optional {
            cmd.arg("--if-present");
        }
        let out = cmd
            .args([
                "--",
                "--if-present",
                "--workspace=elsewhere",
                "a b",
                "",
                "--",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(if optional { 0 } else { 1 }));
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            if optional { "" } else { "\n" }
        );
        assert_eq!(
            String::from_utf8(out.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [
                r#"["preprobe"]"#,
                r#"["probe","--if-present","--workspace=elsewhere","a b","","--"]"#,
                r#"["postprobe"]"#,
            ]
        );
    }
}

// npm/cli lib/lifecycle-cmd.js forwards through run. Only the main event
// gets arguments, including a lone dash before nopt's option terminator.
#[test]
fn run_and_test_aliases_preserve_dash_and_child_options() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let script = "node show.cjs";
    manifest(
        root,
        json!({"scripts":{"pretest":script,"test":script,"posttest":script,"-":script}}),
    );
    fs::write(
        root.join("show.cjs"),
        "console.log(JSON.stringify([process.env.npm_lifecycle_event,...process.argv.slice(2)]))",
    )
    .unwrap();
    for alias in ["t", "tst", "rum", "urn", "run-script"] {
        let mut args = vec!["--silent", alias];
        if !matches!(alias, "t" | "tst") {
            args.push("test");
        }
        args.extend(["-", "--", "--ignore-scripts", "--json", "--", "two words"]);
        let rows: Vec<Value> = output(root, &args)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            rows,
            [
                json!(["pretest"]),
                json!(["test", "-", "--ignore-scripts", "--json", "--", "two words"]),
                json!(["posttest"])
            ],
            "{alias}"
        );
    }
    assert_eq!(output(root, &["run", "-", "-s"]), "[\"-\"]\n");
}

#[test]
fn workspace_missing_script_uses_command_description_and_member_id() {
    let tmp = workspaces();
    let root = tmp.path();
    let error = failure(root, &["run", "tesst", "-w", "a", "--ignore-scripts"]);
    assert!(error.contains("mod error workspace a@1.0.0\n"));
    let detail = error.split_once("mod error Missing script:").unwrap().1;
    assert_eq!(
        detail,
        concat!(
            " \"tesst\"\n",
            "mod error\n",
            "mod error Did you mean this?\n",
            "mod error   mod test # Test a package\n",
            "mod error\n",
            "mod error To see a list of scripts, run:\n",
            "mod error   mod run --workspace=a@1.0.0\n"
        )
    );
}

#[test]
fn optional_workspace_script_still_runs_the_selected_main_event() {
    let tmp = workspaces();
    let root = tmp.path();
    for ignore in [false, true] {
        let out = command(root)
            .args(["run", "probe", "-w", "a", "-w", "b", "--if-present"])
            .arg(format!("--ignore-scripts={ignore}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    }
    let member = root.join("packages/b");
    manifest(
        &member,
        json!({"name":"b","version":"2.0.0","scripts":{
            "preprobe":"exit 12", "probe":"node probe.cjs", "postprobe":"exit 13"
        }}),
    );
    fs::write(
        member.join("probe.cjs"),
        "console.log(JSON.stringify(process.argv.slice(2)))",
    )
    .unwrap();
    let out = command(root)
        .args([
            "--if-present",
            "run",
            "probe",
            "-w",
            "a",
            "-w",
            "b",
            "--ignore-scripts",
            "--silent",
            "--",
            "--no-if-present",
            "--no-ignore-scripts",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let args: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(args, json!(["--no-if-present", "--no-ignore-scripts"]));
}

#[test]
fn lifecycle_project_flags_reach_hooks_without_consuming_child_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(
        root,
        json!({"scripts":{"pretest":"node show.cjs","test":"node show.cjs","posttest":"node show.cjs"}}),
    );
    fs::write(
        root.join("show.cjs"),
        "const e = process.env; console.log(JSON.stringify([e.npm_lifecycle_event,
         e.npm_config_dry_run, e.npm_config_save, e.npm_config_save_exact,
         e.npm_config_package_lock_only, ...process.argv.slice(2)]))",
    )
    .unwrap();
    for alias in ["t", "tst"] {
        let stdout = output(
            root,
            &[
                "--dry-run",
                "true",
                alias,
                "--silent",
                "-E",
                "--no-save",
                "--package-lock-only",
                "--",
                "--save",
                "true",
            ],
        );
        let rows: Vec<Value> = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            json!(rows),
            json!([
                ["pretest", "true", "", "true", "true"],
                ["test", "true", "", "true", "true", "--save", "true"],
                ["posttest", "true", "", "true", "true"]
            ])
        );
    }
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn lifecycle_prompt_options_are_not_script_names_or_child_flags() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"scripts":{"test":"node show.cjs"}}));
    fs::write(
        root.join("show.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_yes, ...process.argv.slice(2)]))",
    )
    .unwrap();
    for (flags, expected) in [
        (["-y", "false", "t"], ""),
        (["--no", "false", "tst"], "true"),
        (["test", "--yes", "true"], "true"),
        (["-n", "true", "test"], ""),
    ] {
        let mut args = flags.to_vec();
        args.extend(["--silent", "--", "--yes", "false"]);
        let stdout = output(root, &args);
        let row: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(row, json!([expected, "--yes", "false"]), "{args:?}");
    }
}

#[test]
fn missing_root_script_has_one_json_summary_and_prefixed_terminal_lines() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"name":"demo","version":"1.0.0"}));
    let summary = "Missing script: \"not-a-script\"\n\nTo see a list of scripts, run:\n  mod run";
    for alias in ["run", "run-script", "rum"] {
        let out = command(root)
            .args([alias, "not-a-script", "--json", "--logs-max=0"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            json!({"error":{"summary":summary,"detail":""}})
        );
        let stderr = String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n");
        assert_eq!(
            stderr,
            concat!(
                "mod error Missing script: \"not-a-script\"\n",
                "mod error\n",
                "mod error To see a list of scripts, run:\n",
                "mod error   mod run\n",
                "mod error Log files were not written due to the config logs-max=0\n"
            )
        );
    }
}

// npm/cli test/lib/commands/run.js "parseable": trim the joined block
// before display escapes control characters, preserving internal whitespace.
#[test]
fn parseable_scripts_trim_ecmascript_whitespace_at_block_edges() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let scripts = json!({
        "\u{feff} build": "echo hello  ",
        " other": "echo test\u{85} \u{feff}"
    });
    manifest(root, json!({"name":"x","scripts":scripts}));
    assert_eq!(
        output(root, &["run", "--parseable"]),
        "build:echo hello  \n other:echo test^E\n"
    );
}

// npm/cli test/lib/commands/run.js workspace listings and lib/utils/format.js.
#[test]
fn script_listings_format_workspace_names_and_serialized_json() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"name":"root","workspaces":["packages/*"]}));
    let member = root.join("packages/a");
    let scripts = json!({
        "hi\u{7f}": "echo test\u{85} \u{7}\r\nx",
        "more": "echo https://user:example@example.org/repo"
    });
    manifest(&member, json!({"name":"a\u{85}x","scripts":scripts}));
    let expected = json!({
        "hi^?": "echo test^E \u{7}\r\nx",
        "more": "echo https://user:***@example.org/repo"
    });
    let workspace = json!({"a^Ex":expected});
    assert_eq!(
        output(root, &["run", "--workspaces", "--json"]),
        format!("{workspace:#}\n")
    );
    assert_eq!(
        output(root, &["run", "--workspaces", "--parseable"]),
        "a^Ex:hi^?:echo test^E ^G\nx\na^Ex:more:echo https://user:***@example.org/repo\n"
    );
    manifest(root, json!({"name":"root","scripts":scripts}));
    assert_eq!(output(root, &["run", "--json"]), format!("{expected:#}\n"));
    manifest(root, json!({"scripts":{"0":"a\u{7f}","2":"b\u{85}"}}));
    assert_eq!(
        output(root, &["run", "--json"]),
        "[\n  \"a^?\",\n  null,\n  \"b^E\"\n]\n"
    );
}

// Keep the caret representation of STRING TERMINATOR parseable even
// when the next character is the closing JSON quote.
#[test]
fn script_json_escapes_the_caret_backslash() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    manifest(root, json!({"scripts":{"build":"echo\u{9c}"}}));
    let out = output(root, &["run", "--json"]);
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["build"], "echo^\\");
}

// npm/cli 7acc3775 lib/commands/run.js #list and #run. The default empty
// scripts object applies to an absent field, but not to explicit null.
#[test]
fn null_scripts_fail_before_silent_listing_or_if_present() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"demo","scripts":null}));
    let summary = "Cannot convert undefined or null to object";
    for args in [&["run"][..], &["test", "--if-present"], &["run", "check"]] {
        assert!(failure(root, args).contains(summary), "{args:?}");
    }
    for event in ["env", "restart"] {
        let expected = format!("Cannot read properties of null (reading '{event}')");
        assert!(failure(root, &["run", event]).contains(&expected));
    }
    let out = command(root).args(["run", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["summary"], summary);
    let silent = command(root).args(["run", "--silent"]).output().unwrap();
    assert_eq!(silent.status.code(), Some(1));
    assert!(silent.stdout.is_empty());
    assert!(silent.stderr.is_empty());
    manifest(root, json!({"name":"demo"}));
    assert!(output(root, &["test", "--if-present"]).is_empty());
}

// Extend test/lib/commands/run.js "failed workspace run with succeeded
// runs". A null scripts object fails inside #run and the next member runs.
#[test]
fn null_scripts_do_not_abort_later_workspace_events() {
    let tmp = workspaces();
    let root = tmp.path();
    manifest(
        &root.join("packages/a"),
        json!({"name":"a","version":"1.0.0","scripts":null}),
    );
    let out = command(root)
        .args(["run", "glorp", "--workspaces", "--if-present"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(errors.contains("workspace a@1.0.0"), "{errors}");
    assert!(errors.contains("Cannot convert undefined or null to object"));
    assert!(String::from_utf8_lossy(&out.stdout).contains("b doing the glerp glop"));
}

// npm/cli 7acc3775 test/lib/commands/run.js "list scripts", no args.
// lib/commands/run.js #list renders _id || name, including names from
// a raw unversioned manifest that npm has not validated for publication.
#[test]
fn list_scripts_coerces_the_unversioned_name_like_chalk() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (name, label) in [
        (Value::Null, "null"),
        (json!(false), "false"),
        (json!(0), "0"),
        (json!(42), "42"),
        (json!(["a", null, "b"]), "a,,b"),
        (json!({"key":"name"}), "[object Object]"),
    ] {
        let pkg = json!({"name":name,"scripts":{"test":"echo test"}});
        manifest(root, pkg);
        let text = output(root, &["run", "--no-color"]);
        let title = format!("Lifecycle scripts included in {label}:");
        assert_eq!(text, format!("{title}\n  test\n    echo test\n"));
    }
}
