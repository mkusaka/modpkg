use std::{fs, process::Command};
#[test]
fn pre_main_post_and_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"),r#"{"scripts":{"pretest":"node step.js","test":"node step.js","posttest":"node step.js","fail":"node -e \"process.exit(17)\""}} "#).unwrap();
    fs::write(
        dir.path().join("step.js"),
        r#"console.log(process.env.npm_lifecycle_event, JSON.stringify(process.argv.slice(2)))"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap()
    };
    let result = invoke(&["test", "--silent", "--", "--json", "one two"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["pretest []", "test [\"--json\",\"one two\"]", "posttest []"]
    );
    assert_eq!(invoke(&["run", "fail"]).status.code(), Some(17));
    assert!(invoke(&["run", "missing", "--if-present"]).status.success());
    assert!(!invoke(&["run", "missing"]).status.success());
}

// @npmcli/config/test/set-envs and run-script package environment.
#[test]
fn workspace_environment_and_config_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let workspace = root.join("packages/app");
    fs::create_dir_all(&workspace).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "ignore-scripts=true\nif-present=true\n//example.invalid/:_authToken=private-fixture\n",
    )
    .unwrap();
    fs::write(workspace.join("package.json"),r#"{"name":"app","version":"1.2.3","config":{"nested":{"list":[false,"value"]}},"scripts":{"pretest":"exit 9","test":"node step.cjs"}}"#).unwrap();
    fs::write(
        workspace.join("step.cjs"),
        r#"
const env = process.env
console.log(JSON.stringify({
  command: env.npm_command, event: env.npm_lifecycle_event, script: env.npm_lifecycle_script,
  name: env.npm_package_name, val: env.npm_package_config_nested_list_1,
  init: env.INIT_CWD, prefix: env.npm_config_local_prefix, file: env.npm_package_json,
  node: env.NODE === env.npm_node_execpath && !!env.NODE, exe: env.npm_execpath,
  ignore: env.npm_config_ignore_scripts,
  credentials: Object.values(env).includes("private-fixture"), args: process.argv.slice(2)
}))
"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .current_dir(root)
            .output()
            .unwrap()
    };
    let out = run(&[
        "test",
        "-w",
        "app",
        "-s",
        "--",
        "-w",
        "not a workspace",
        "--json",
    ]);
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["command"], "test");
    assert_eq!(v["event"], "test");
    assert_eq!(v["script"], "node step.cjs");
    assert_eq!(v["ignore"], "true");
    assert_eq!(v["name"], "app");
    assert_eq!(v["val"], "value");
    assert_eq!(v["credentials"], false);
    assert_eq!(v["node"], true);
    assert_eq!(
        v["args"],
        serde_json::json!(["-w", "not a workspace", "--json"])
    );
    for (key, path) in [
        ("init", root.to_owned()),
        ("prefix", root.to_owned()),
        ("file", workspace.join("package.json")),
        ("exe", env!("CARGO_BIN_EXE_mod").into()),
    ] {
        assert_eq!(
            fs::canonicalize(v[key].as_str().unwrap()).unwrap(),
            fs::canonicalize(path).unwrap()
        );
    }
    assert_eq!(
        run(&["test", "-w", "app", "-s", "--no-ignore-scripts"])
            .status
            .code(),
        Some(9)
    );
    assert!(run(&["run", "missing", "-w", "app"]).status.success());
    assert!(
        !run(&["run", "missing", "-w", "app", "--if-present=false"])
            .status
            .success()
    );
}

// npm/cli test/lib/base-cmd.js checkDevEngines.
#[test]
fn checks_dev_engines_before_running_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let invoke = |engines: serde_json::Value, args: &[&str]| {
        let pkg = serde_json::json!({"name":"example","scripts":{"test":"echo ran"},"devEngines":engines});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    let incompatible = serde_json::json!({"packageManager":{"name":"npm","version":"<1.0.0"}});
    let blocked = invoke(incompatible.clone(), &["test"]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("EBADDEVENGINES"));
    assert!(blocked.stdout.is_empty());
    for scope in ["--global", "--location=global"] {
        let out = invoke(incompatible.clone(), &[scope, "test", "--silent"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ran");
        assert!(out.stderr.is_empty());
    }
    let local = invoke(incompatible.clone(), &["-g", "test", "--local"]);
    assert!(!local.status.success());
    assert!(String::from_utf8_lossy(&local.stderr).contains("EBADDEVENGINES"));
    assert!(local.stdout.is_empty());
    let forced = invoke(incompatible, &["--force", "test"]);
    assert!(forced.status.success(), "{forced:?}");
    assert!(String::from_utf8_lossy(&forced.stderr).contains("EBADDEVENGINES"));
    for policy in ["warn", "ignore"] {
        let out = invoke(
            serde_json::json!({"runtime":{"name":"other","onFail":policy}}),
            &["test"],
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"),
            policy == "warn"
        );
    }
    let good = invoke(
        serde_json::json!({"packageManager":{"name":"npm","version":"^12"},"runtime":{"name":"node","version":">=8"}}),
        &["test", "-s"],
    );
    assert!(good.status.success(), "{good:?}");
    assert_eq!(String::from_utf8_lossy(&good.stdout).trim(), "ran");
}

#[test]
fn workspace_validation_uses_root_dev_engines() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","devEngines":{"cpu":{"name":"impossible"}},"workspaces":["app"]}"#,
    )
    .unwrap();
    fs::create_dir(root.join("app")).unwrap();
    fs::write(
        root.join("app/package.json"),
        r#"{"name":"app","scripts":{"test":"echo ran"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["test", "-w", "app"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"));

    // npm/cli 7acc3775 npm.js checks the owner before execWorkspaces
    // calls setWorkspaces, including selectors supplied through npmrc.
    for command in ["run", "test"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([command, "--workspace=missing", "--json"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EBADDEVENGINES");
    }
    fs::write(root.join(".npmrc"), "workspace=missing\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "test", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EBADDEVENGINES");
}

#[test]
fn prefix_changes_project_without_consuming_child_options_or_init_cwd() {
    use serde_json::{Value, json};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("project");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"example","scripts":{"test":"node show.cjs"},"bin":{"show":"show.cjs"}}"#,
    )
    .unwrap();
    fs::write(dir.join("show.cjs"),r#"console.log(JSON.stringify([process.cwd(), process.env.INIT_CWD, process.env.npm_config_local_prefix, process.argv.slice(2)]))"#).unwrap();
    for args in [
        // npm/cli 7acc3775 nopt clean() trims CLI paths before the
        // invocation directory changes. Child arguments remain untouched.
        vec!["--prefix", "project", "t", "-s", "--"],
        vec!["--prefix", "  \u{feff}project\t", "t", "-s", "--"],
        vec!["run", "test", "--prefix= project ", "-s", "--"],
        vec!["run", "test", "--prefix=project", "-s", "--"],
        vec!["--prefix=project", "exec", "--", "show"],
        vec!["exec", "--prefix", "project", "--", "show"],
        vec!["x", "--prefix=project", "--", "show"],
        vec!["x", "--prefix=project", "show"],
    ] {
        let forwarded = [
            "--prefix",
            "missing dir",
            "--global",
            "--prefix=elsewhere",
            "--json",
            "--workspace",
            "ignored",
        ];
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(temp.path())
            .args(&args)
            .args(forwarded)
            .output()
            .unwrap();
        if !args.contains(&"--") {
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap(),
                json!({"error":{"summary":"Workspaces not supported for global packages","detail":""}})
            );
            continue;
        }
        assert!(out.status.success(), "{args:?}: {out:?}");
        let observed: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(observed[3], json!(forwarded), "{args:?}");
        let cwd = if args.iter().any(|arg| matches!(*arg, "x" | "exec")) {
            temp.path()
        } else {
            dir.as_path()
        };
        for (i, expected) in [cwd, temp.path(), dir.as_path()].iter().enumerate() {
            assert_eq!(
                fs::canonicalize(observed[i].as_str().unwrap()).unwrap(),
                fs::canonicalize(expected).unwrap()
            );
        }
    }
}

#[test]
fn run_omit_dev_reaches_each_hook_unless_dev_is_included() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let manifest = serde_json::json!({
        "name":"fixture",
        "scripts":{"prebuild":"node log.cjs","build":"node log.cjs","postbuild":"node log.cjs"}
    });
    fs::write(path.join("package.json"), manifest.to_string()).unwrap();
    fs::write(
        path.join("log.cjs"),
        r#"const e = process.env
require('node:fs').appendFileSync('events', [e.npm_lifecycle_event, e.NODE_ENV, ...process.argv.slice(2)].join(':') + '\n')
"#,
    )
    .unwrap();
    let events = path.join("events");
    let check = |args: &[&str], mode: &str| {
        fs::write(&events, "").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(path)
            .env("NODE_ENV", "development")
            .env_remove("npm_config_omit")
            .env_remove("npm_config_include")
            .args(args)
            .args(["--silent", "--", "--omit=dev"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            fs::read_to_string(&events).unwrap(),
            format!("prebuild:{mode}\nbuild:{mode}:--omit=dev\npostbuild:{mode}\n")
        );
    };
    check(
        &["--omit", "dev", "run", "build", "--omit=peer"],
        "production",
    );
    check(
        &["run", "build", "--include=dev", "--omit=dev"],
        "development",
    );
    check(
        &["run", "--omit=dev", "build", "--include", "dev"],
        "development",
    );
    check(&["run", "build", "--omit=optional"], "development");
    check(&["run", "build", "--omit=\u{feff}dev"], "production");
    check(&["run", "build", "--omit=\u{85}dev"], "development");
    check(&["--production", "run", "build"], "production");
    check(&["run", "build", "--only=prod"], "production");
    check(&["run", "build", "--omit=dev", "--dev"], "development");
}

#[test]
fn invalid_dependency_type_warns_without_losing_valid_values_or_exposing_secrets() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"check":"node -p process.env.NODE_ENV"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("NODE_ENV", "development")
        .args([
            "run",
            "check",
            "--omit=dev",
            "--omit=private-value",
            "--loglevel=warn",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "production");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("invalid config omit=(protected)"));
    assert!(!err.contains("private-value"));
}

// npm/cli 7acc3775 test/lib/commands/run.js "node-gyp config" with
// node_modules/nopt/lib/type-defs.js validatePath resolving an empty string.
#[test]
fn empty_path_operands_use_cwd_and_leave_script_arguments_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"show":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        "console.log(process.env.npm_config_node_gyp); console.log(process.argv[2])",
    )
    .unwrap();
    for args in [
        &["--prefix", "", "run", "--node-gyp", ""][..],
        &["run", "--prefix=", "--node-gyp="],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--silent", "show", "--", "--prefix="])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let mut lines = stdout.lines();
        let gyp = std::path::Path::new(lines.next().unwrap());
        assert!(gyp.is_absolute());
        assert_eq!(gyp.canonicalize().unwrap(), root.canonicalize().unwrap());
        assert_eq!(lines.next(), Some("--prefix="));
    }
}

// npm/cli 7acc3775 test/lib/commands/run.js "node-gyp config" and
// workspaces/config/lib/parse-field.js path resolution uses the caller cwd.
#[test]
fn relative_node_gyp_is_bound_before_run_prefix_and_child_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    fs::write(
        app.join("package.json"),
        r#"{"scripts":{"show":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        app.join("show.cjs"),
        "console.log(process.env.npm_config_node_gyp); console.log(process.argv[2])",
    )
    .unwrap();
    for flags in [
        &["--node-gyp", "custom.js"][..],
        &["--node-gyp=custom.js"],
        &["--node-gyp=\u{feff}custom.js\u{feff}"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--prefix", "app", "run", "--silent"])
            .args(flags)
            .args(["show", "--", "--node-gyp=child.js"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let mut lines = stdout.lines();
        let gyp = std::path::Path::new(lines.next().unwrap());
        assert_eq!(gyp.file_name().unwrap(), "custom.js");
        let parent = gyp.parent().unwrap().canonicalize().unwrap();
        assert_eq!(parent, root.canonicalize().unwrap());
        assert_eq!(lines.next(), Some("--node-gyp=child.js"));
    }
}

#[test]
fn explicit_run_config_sets_hook_policy_before_changing_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    fs::write(
        app.join("package.json"),
        r#"{"scripts":{"pretest":"echo before","test":"echo main","posttest":"echo after"}}"#,
    )
    .unwrap();
    let user = "ignore-scripts=true\nif-present=true\n";
    fs::write(root.join("start"), user).unwrap();
    fs::write(root.join("stop"), "ignore-scripts=false\n").unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--userconfig", "start", "--prefix", "app"])
            .args(args)
            .args(["--globalconfig", "stop", "--silent"])
            .output()
            .unwrap()
    };
    let out = invoke(&["test"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "main");
    assert!(invoke(&["run", "missing"]).status.success());
    let missing = invoke(&["run", "missing", "--no-if-present"]);
    assert!(!missing.status.success(), "{missing:?}");
    let out = invoke(&["test", "--no-ignore-scripts"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
        "before\nmain\nafter\n"
    );
}

#[test]
fn lifecycle_aliases_validate_unknown_flags_before_running_project_code() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        serde_json::json!({"scripts":{
            "test":"node hook.cjs", "start":"node hook.cjs",
            "stop":"node hook.cjs", "restart":"node hook.cjs"
        }})
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("hook.cjs"),
        "require('fs').writeFileSync('marker', process.argv[2] || 'ran')",
    )
    .unwrap();
    let flag = "--unknown-cli-demo=opaque";
    for alias in ["test", "t", "tst", "start", "stop", "restart"] {
        for args in [[alias, flag], [flag, alias]] {
            let output = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(["--silent", "--json"])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
            let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report["error"]["code"], "EUNKNOWNCONFIG");
            assert!(!report.to_string().contains("opaque"));
            assert!(!root.join("marker").exists());
        }
    }
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["tst", "--silent", "--", flag])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(root.join("marker")).unwrap(), flag);
}

#[test]
fn unmatched_workspace_filter_can_select_only_the_configured_script_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("child")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","workspaces":["child"],"scripts":{"build":"root-build"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("child/package.json"),
        r#"{"name":"child","scripts":{"build":"member-build"}}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "include-workspace-root=true\n").unwrap();
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "--json", "-w", "missing"])
            .args(extra)
            .output()
            .unwrap()
    };
    let out = run(&[]);
    assert!(out.status.success(), "{out:?}");
    let scripts: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        scripts,
        serde_json::json!({"project":{"build":"root-build"}})
    );
    let out = run(&["--no-include-workspace-root"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["error"]["summary"],
        "No workspaces found:\n  --workspace=missing"
    );
}

// npm/cli 7acc3775 lib/commands/run.js #list and lib/utils/format.js
// normalize CRLF after joining the script entries into one block.
#[test]
fn parseable_script_listing_preserves_inner_spacing_and_trims_the_block() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"name":"demo","scripts":{"  build":"first  \r","test":"  last\r\nline \t"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args(["run", "--parseable"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout.as_slice(), b"build:first  \ntest:  last\nline\n");
}

#[test]
fn lifecycle_string_values_do_not_consume_the_command_or_child_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","scripts":{"test":"node hook.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("hook.cjs"),
        r#"const env = process.env
console.log(JSON.stringify([env.npm_config_tag, env.npm_config_save_prefix, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("npm_config_tag", "previous")
        .env("npm_config_save_prefix", "old")
        .args([
            "--tag",
            "start",
            "tst",
            "--save-prefix=~",
            "--silent",
            "--",
            "--tag",
            "child",
            "--save-prefix=",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let values: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        values,
        serde_json::json!(["start", "~", "--tag", "child", "--save-prefix="])
    );
}

#[test]
fn missing_workspace_arguments_report_nopt_selectors_before_running_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","scripts":{"test":"node hook.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("hook.cjs"),
        "require('fs').writeFileSync('marker', 'ran')",
    )
    .unwrap();
    for (flags, selector) in [
        (&["-w"][..], "true"),
        (&["-w", "--if-present"][..], "--if-present"),
        (&["--workspace="][..], ""),
        (&["--workspace=\u{feff} app \t"][..], "app"),
        (&["-w", "  app  "][..], "app"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["test", "--silent", "--json"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{flags:?}: {out:?}");
        assert!(out.stderr.is_empty());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            report["error"]["summary"],
            format!("No workspaces found:\n  --workspace={selector}")
        );
        assert!(!root.join("marker").exists());
    }
}

#[test]
fn direct_lifecycle_failures_report_numeric_json_but_workspace_failures_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["child"],"scripts":{"test":"node fail.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"child","scripts":{"test":"node fail.cjs"}}"#,
    )
    .unwrap();
    for dir in [root, child.as_path()] {
        fs::write(dir.join("fail.cjs"), "process.exit(7)").unwrap();
    }
    for args in [
        &["run", "test"][..],
        &["t"][..],
        &["tst", "-w", "child"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--silent", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(7), "{args:?}: {out:?}");
        assert!(out.stderr.is_empty());
        if args.contains(&"-w") {
            assert!(out.stdout.is_empty());
        } else {
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                report,
                serde_json::json!({"error":{"code":7,"summary":"","detail":""}})
            );
        }
    }
}

#[test]
fn global_lifecycle_switches_preserve_local_script_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"local","scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_package_name, e.npm_config_global, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    for (args, global) in [
        (vec!["-g", "t"], Some("true")),
        (vec!["--global", "true", "tst", "--local"], None),
        (vec!["--local", "run", "test", "--global"], Some("true")),
        (vec!["-g", "test", "--no-global"], None),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env_remove("npm_config_global")
            .args(["--prefix", "project", "--silent"])
            .args(&args)
            .args(["--", "--global", "--workspaces", "-w", "child"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!(["local", global, "--global", "--workspaces", "-w", "child"]),
        );
    }
}

#[test]
fn workspace_lifecycle_uses_the_effective_location_before_launching() {
    let root = tempfile::tempdir().unwrap();
    let child = root.path().join("child");
    fs::create_dir(&child).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"root","workspaces":["child"]}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"child","scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("probe.cjs"),
        "require('fs').writeFileSync('marker', process.env.npm_config_location)",
    )
    .unwrap();
    let invoke = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(["-L", "global", "t", "-w", "child", "--json", "--silent"])
            .args(flags)
            .output()
            .unwrap()
    };
    let out = invoke(&["--local"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["error"]["summary"],
        "Workspaces not supported for global packages"
    );
    assert!(!child.join("marker").exists());
    let out = invoke(&["--location=project"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fs::read_to_string(child.join("marker")).unwrap(), "project");
}

#[test]
fn colored_script_listings_close_and_restore_each_line() {
    let root = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "name": "project",
        "scripts": {"test": "one\r\ntwo\nthree\u{1b}[22mfour"}
    });
    fs::write(root.path().join("package.json"), pkg.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .args(["run", "--color=always"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8(out.stdout).unwrap().ends_with(concat!(
        "  test\n    \x1b[2mone\x1b[22m\n",
        "\x1b[2mtwo\x1b[22m\n",
        "\x1b[2mthree\x1b[22m\x1b[2mfour\x1b[22m\n",
    )));
}

#[test]
fn typed_lifecycle_booleans_preserve_child_options() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_all, e.npm_config_format_package_lock,
  e.npm_config_omit_lockfile_registry_resolved, e.npm_config_timing, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("npm_config_cache", dir.path().join("cache"))
        .args([
            "--no-format-package-lock",
            "true",
            "t",
            "--silent",
            "-a",
            "--timing",
            "true",
            "--omit-lockfile-registry-resolved",
            "true",
            "--",
            "--no-all",
            "--progress",
            "--no-timing",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!(["true", "", "true", "true", "--no-all", "--progress", "--no-timing"])
    );
}

// npm/cli 7acc3775 workspaces/config/test/set-envs.js "boolean edition"
// across owner scripts, direct runs, and exec calls.
#[test]
fn explicit_init_private_is_available_to_script_children() {
    let direct = ["run", "show", "--init-private", "--", "--no-init-private"];
    for args in [
        &direct[..],
        &["exec", "--init-private", "true", "--call=node show.cjs"],
        &["install", "--offline", "--init-private=true"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","scripts":{"show":"node show.cjs","preinstall":"node show.cjs"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("show.cjs"),
            r#"const values = [process.env.npm_config_init_private, ...process.argv.slice(2)]
require('fs').writeFileSync('observed', JSON.stringify(values))"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let data = fs::read_to_string(root.join("observed")).unwrap();
        let expected = if args[0] == "run" {
            r#"["true","--no-init-private"]"#
        } else {
            r#"["true"]"#
        };
        assert_eq!(data, expected, "{args:?}");
    }
}

// npm/cli 7acc3775 test/lib/commands/run.js "run silent", with nullable
// booleans from workspaces/config/lib/definitions/definitions.js.
#[test]
fn nullable_run_flags_consume_null_only_before_the_separator() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"scripts":{"check":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("probe.cjs"),
        "process.stdout.write(JSON.stringify(process.argv.slice(2)))",
    )
    .unwrap();
    for flag in ["--yes", "--no-yes", "--production", "--optional"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["run", "--silent", flag, "null", "check", "--", flag, "null"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{flag} {out:?}");
        let args: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(args, [flag, "null"]);
    }
}

#[test]
fn typed_script_choices_do_not_become_commands_or_forwarded_arguments() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_audit_level, e.npm_config_install_strategy,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args([
            "--audit-level",
            "info",
            "t",
            "--silent",
            "--install-strategy=nested",
            "--audit-level=high",
            "--",
            "--install-strategy",
            "hoisted",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!(["high", "nested", "--install-strategy", "hoisted"])
    );
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js and
// lib/commands/run.js consume release selectors before dispatching scripts.
#[test]
fn release_selectors_stay_out_of_script_arguments_and_environment() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_min_release_age, e.npm_config_min_release_age_exclude,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    for command in ["run", "test"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(dir.path())
            .env_remove("npm_config_min_release_age")
            .env_remove("npm_config_min_release_age_exclude")
            .args(["--before", "2022-01-01", command, "--silent"]);
        if command == "run" {
            cmd.arg("test");
        }
        let out = cmd
            .args([
                "--min-release-age",
                "2",
                "--min-release-age-exclude",
                "run",
                "--min-release-age-exclude=@org/*",
                "--",
                "--before",
                "literal",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!([null, null, "--before", "literal"])
        );
    }
}

#[test]
fn global_workspace_errors_precede_script_prefix_lookup() {
    let dir = tempfile::tempdir().unwrap();
    for scope in ["--global", "--location=global"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args([
                "run",
                "--workspaces",
                "--audit=false",
                "--no-fund",
                "--fetch-retries=0",
                "--registry",
                "https://registry.example.invalid/",
                "--cache",
                "cache",
                "--ignore-scripts",
                scope,
                "--prefix",
                "missing",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains("Workspaces not supported for global packages"));
        assert!(!dir.path().join("missing").exists());
    }
}

#[test]
fn numeric_script_config_keeps_forwarded_flags_and_rejects_ambiguous_values() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        r#"const e = process.env
require('fs').writeFileSync('marker', 'ran')
console.log(JSON.stringify([e.npm_config_maxsockets, e.npm_config_fetch_retries,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env_remove("npm_config_fetch_retries")
            .args(args)
            .output()
            .unwrap()
    };
    let out = invoke(&["test", "--maxsockets", "--ignore-scripts"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(!dir.path().join("marker").exists());
    let out = invoke(&[
        "--maxsockets",
        "4",
        "t",
        "--silent",
        "--fetch-retries=0",
        "--",
        "--fetch-retries",
        "3",
    ]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!(["4", "0", "--fetch-retries", "3"])
    );
    // npm/cli 7acc3775 workspaces/config/lib/set-envs.js envVal and
    // sameConfigValue stringify numbers and compare the parsed defaults.
    let out = invoke(&["t", "-s", "--maxsockets=12e2", "--fetch-retries=2e0"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!(["1200", null])
    );
}

#[test]
fn lifecycle_registry_exports_only_explicit_public_origins() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        "console.log(process.env.npm_config_registry === undefined ? 'absent' : 'present')",
    )
    .unwrap();
    fs::write(
        dir.path().join(".npmrc"),
        "registry=https://project.example.invalid/\n",
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env_remove("npm_config_registry")
            .args(["test", "--silent"])
            .args(args)
            .output()
            .unwrap()
    };
    let local = invoke(&["--registry", "http://127.0.0.1:43210/"]);
    assert!(local.status.success(), "{local:?}");
    assert_eq!(String::from_utf8_lossy(&local.stdout).trim(), "present");
    for args in [
        vec![],
        vec!["--registry=https://user:placeholder@registry.example.invalid/"],
        vec!["--registry=https://registry.example.invalid/path/../"],
        vec!["--registry=https://registry.example.invalid/?key=placeholder"],
        vec!["--registry=https://registry.example.invalid/#placeholder"],
    ] {
        let out = invoke(&args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "absent");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("placeholder"));
    }
    let missing = invoke(&["--registry", "--ignore-scripts"]);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
}

#[test]
fn implicit_restart_reads_if_present_below_the_cli_layer() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"stop":"echo stopped"}}"#,
    )
    .unwrap();
    let invoke = |arg: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env_remove("npm_config_if_present")
            .args(["restart", "--silent", arg])
            .output()
            .unwrap()
    };
    let required = invoke("--if-present");
    assert_eq!(required.status.code(), Some(1), "{required:?}");
    assert_eq!(String::from_utf8_lossy(&required.stdout).trim(), "stopped");
    assert!(required.stderr.is_empty());
    fs::write(dir.path().join(".npmrc"), "if-present=true\n").unwrap();
    let optional = invoke("--no-if-present");
    assert!(optional.status.success(), "{optional:?}");
    assert_eq!(optional.stdout, required.stdout);
    assert!(optional.stderr.is_empty());
}

#[test]
fn listing_checks_the_launching_runtime_even_without_node_on_path() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"devEngines":{"runtime":{"name":"node","version":"^432"}},"scripts":{"test":"echo ok"}}"#,
    )
    .unwrap();
    let invoke = |version: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("PATH", dir.path())
            .env("MODPKG_LAUNCHER_NODE_VERSION", version)
            .args(["run", "--json"])
            .output()
            .unwrap()
    };
    let valid = invoke("v432.1.0");
    assert!(valid.status.success(), "{valid:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&valid.stdout).unwrap(),
        serde_json::json!({"test": "echo ok"})
    );
    let incompatible = invoke("v431.0.0");
    assert!(!incompatible.status.success(), "{incompatible:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&incompatible.stdout).unwrap()["error"]["code"],
        "EBADDEVENGINES"
    );
}

#[cfg(unix)]
#[test]
fn native_runtime_probe_omits_node_options_and_only_runs_when_needed() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let probe = path.join("node");
    fs::write(
        &probe,
        "#!/bin/sh\necho probe >> calls\ntest -z \"$NODE_OPTIONS\" || exit 1\necho v20.12.1\n",
    )
    .unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        path.join("package.json"),
        r#"{"devEngines":{"runtime":{"name":"node","version":"^20"}}}"#,
    )
    .unwrap();
    let invoke = |version: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(path)
            .env("PATH", path)
            .env("NODE_OPTIONS", "--no-warnings")
            .env_remove("MODPKG_LAUNCHER_NODE_VERSION")
            .args(["run", "--json"]);
        if let Some(v) = version {
            cmd.env("MODPKG_LAUNCHER_NODE_VERSION", v);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    invoke(Some("v20.12.1"));
    assert!(!path.join("calls").exists());
    invoke(None);
    assert_eq!(fs::read_to_string(path.join("calls")).unwrap(), "probe\n");
}

// npm/cli 7acc3775 test/lib/commands/run.js "list scripts" and
// node_modules/@npmcli/package-json/lib/normalize.js sparse script entries.
#[test]
fn array_scripts_keep_indices_for_listing_json_and_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    let original = r#"{"scripts":[false,"echo first",{},"echo third",null]}"#;
    fs::write(&manifest, original).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .arg("run")
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["--parseable"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"1:echo first\n3:echo third\n");
    let out = run(&["--json"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!([null, "echo first", null, "echo third", null])
    );
    let out = run(&["3", "--silent"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "third");
    assert!(!run(&["2"]).status.success());
    // npm/cli@7acc3775 run.js #run checks own properties, including
    // length. run-script-pkg.js logs the event before cmd.trim().
    let out = run(&["length", "--if-present", "--no-color", "--loglevel=notice"]);
    assert!(!out.status.success(), "{out:?}");
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("mod notice run length"), "{log}");
    assert!(log.contains("cmd.trim is not a function"), "{log}");
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    fs::write(&manifest, r#"{"scripts":[]}"#).unwrap();
    let out = run(&["length", "--silent"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");

    fs::write(&manifest, r#"{"name":"root","workspaces":["member"]}"#).unwrap();
    fs::create_dir(root.join("member")).unwrap();
    fs::write(
        root.join("member/package.json"),
        r#"{"name":"member","scripts":["echo member",false]}"#,
    )
    .unwrap();
    let out = run(&["--workspaces", "--json"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!({"member": ["echo member", null]})
    );
}

#[test]
fn script_listings_follow_javascript_array_index_order_without_rewriting_the_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("package.json");
    let original =
        r#"{"scripts":{"01":"a","10":"b","4294967295":"c","2":"d","0":"e","4294967294":"f"}}"#;
    fs::write(&pkg, original).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["run", "--parseable"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        out.stdout.as_slice(),
        b"0:e\n2:d\n10:b\n4294967294:f\n01:a\n4294967295:c\n"
    );
    assert_eq!(fs::read_to_string(pkg).unwrap(), original);
}

#[test]
fn zero_script_key_projects_an_array_without_allocating_huge_holes() {
    let dir = tempfile::tempdir().unwrap();
    let run = |scripts: &str| {
        fs::write(
            dir.path().join("package.json"),
            format!(r#"{{"scripts":{scripts}}}"#),
        )
        .unwrap();
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["run", "--json"])
            .output()
            .unwrap()
    };
    let out = run(r#"{"2":"third","0":"first","other":"ignored"}"#);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"[\n  \"first\",\n  null,\n  \"third\"\n]\n");
    // npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a
    // lib/utils/display.js getArrayOrObject uses Object.assign([], ...items).
    for (length, expected) in [
        ("2.0", r#"["first",null]"#),
        ("0x03", r#"["first",null,"third"]"#),
        ("1e0", r#"["first"]"#),
        ("0b10", r#"["first",null]"#),
        ("-0", "[]"),
    ] {
        let scripts = format!(r#"{{"0":"first","2":"third","length":"{length}"}}"#);
        let out = run(&scripts);
        assert!(out.status.success(), "{length}: {out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
    }
    for length in ["2.5", "-1", "4294967296", "Infinity"] {
        let out = run(&format!(r#"{{"0":"first","length":"{length}"}}"#));
        assert!(!out.status.success(), "{length}: {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["summary"], "Invalid array length");
    }
    let out = run(r#"{"0":"zero","4294967294":"last"}"#);
    assert!(!out.status.success());
    assert!(out.stdout.len() < 1024);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("Invalid string length"),
        "{out:?}"
    );
}
#[test]
fn dev_engine_failures_match_npm_summary_and_object_detail() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"devEngines":{"packageManager":{"name":"npm","version":"<1"}}}"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .arg("run")
            .args(args)
            .output()
            .unwrap()
    };
    let summary = concat!(
        "The developer of this package has specified the following through devEngines\n",
        "Invalid devEngines.packageManager\n",
        "Invalid semver version \"<1\" does not match \"12.2.3\" for \"packageManager\""
    );
    let out = invoke(&["--json", "--silent"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        serde_json::json!({"error":{
            "code":"EBADDEVENGINES","summary":summary,"detail":"[object Object]"
        }})
    );
    let out = invoke(&["--force", "--loglevel=warn"]);
    assert!(out.status.success(), "{out:?}");
    let warnings = String::from_utf8(out.stderr).unwrap();
    let prefix = "mod warn EBADDEVENGINES   ";
    assert!(warnings.contains(&format!(
        "{prefix}current: {{ name: 'npm', version: '12.2.3' }},"
    )));
    assert!(warnings.contains(&format!(
        "{prefix}required: {{ name: 'npm', version: '<1' }}"
    )));
}

#[test]
fn dev_engine_warnings_precede_forced_errors_and_include_the_runtime_version() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "devEngines": {
            "packageManager": {"name":"npm", "version":"<1"},
            "runtime": {"name":"other", "onFail":"warn"}
        }
    });
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("MODPKG_LAUNCHER_NODE_VERSION", "v22.13.1")
        .args(["run", "--force", "--loglevel=warn"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warnings = String::from_utf8(out.stderr).unwrap();
    assert_eq!(warnings.matches("The developer of this package").count(), 1);
    let warning = warnings.find("Invalid devEngines.runtime").unwrap();
    let forced = warnings.find("Invalid devEngines.packageManager").unwrap();
    assert!(warning < forced);
    assert!(warnings.contains("current: { name: 'node', version: 'v22.13.1' }"));
}

#[test]
fn implicit_restart_reloads_stop_and_start_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"prerestart":"node update.cjs","stop":"exit 7","start":"exit 8","postrestart":"node update.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("update.cjs"),
        r#"const fs = require('fs')
const pkg = JSON.parse(fs.readFileSync('package.json'))
const event = process.env.npm_lifecycle_event
fs.appendFileSync('events', event + '\n')
if (event === 'prerestart') pkg.scripts.stop = 'node update.cjs'
if (event === 'stop') pkg.scripts.start = 'node update.cjs'
pkg.scripts.postrestart = 'exit 9'
fs.writeFileSync('package.json', JSON.stringify(pkg))
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["restart", "--silent", "--offline", "--no-ignore-scripts"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read_to_string(root.join("events")).unwrap(),
        "prerestart\nstop\nstart\npostrestart\n"
    );
}

#[test]
fn implicit_start_checks_dev_engines_written_by_stop() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"stop":"node update.cjs","start":"echo started > marker"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("update.cjs"),
        r#"const fs = require('fs')
const pkg = JSON.parse(fs.readFileSync('package.json'))
pkg.devEngines = {packageManager: {name: 'npm', version: '<1'}}
fs.writeFileSync('package.json', JSON.stringify(pkg))
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["restart", "--offline", "--no-force", "--no-ignore-scripts"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"));
    assert!(!root.join("marker").exists());
}

#[test]
fn prefixed_restart_preserves_the_invocation_directory_only_for_outer_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    fs::create_dir(&root).unwrap();
    let scripts = ["prerestart", "stop", "start", "postrestart"]
        .map(|event| (event.to_owned(), serde_json::json!("node cwd.cjs")))
        .into_iter()
        .collect::<serde_json::Map<_, _>>();
    fs::write(
        root.join("package.json"),
        serde_json::json!({"scripts": scripts}).to_string(),
    )
    .unwrap();
    fs::write(
        root.join("cwd.cjs"),
        r#"const cwd = require('path').relative(process.cwd(), process.env.INIT_CWD)
console.log(process.env.npm_lifecycle_event + ':' + cwd)"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["--prefix", "app", "restart", "--silent", "--offline"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        ["prerestart:..", "stop:", "start:", "postrestart:.."]
    );
}

#[test]
fn implicit_restart_reports_native_commands_with_separate_notice_histories() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"demo","version":"1.2.3","scripts":{"stop":"echo shared","start":"echo shared"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["restart", "--offline", "--no-color", "--loglevel=notice"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        concat!(
            "mod notice run demo@1.2.3 restart\n",
            "mod notice run mod stop --if-present && mod start\n",
            "mod notice run demo@1.2.3 stop\nmod notice run echo shared\n",
            "mod notice run demo@1.2.3 start\nmod notice run echo shared\n"
        )
    );
}

#[test]
fn implicit_restart_reloads_ignore_scripts_and_if_present_per_child() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = root.join(".npmrc");
    let run = || {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_remove("npm_config_ignore_scripts")
            .env_remove("npm_config_if_present")
            .args(["restart", "--offline", "--silent", "--no-ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    fs::write(&config, "ignore-scripts=true\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{
            "prerestart":"echo before","prestop":"exit 7","stop":"echo stopped",
            "poststop":"exit 8","prestart":"exit 9","start":"echo started",
            "poststart":"exit 10","postrestart":"echo after"
        }}"#,
    )
    .unwrap();
    assert_eq!(
        run().lines().collect::<Vec<_>>(),
        ["before", "stopped", "started", "after"]
    );
    fs::write(&config, "").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"stop":"node update.cjs","postrestart":"echo after"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("update.cjs"),
        r#"require('fs').writeFileSync('.npmrc', 'if-present=true\n')"#,
    )
    .unwrap();
    assert_eq!(run().trim(), "after");
}

#[test]
fn lifecycle_if_present_does_not_hide_a_missing_manifest_or_use_parent_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"echo unexpected > marker"}}"#,
    )
    .unwrap();
    for args in [
        &["test"][..],
        &["start"],
        &["stop"],
        &["restart"],
        &["run", "-w", "missing"],
        &["run", "--workspaces"],
        &["test", "-w", "missing"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--prefix", "empty"])
            .args(args)
            .args(["--if-present", "--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(if cfg!(windows) { -4058 } else { 254 }),
            "{out:?}"
        );
        assert!(out.stderr.is_empty(), "{out:?}");
        let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(response["error"]["code"], "ENOENT");
        let summary = response["error"]["summary"].as_str().unwrap();
        assert!(summary.contains("empty") && summary.contains("package.json"));
        assert!(!root.join("marker").exists());
        assert!(!empty.join("package.json").exists());
    }
}

#[test]
fn script_prefix_never_runs_parent_hooks_when_the_directory_is_absent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"echo unexpected > marker"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["test", "--prefix", "absent", "--silent", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["error"]["code"], "ENOENT");
    let summary = response["error"]["summary"].as_str().unwrap();
    assert!(summary.contains("absent") && summary.contains("package.json"));
    assert!(!root.join("absent").exists());
    assert!(!root.join("marker").exists());
}

#[test]
fn missing_script_shell_returns_spawn_diagnostics_without_the_script() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shell = root.join("missing-shell");
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"echo should-not-run > marker"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["test", "--silent", "--json", "--script-shell"])
        .arg(&shell)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(if cfg!(windows) { -4058 } else { 254 }),
        "{out:?}"
    );
    assert!(out.stderr.is_empty(), "{out:?}");
    let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["error"]["code"], "ENOENT");
    assert_eq!(
        response["error"]["summary"],
        format!("spawn {} ENOENT", shell.display())
    );
    assert!(!response.to_string().contains("should-not-run"));
    assert!(!root.join("marker").exists());
}

#[test]
fn workspace_missing_cli_shell_keeps_processing_and_does_not_emit_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["demo","other"]}"#,
    )
    .unwrap();
    for name in ["demo", "other"] {
        let member = root.join(name);
        fs::create_dir(&member).unwrap();
        fs::write(
            member.join("package.json"),
            serde_json::json!({
                "name":name,"version":"1.0.0","scripts":{"test":"echo ok"}
            })
            .to_string(),
        )
        .unwrap();
    }
    let shell = root.join("missing-shell");
    for silent in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(root)
            .args(["run", "test", "--json", "--script-shell"])
            .arg(&shell);
        if silent {
            command.args(["-w", "demo", "--silent"]);
        } else {
            command.arg("--workspaces");
        }
        let out = command.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(if cfg!(windows) { -4058 } else { 254 }),
            "{out:?}"
        );
        assert!(out.stdout.is_empty(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        if silent {
            assert!(err.is_empty(), "{out:?}");
        } else {
            assert!(err.contains("workspace demo@1.0.0"), "{err}");
            assert!(err.contains("workspace other@1.0.0"), "{err}");
            assert_eq!(err.matches("error code ENOENT").count(), 2);
            assert_eq!(err.matches("notice run echo ok").count(), 1);
            assert!(!err.contains("Log files"), "{err}");
        }
    }
}

#[test]
fn workspace_script_shell_reset_overrides_the_project_and_preserves_child_options() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("demo");
    fs::create_dir(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["demo"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"demo","scripts":{"test":"node event.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        member.join("event.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_script_shell, ...process.argv.slice(2)]))",
    )
    .unwrap();
    fs::write(root.join(".npmrc"), "script-shell=absent-for-test\n").unwrap();
    for flag in [
        "--no-script-shell",
        "--script-shell=",
        "--script-shell=null",
        "--script-shell=false",
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(root)
            .args(["test", "-w", "demo", "--silent", flag]);
        let expected = if flag == "--no-script-shell" {
            r#"[""]"#
        } else {
            command.args(["--", "--script-shell=child"]);
            r#"["","--script-shell=child"]"#
        };
        let out = command.output().unwrap();
        assert!(out.status.success(), "{flag} {out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
    }
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/commands/run.js
// and lib/utils/output-error.js: jsonError uses the loaded config.
#[test]
fn missing_script_uses_npmrc_output_settings_and_honors_cli_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"fixture"}"#).unwrap();
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    let invoke = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_userconfig", root.join("user.npmrc"))
            .env_remove("npm_config_json")
            .env_remove("npm_config_loglevel")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        out
    };
    for (args, script) in [
        (&["run", "xyzzy"][..], "xyzzy"),
        (&["test", "--", "--no-json", "--loglevel=error"][..], "test"),
    ] {
        let out = invoke(args);
        assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
        let summary =
            format!("Missing script: \"{script}\"\n\nTo see a list of scripts, run:\n  mod run");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!({"error":{"summary":summary,"detail":""}})
        );
    }
    let out = invoke(&["run", "xyzzy", "--no-json", "--loglevel=error"]);
    assert!(out.stdout.is_empty(), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("mod error Missing script: \"xyzzy\""), "{err}");
}

// npm/cli@7acc3775 lib/base-cmd.js setWorkspaces and lib/utils/get-workspaces.js.
#[test]
fn prefixed_run_resolves_sibling_filters_from_invocation_before_forwarding() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    for name in ["a", "b"] {
        let member = root.join("packages").join(name);
        fs::create_dir_all(&member).unwrap();
        let pkg = serde_json::json!({"name": name, "scripts": {"show": "node ../../show.cjs"}});
        fs::write(member.join("package.json"), pkg.to_string()).unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        "console.log(process.env.npm_package_name, JSON.stringify(process.argv.slice(2)))",
    )
    .unwrap();
    let leading = ["--prefix", "../..", "run", "show", "-w", "../b"];
    let trailing = ["run", "show", "-C", "../..", "--workspace=../b"];
    let configured = ["--prefix", "../..", "run", "show"];
    for (args, npmrc) in [
        (&leading[..], ""),
        (&trailing, ""),
        (&configured, "workspace=../b\n"),
    ] {
        fs::write(root.join(".npmrc"), npmrc).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.join("packages/a"))
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(args)
            .args(["--silent", "--", "--workspace=child", "two words"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        assert_eq!(
            String::from_utf8(result.stdout).unwrap().trim(),
            r#"b ["--workspace=child","two words"]"#
        );
    }
}

// npm/cli@7acc3775 lib/commands/run.js and node_modules/nopt/lib/nopt-lib.js.
// Only the default restart goes through a second argument parser.
#[test]
fn implicit_restart_consumes_one_nested_start_separator() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("probe.cjs"),
        "console.log(process.env.npm_lifecycle_event, JSON.stringify(process.argv.slice(2)))",
    )
    .unwrap();
    let mut pkg = serde_json::json!({"scripts": {
        "stop": "node probe.cjs",
        "prestart": "node probe.cjs",
        "start": "node probe.cjs",
        "poststart": "node probe.cjs"
    }});
    for separator in ["--", "---"] {
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let run = || {
            let result = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .args(["run", "restart", "--silent", "--offline", "--"])
                .args(["before", separator, "--ignore-scripts", "two words", "--"])
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            String::from_utf8(result.stdout).unwrap()
        };
        assert_eq!(
            run().lines().collect::<Vec<_>>(),
            [
                "stop []",
                "prestart []",
                r#"start ["before","--ignore-scripts","two words","--"]"#,
                "poststart []",
            ]
        );
        pkg["scripts"]["restart"] = "node probe.cjs".into();
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        assert_eq!(
            run().trim(),
            format!(r#"restart ["before","{separator}","--ignore-scripts","two words","--"]"#)
        );
        pkg["scripts"].as_object_mut().unwrap().remove("restart");
    }
}

// npm/cli 7acc3775 lib/commands/run.js implicit restart, lib/npm.js COLOR,
// workspaces/config/lib/definitions/definitions.js color.flatten.
#[test]
fn implicit_restart_applies_nested_color_only_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","scripts":{
            "stop":"node show.cjs","start":"node show.cjs","postrestart":"node show.cjs"
        }}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        "console.log([process.env.npm_lifecycle_event, process.env.COLOR,
          ...process.argv.slice(2)].join(':'))",
    )
    .unwrap();
    for (outer, inner, before, during) in [
        ("--no-color", &["--color", "always"][..], "0", "1"),
        ("--color=always", &["--no-color"], "1", "0"),
        ("--no-color", &["--color=always"], "0", "1"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["restart", "--offline", "--loglevel=notice", outer, "--"])
            .args(inner)
            .args(["--", "--color"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        let expected = format!("stop:{before}\nstart:{during}:--color\npostrestart:{before}\n");
        assert_eq!(text, expected);
        let log = String::from_utf8(out.stderr).unwrap();
        let start = log
            .lines()
            .find(|s| s.ends_with("demo@1.0.0 start"))
            .unwrap();
        assert_eq!(start.contains('\x1b'), during == "1", "{log}");
    }
}

// npm/cli 7acc3775 lib/commands/run.js implicit restart and
// workspaces/config/lib/set-envs.js CLI override of inherited settings.
#[test]
fn implicit_restart_exports_display_options_only_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"stop":"node show.cjs","start":"node show.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_config_json,
    e.npm_config_parseable, e.npm_config_long, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    for switches in [
        &["--no-json", "-p", "-l"][..],
        &["--json=false", "--parseable", "true", "--long"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_remove("npm_config_long")
            .env_remove("NPM_CONFIG_LONG")
            .env_remove("npm_config_parseable")
            .env_remove("NPM_CONFIG_PARSEABLE")
            .args(["restart", "--silent", "--json", "--"])
            .args(switches)
            .args(["--", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let lines = stdout.lines().collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                r#"["stop","true",null,null]"#,
                r#"["start","","true","true","--json"]"#
            ]
        );
    }
}

// npm/cli 7acc3775 lib/commands/run.js uses a nested npm start, which
// resets inherited booleans via workspaces/config/lib/set-envs.js.
#[test]
fn implicit_restart_keeps_nested_preferences_local_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{
            "stop":"node show.cjs","start":"node show.cjs","postrestart":"node show.cjs"
        }}"#,
    )
    .unwrap();
    fs::write(
        root.join("show.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_config_all, e.npm_config_dry_run,
  e.npm_config_init_private, e.npm_config_prefer_offline, e.npm_config_prefer_online,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    for key in [
        "npm_config_all",
        "npm_config_dry_run",
        "npm_config_init_private",
        "npm_config_prefer_online",
    ] {
        command.env_remove(key).env_remove(key.to_ascii_uppercase());
    }
    let out = command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["restart", "--silent", "--prefer-offline", "--"])
        .args(["-a", "--dry-run=true", "--init-private", "true"])
        .args(["--no-prefer-offline", "--prefer-online", "--", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            r#"["stop",null,null,null,"true",null]"#,
            r#"["start","true","true","true","","true","--all"]"#,
            r#"["postrestart",null,null,null,"true",null]"#
        ]
    );
}

// npm/cli@7acc3775 lib/commands/run.js starts a fresh npm start after stop.
#[test]
fn implicit_restart_limits_nested_switches_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","scripts":{
            "stop":"echo stopped","prestart":"echo before","start":"node probe.cjs",
            "poststart":"echo after","postrestart":"echo finished"
        }}"#,
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_ignore_scripts, e.npm_config_loglevel, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_ignore_scripts")
            .env_remove("npm_config_if_present")
            .env_remove("npm_config_foreground_scripts")
            .args(["restart", "--offline", "--loglevel=notice"])
            .args(["--no-color", "--"])
            .args(args)
            .output()
            .unwrap()
    };
    let literal = "--ignore-scripts=0";
    let out = run(&["--ignore-scripts=1", "--silent", "--", literal]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        [
            "stopped",
            r#"["true","silent","1","--ignore-scripts=0"]"#,
            "finished"
        ]
    );
    let out = run(&["--ignore-scripts", "--silent", "--", "--if-present", "a b"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        [
            "stopped",
            r#"["true","silent","--if-present","a b"]"#,
            "finished"
        ]
    );
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(log.contains("mod notice run demo@1.0.0 stop"), "{log}");
    assert!(
        log.contains("mod notice run demo@1.0.0 postrestart"),
        "{log}"
    );
    assert!(!log.contains("mod notice run demo@1.0.0 start"), "{log}");

    // npm/cli 7acc3775 run.js invokes npm start with the remaining arguments.
    for quiet in ["--quiet", "-q", "--loglevel=warn"] {
        let out = run(&["--ignore-scripts", quiet, "--", "--quiet"]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains(r#"["true","warn","--quiet"]"#), "{stdout}");
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(log.contains("mod notice run demo@1.0.0 stop"), "{log}");
        assert!(!log.contains("mod notice run demo@1.0.0 start"), "{log}");
    }

    for (flag, level) in [
        ("-d", "info"),
        ("--d", "info"),
        ("--verbose", "verbose"),
        ("--dd", "verbose"),
        ("--ddd", "silly"),
    ] {
        let out = run(&["--ignore-scripts", "--silent", flag, "--", flag]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let expected = format!(r#"["true","{level}","{flag}"]"#);
        assert!(stdout.contains(&expected), "{stdout}");
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(log.contains("mod notice run demo@1.0.0 start"), "{log}");
    }

    let out = run(&["--ignore-scripts", "-q", "--loglevel", "error"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(r#"["true","error"]"#), "{stdout}");
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(!log.contains("mod notice run demo@1.0.0 start"), "{log}");

    let out = run(&["--ignore-scripts", "--silent", "--loglevel=info"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(r#"["true","info"]"#), "{stdout}");
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(log.contains("mod notice run demo@1.0.0 start"), "{log}");

    // The child parser cannot undo a hook restriction from the project.
    fs::write(root.join(".npmrc"), "ignore-scripts=true\n").unwrap();
    let restricted = run(&["--no-ignore-scripts", "--silent"]);
    assert!(restricted.status.success(), "{restricted:?}");
    let stdout = String::from_utf8_lossy(&restricted.stdout);
    assert!(stdout.contains(r#"["true","silent"]"#), "{stdout}");
    assert!(!stdout.contains("before") && !stdout.contains("after"));
    fs::remove_file(root.join(".npmrc")).unwrap();

    // npm/cli run.js default restart: only the nested start sees this setting.
    fs::write(
        root.join("probe.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_foreground_scripts, ...process.argv.slice(2)]))",
    )
    .unwrap();
    for flags in [
        &["--foreground-scripts"][..],
        &["--foreground-scripts", "true"],
        &["--no-foreground-scripts", "--foreground-scripts=true"],
    ] {
        let mut args = flags.to_vec();
        args.extend(["--", "--foreground-scripts"]);
        let out = run(&args);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let expected = r#"["true","--foreground-scripts"]"#;
        assert!(stdout.contains(expected), "{stdout}");
    }

    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"stop":"echo stopped","postrestart":"echo finished"}}"#,
    )
    .unwrap();
    let optional = run(&["--if-present", "--", "--no-if-present"]);
    assert!(optional.status.success(), "{optional:?}");
    assert!(String::from_utf8_lossy(&optional.stdout).contains("finished"));
    for args in [["--if-present", "false"], ["--", "--if-present"]] {
        let required = run(&args);
        assert_eq!(required.status.code(), Some(1), "{required:?}");
        assert!(!String::from_utf8_lossy(&required.stdout).contains("finished"));
    }
}

#[test]
fn validate_only_the_last_scalar_operand_and_all_list_members_before_running() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"check":"node check.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".npmrc"),
        "install-strategy=nested\nomit[]=dev\n",
    )
    .unwrap();
    fs::write(dir.path().join("check.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_install_strategy,process.env.npm_config_omit]))"
    ).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args([
            "run",
            "check",
            "--install-strategy=linked",
            "--install-strategy=bad",
            "--omit=prod",
            "--audit-level=wrong",
            "--audit-level=high",
            "--loglevel=warn",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        r#"["nested",""]"#
    );
    let warnings = String::from_utf8(out.stderr).unwrap();
    assert!(warnings.contains("install-strategy=\"bad\""), "{warnings}");
    assert!(warnings.contains("omit=\"prod\""), "{warnings}");
    assert_eq!(warnings.lines().count(), 4, "{warnings}");
}

#[test]
fn lifecycle_scope_preserves_cli_spelling_and_releases_following_switches() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"pretest":"node before.cjs","test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("before.cjs"),
        "require('fs').writeFileSync('ran','')",
    )
    .unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_scope,...process.argv.slice(2)]))",
    )
    .unwrap();
    for (flags, expected) in [
        (
            &["--scope", "demo", "--ignore-scripts"][..],
            r#"["demo","--scope=child"]"#,
        ),
        (
            &["--scope=@demo", "--ignore-scripts"][..],
            r#"["@demo","--scope=child"]"#,
        ),
        (
            &["--scope", "--ignore-scripts"][..],
            r#"[null,"--scope=child"]"#,
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env_remove("npm_config_scope")
            .args(["test", "--silent"])
            .args(flags)
            .args(["--", "--scope=child"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
        assert!(!dir.path().join("ran").exists());
    }
}

#[test]
fn nullable_audit_level_resets_inherited_choice_without_warnings() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join(".npmrc"), "audit-level=critical\n").unwrap();
    fs::write(
        dir.path().join("probe.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_audit_level]))",
    )
    .unwrap();
    for flag in [
        "--audit-level=false",
        "--no-audit-level",
        "--audit-level=null",
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["test", "--loglevel=warn", "--audit-level=high", flag])
            .output()
            .unwrap();
        assert!(
            out.status.success() && out.stderr.is_empty(),
            "{flag} {out:?}"
        );
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), r#"[""]"#);
    }
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js boolean lookahead
// followed by String validation in workspaces/config/lib/definitions.
#[test]
fn negated_lifecycle_strings_override_project_values_and_keep_child_args() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"probe":"node probe.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "tag=next\nscope=org\nuser-agent=project\nsave-prefix=~\n",
    )
    .unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_config_tag, e.npm_config_scope,
    e.npm_config_user_agent, e.npm_config_save_prefix, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["--no-tag", "run", "--silent", "probe"])
        .args(["--no-scope", "false"])
        .args(["--no-user-agent=true", "--no-save-prefix=false"])
        .args(["--", "--no-tag", "child"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#"["false","true","false","true","--no-tag","child"]"#
    );
}

// npm/cli 7acc3775 test/lib/commands/run.js "missing scripts in all
// workspaces". The fallback directory name selects the package but is
// not substituted for the missing id in either diagnostic.
#[test]
fn unnamed_workspace_reports_its_manifest_id_and_skips_the_root_selector() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let leaf = root.join("leaf");
    fs::create_dir(&leaf).unwrap();
    fs::write(root.join("package.json"), r#"{"workspaces":["leaf"]}"#).unwrap();
    fs::write(leaf.join("package.json"), "{}").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "run",
            "missing",
            "--workspaces",
            "--include-workspace-root",
            "--no-color",
        ])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let err = String::from_utf8_lossy(&result.stderr);
    let labels = err.matches("mod error workspace undefined").count();
    assert_eq!(labels, 2, "{err}");
    assert_eq!(err.matches("mod run --workspace=undefined").count(), 1);
    assert!(!err.contains("--workspace=leaf"), "{err}");
}

// npm/cli 7acc3775 test/lib/commands/run.js "list all scripts --json"
// and "list all scripts --parseable", including an unnamed workspace root.
#[test]
fn unnamed_workspace_root_lists_scripts_without_an_undefined_key() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let leaf = root.join("leaf");
    fs::create_dir(&leaf).unwrap();
    let child = serde_json::json!({"scripts":{"ok":"echo leaf"}});
    fs::write(leaf.join("package.json"), child.to_string()).unwrap();
    let run = |app: serde_json::Value, format: &str| {
        fs::write(root.join("package.json"), app.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "--workspaces", "--include-workspace-root", format])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
    };
    let app = serde_json::json!({"workspaces":["leaf"],"scripts":{"ok":"echo root"}});
    let lines = run(app.clone(), "--parseable");
    assert_eq!(lines, "ok:echo root\nleaf:ok:echo leaf\n");
    let listing = |app| {
        let text = run(app, "--json");
        serde_json::from_str::<serde_json::Value>(&text).unwrap()
    };
    let member = &child["scripts"];
    let expected = serde_json::json!({"ok":"echo root","leaf":member});
    assert_eq!(listing(app.clone()), expected);
    let mut named = app.clone();
    named["name"] = "undefined".into();
    let expected = serde_json::json!({"undefined":app["scripts"],"leaf":member});
    assert_eq!(listing(named), expected);
    // npm/cli 7acc3775 run.js #list checks the original Map key before
    // string coercion. Even an array that stringifies to "" is truthy.
    for (name, key) in [
        (serde_json::json!(123), "123"),
        (serde_json::json!([]), ""),
        (serde_json::json!(["one", "two"]), "one,two"),
    ] {
        let mut named = app.clone();
        named["name"] = name;
        let result = listing(named.clone());
        assert_eq!(result[key], app["scripts"]);
        assert_eq!(result["leaf"], *member);
        let lines = run(named, "--parseable");
        assert_eq!(lines, format!("{key}:ok:echo root\nleaf:ok:echo leaf\n"));
    }
    let mut array = app;
    array["scripts"] = serde_json::json!(["echo one"]);
    assert_eq!(listing(array), serde_json::json!(["echo one"]));
}

// npm/cli 7acc3775 lib/utils/get-workspaces.js keeps the root's undefined
// Map key distinct from a member whose literal name is "undefined".
#[test]
fn unnamed_root_and_literal_undefined_workspace_both_run_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let leaf = root.join("leaf");
    fs::create_dir(&leaf).unwrap();
    let app = serde_json::json!({"workspaces":["leaf"],"scripts":{"ok":"echo root"}});
    let child = serde_json::json!({"name":"undefined","scripts":{"ok":"echo leaf"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(leaf.join("package.json"), child.to_string()).unwrap();
    for configured in [false, true] {
        let mut args = vec!["run", "ok", "--workspace=undefined", "--silent"];
        if configured {
            fs::write(root.join(".npmrc"), "include-workspace-root=true\n").unwrap();
        } else {
            args.push("--include-workspace-root");
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.lines().collect::<Vec<_>>(), ["root", "leaf"]);
    }
}

// npm/cli 7acc3775 test/lib/commands/run.js "list all scripts --parseable"
// trims the complete workspace block, including its first name.
#[test]
fn parseable_workspace_listing_trims_only_the_first_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let leaf = root.join("leaf");
    fs::create_dir(&leaf).unwrap();
    fs::write(root.join("package.json"), r#"{"workspaces":["leaf"]}"#).unwrap();
    let child = serde_json::json!({
        "name":"   spaced ",
        "scripts":{"one":"echo one","two":"echo two"}
    });
    fs::write(leaf.join("package.json"), child.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "--workspaces", "--parseable"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let lines = String::from_utf8(out.stdout).unwrap();
    let expected = ["spaced :one:echo one", "   spaced :two:echo two"];
    assert_eq!(lines.lines().collect::<Vec<_>>(), expected);
}

// npm/cli 7acc3775 lib/utils/display.js getArrayOrObject merges index
// zero from the root with the member at index one before pretty printing.
#[test]
fn numeric_workspace_listing_indents_the_nested_script_map() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let leaf = root.join("leaf");
    fs::create_dir(&leaf).unwrap();
    let app = serde_json::json!({"workspaces":["leaf"],"scripts":{"0":"echo zero"}});
    let child = serde_json::json!({"name":"1","scripts":{"one":"echo one"}});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(leaf.join("package.json"), child.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "--workspaces", "--include-workspace-root", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let expected = serde_json::json!(["echo zero", child["scripts"]]);
    let actual = String::from_utf8(out.stdout).unwrap();
    assert_eq!(actual.replace("\r\n", "\n"), format!("{expected:#}\n"));

    // Object.assign([], root, child) applies root.length before child["1"].
    let scripts = &child["scripts"];
    for (length, expected) in [
        ("0", serde_json::json!([null, scripts])),
        ("1", serde_json::json!(["zero", scripts])),
        ("3", serde_json::json!(["zero", scripts, "two"])),
    ] {
        let app = serde_json::json!({
            "workspaces":["leaf"],
            "scripts":{"0":"zero","1":"old","2":"two","length":length}
        });
        fs::write(root.join("package.json"), app.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "--workspaces", "--include-workspace-root", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body, expected, "{length}");
    }
}

// npm/cli 7acc3775 lib/commands/run.js uses npm start for implicit
// restart. set-envs.js exports non-default config and explicit resets.
#[test]
fn implicit_restart_binds_nested_install_flags_without_editing_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"scripts":{"stop":"node args.cjs","start":"node args.cjs"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(
        root.join("args.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_config_save_exact,
  e.npm_config_save_bundle, e.npm_config_package_lock_only, e.npm_config_install_links,
  e.npm_config_legacy_peer_deps, e.npm_config_strict_peer_deps, e.npm_config_prefer_dedupe,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    for key in [
        "save_exact",
        "save_bundle",
        "package_lock_only",
        "install_links",
        "legacy_peer_deps",
        "strict_peer_deps",
        "prefer_dedupe",
    ] {
        let name = format!("npm_config_{key}");
        command
            .env_remove(&name)
            .env_remove(name.to_ascii_uppercase());
    }
    let out = command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["restart", "--silent", "--legacy-peer-deps", "--"])
        .args(["-E", "-B", "--package-lock-only", "--install-links=true"])
        .args(["--legacy-peer-deps=false", "--strict-peer-deps", "true"])
        .args(["--prefer-dedupe", "--", "-E", "--no-install-links"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            r#"["stop",null,null,null,null,"true",null,null]"#,
            r#"["start","true","true","true","true","","true","true","-E","--no-install-links"]"#
        ]
    );
    assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 workspaces/config/lib/set-envs.js distinguishes
// disabled default-on flags from absent settings in the start child.
#[test]
fn implicit_restart_exports_default_on_switches_and_resets_to_start_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"scripts":{"stop":"node args.cjs","start":"node args.cjs"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(
        root.join("args.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_config_package_lock,
  e.npm_config_format_package_lock, e.npm_config_save, e.npm_config_bin_links,
  ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in ["package_lock", "format_package_lock", "save", "bin_links"] {
            let name = format!("npm_config_{key}");
            cmd.env_remove(&name).env_remove(name.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let disabled = run(&[
        "--no-package-lock",
        "--format-package-lock=false",
        "--save",
        "false",
        "--no-bin-links",
        "--",
        "--no-save",
    ]);
    assert_eq!(
        disabled.lines().collect::<Vec<_>>(),
        [
            r#"["stop",null,null,null,null]"#,
            r#"["start","","","","","--no-save"]"#
        ]
    );
    fs::write(root.join(".npmrc"), "save=false\npackage-lock=false\n").unwrap();
    let enabled = run(&["-S", "--package-lock", "--", "-S"]);
    assert_eq!(
        enabled.lines().collect::<Vec<_>>(),
        [
            r#"["stop","",null,"",null]"#,
            r#"["start","true",null,"true",null,"-S"]"#
        ]
    );
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 lib/commands/run.js default restart runs a nested
// start whose config exports follow workspaces/config/lib/set-envs.js.
#[test]
fn implicit_restart_consumes_nested_reporting_and_lock_switches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"scripts":{"stop":"node args.cjs","start":"node args.cjs"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(
        root.join("args.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_config_rebuild_bundle,
  e.npm_config_audit, e.npm_config_fund, e.npm_config_update_notifier,
  e.npm_config_omit_lockfile_registry_resolved, e.npm_config_strict_allow_scripts,
  e.npm_config_strict_npmrc, e.npm_config_offline, ...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for key in [
        "rebuild_bundle",
        "audit",
        "fund",
        "update_notifier",
        "omit_lockfile_registry_resolved",
        "strict_allow_scripts",
        "strict_npmrc",
        "offline",
    ] {
        let name = format!("npm_config_{key}");
        cmd.env_remove(&name).env_remove(name.to_ascii_uppercase());
    }
    let out = cmd
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["restart", "--silent", "--"])
        .args([
            "--no-rebuild-bundle",
            "--no-audit",
            "--fund=false",
            "--update-notifier",
            "false",
            "--omit-lockfile-registry-resolved",
            "--strict-allow-scripts",
            "true",
            "--strict-npmrc=true",
            "--offline",
            "--",
            "--no-fund",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            r#"["stop",null,null,null,null,null,null,null,null]"#,
            r#"["start","","","","","true","true","true","true","--no-fund"]"#
        ]
    );
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 lib/lifecycle-cmd.js delegates to npm.exec('run').
// Each successful execCommandClass checks the owner's devEngines.
#[test]
fn lifecycle_wrappers_repeat_the_warning_but_run_the_script_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({
        "devEngines":{"cpu":{"name":"impossible","onFail":"warn"}},
        "scripts":{"test":"echo ran","start":"echo ran"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for command in ["test", "start"] {
        for (args, count) in [(&[command][..], 2), (&["run", command], 1)] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .arg("--loglevel=warn")
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} {out:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                err.matches("Invalid devEngines.cpu").count(),
                count,
                "{err}"
            );
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ran");
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/run.js "default env, start, and
// restart scripts": stop can change the manifest before nested start.
#[test]
fn restart_uses_the_nested_start_loglevel_for_new_engine_warnings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("update.cjs"),
        r#"const fs = require('fs')
const pkg = JSON.parse(fs.readFileSync('package.json'))
pkg.devEngines = {cpu: {name: 'impossible', onFail: 'warn'}}
fs.writeFileSync('package.json', JSON.stringify(pkg))"#,
    )
    .unwrap();
    for (outer, inner, count) in [("warn", "silent", 0), ("silent", "warn", 2)] {
        let pkg = r#"{"scripts":{"stop":"node update.cjs","start":"echo started"}}"#;
        fs::write(root.join("package.json"), pkg).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["restart", "--loglevel", outer, "--", "--loglevel", inner])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            err.matches("Invalid devEngines.cpu").count(),
            count,
            "{err}"
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "started");
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js "should utilize devEngines
// 2x warning case" uses the same display prefix and inspected values as run.
#[test]
fn developer_warnings_color_the_heading_and_inspected_fields_only() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "devEngines":{"cpu":{"name":"impossible","onFail":"warn"}},
        "scripts":{"start":"echo started"}
    });
    fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    for flag in ["--color=always", "--no-color"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["run", "start", "--loglevel=warn", flag])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        if flag == "--color=always" {
            let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94mEBADDEVENGINES\x1b[39m";
            let title = format!("{prefix} Invalid devEngines.cpu");
            assert!(err.contains(&title), "{err}");
            assert!(err.contains("\x1b[32m'impossible'\x1b[39m"), "{err}");
        } else {
            assert!(err.contains("mod warn EBADDEVENGINES Invalid devEngines.cpu"));
            assert!(!err.contains('\x1b'));
        }
    }
}

// npm/cli 7acc3775 lib/commands/run.js #run defaults restart to a nested
// npm start. Config validates the nested options after stop succeeds.
#[test]
fn restart_checks_nested_save_types_after_stop_and_before_prestart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"scripts":{"stop":"node args.cjs","prestart":"node args.cjs","start":"node args.cjs"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(
        root.join("args.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event,e.npm_config_save_dev,
  e.npm_config_engine_strict,...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in [
            "save_dev",
            "save_prod",
            "save_peer",
            "save_optional",
            "engine_strict",
        ] {
            let name = format!("npm_config_{key}");
            cmd.env_remove(&name).env_remove(name.to_ascii_uppercase());
        }
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["-D", "--engine-strict", "--", "--save-peer"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            r#"["stop",null,null]"#,
            r#"["prestart","true","true"]"#,
            r#"["start","true","true","--save-peer"]"#
        ]
    );
    for args in [["-P", "-O"], ["--save-peer", "--save-dev=false"]] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.trim(), r#"["stop",null,null]"#);
    }
    assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 lib/commands/run.js implicit restart and
// workspaces/config/lib/definitions/definitions.js buildOmitList.
#[test]
fn restart_exports_nested_dependency_lists_only_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"scripts":{"stop":"node args.cjs","start":"node args.cjs"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(
        root.join("args.cjs"),
        r#"const e = process.env
console.log(JSON.stringify([e.npm_lifecycle_event,e.NODE_ENV,e.npm_config_omit,
  e.npm_config_include,...process.argv.slice(2)]))"#,
    )
    .unwrap();
    let check = |args: &[&str], expected: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in [
            "npm_config_omit",
            "npm_config_include",
            "npm_config_production",
        ] {
            cmd.env_remove(key).env_remove(key.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NODE_ENV")
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let lines = stdout.lines().collect::<Vec<_>>();
        assert_eq!(lines, [r#"["stop",null,null,null]"#, expected]);
    };
    check(
        &[
            "--omit=dev",
            "--omit",
            "optional",
            "--include=peer",
            "--",
            "--omit=dev",
        ],
        r#"["start","production","dev\n\noptional","peer","--omit=dev"]"#,
    );
    check(
        &["--omit", "dev", "--include=dev", "--include", "peer"],
        r#"["start",null,"dev","dev\n\npeer"]"#,
    );
    check(
        &["--omit", "invalid", "tail"],
        r#"["start",null,null,null,"tail"]"#,
    );
}

// npm/cli 7acc3775 definitions.js and set-envs.js pass these boolean
// options into child scripts without consuming flags after the separator.
#[test]
fn strict_config_is_visible_to_run_test_and_install_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = serde_json::json!({"name":"app","scripts":{
        "test":"node probe.cjs","preinstall":"node probe.cjs"
    }});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let hook = r#"const e = process.env
const row = [e.npm_config_strict_allow_scripts, e.npm_config_strict_npmrc, ...process.argv.slice(2)]
require('fs').writeFileSync('observed', JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), hook).unwrap();
    for command in ["run", "test", "install"] {
        let mut args = vec![command, "--strict-allow-scripts", "true", "--strict-npmrc"];
        if command == "install" {
            args.extend(["--offline", "--package-lock-only"]);
        } else {
            if command == "run" {
                args.push("test");
            }
            args.extend(["--", "--no-strict-allow-scripts"]);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let observed = root.join("observed");
        let actual = fs::read_to_string(&observed).unwrap();
        fs::remove_file(observed).unwrap();
        let expected = if command == "install" {
            r#"["true","true"]"#
        } else {
            r#"["true","true","--no-strict-allow-scripts"]"#
        };
        assert_eq!(actual, expected, "{args:?}");
    }
}

// npm/cli 7acc3775 workspaces/config/lib/set-envs.js exports non-default
// init fields before run.js, exec.js, install.js and ci.js start children.
// parse-field.js trims BOM, but NEL must not enable production mode.
#[test]
fn lifecycle_commands_bind_template_operands_before_dispatch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = serde_json::json!({"name":"app","version":"1.0.0","scripts":{
        "show":"node probe.cjs","preinstall":"node probe.cjs"
    }});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_config_init_license, e.npm_config_init_type, e.npm_config_init_version]
row.push(e.npm_config_include, e.NODE_ENV)
require('fs').writeFileSync('observed', JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), script).unwrap();
    for action in ["install", "ci", "run", "exec"] {
        let mut args = vec![
            action,
            "--offline",
            "--init-license",
            "MIT",
            "--init-version=\u{feff}2.3.4\u{feff}",
            "--include=\u{feff}peer\u{feff}",
            "--omit=\u{85}dev\u{85}",
            "--init-type",
            "module",
        ];
        args.push(match action {
            "install" => "--package-lock-only",
            "ci" => "--dry-run",
            "run" => "show",
            _ => "--call=node probe.cjs",
        });
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("NODE_ENV", "development")
            .env_remove("npm_config_omit")
            .env_remove("npm_config_include")
            .env("USERPROFILE", root)
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let observed = root.join("observed");
        let actual = fs::read_to_string(&observed).unwrap();
        fs::remove_file(observed).unwrap();
        let expected = r#"["MIT","module","2.3.4","peer","development"]"#;
        assert_eq!(actual, expected, "{args:?}");
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 test/lib/base-cmd.js "validateCli errors on unknown
// file configs when strict-npmrc is set". Validate before scripts or init.
#[test]
fn strict_npmrc_rejects_unknown_settings_before_project_actions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = r#"{"name":"app","scripts":{"test":"node hook.cjs"}}"#;
    fs::write(root.join("package.json"), app).unwrap();
    let hook = "require('fs').writeFileSync('marker', 'ran')";
    fs::write(root.join("hook.cjs"), hook).unwrap();
    fs::write(root.join(".npmrc"), "bogus-user-key=opaque\n").unwrap();
    let home = root.join("home");
    fs::create_dir(&home).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap()
    };
    for action in [
        &["run", "test"][..],
        &["test"],
        &["exec", "--call=node hook.cjs"],
        &["init", "--yes"],
    ] {
        let mut args = action.to_vec();
        args.extend(["--strict-npmrc", "--silent", "--json"]);
        let out = invoke(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["code"], "EUNKNOWNCONFIG", "{args:?}");
        assert!(body.to_string().contains("bogus-user-key"));
        assert!(!body.to_string().contains("opaque"));
        assert!(!root.join("marker").exists());
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), app);
    }
    let out = invoke(&["run", "test", "--no-strict-npmrc"]);
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.matches("Unknown project config").count(), 1, "{err}");
    assert!(!err.contains("opaque"));
    assert!(root.join("marker").is_file());
}

// npm/cli test/lib/commands/run.js "run pre/post hooks" with npm's exec
// configuration before the separator and identically named script args.
#[test]
fn exec_config_operands_do_not_select_a_script_or_reach_its_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = serde_json::json!({"name":"app","scripts":{
        "pretest":"node args.cjs","test":"node args.cjs","posttest":"node args.cjs"
    }});
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    let script = r#"const file = process.env.npm_lifecycle_event + '.json'
require('fs').writeFileSync(file, JSON.stringify(process.argv.slice(2)))"#;
    fs::write(root.join("args.cjs"), script).unwrap();
    for command in ["run", "test"] {
        let mut args = vec!["-c=first", command, "--package", "first"];
        args.extend(["--call", "ignored"]);
        if command == "run" {
            args.push("test");
        }
        args.extend(["-c", "second", "--", "--package", "literal", "--call"]);
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        for event in ["pretest", "test", "posttest"] {
            let path = root.join(format!("{event}.json"));
            let observed = fs::read_to_string(&path).unwrap();
            fs::remove_file(path).unwrap();
            let expected = if event == "test" {
                r#"["--package","literal","--call"]"#
            } else {
                "[]"
            };
            assert_eq!(observed, expected, "{args:?}: {event}");
        }
    }
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 config definitions.js preid, tag-version-prefix and message, combined
// with test/lib/commands/install.js and test/lib/commands/run.js hooks.
#[test]
fn version_options_are_configuration_for_owner_lifecycle_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"name":"app","version":"1.0.0","scripts":{
        "preinstall":"node probe.cjs","show":"node probe.cjs","preversion":"node probe.cjs"
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_config_preid, e.npm_config_tag_version_prefix,
  e.npm_config_message, ...process.argv.slice(2)]
require('fs').writeFileSync('observed', JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), script).unwrap();
    for action in ["install", "ci", "run", "version"] {
        let mut args = vec!["--preid", "rc", action, "--tag-version-prefix", "release-"];
        args.extend(["-m", "note"]);
        match action {
            "install" => args.extend(["--offline", "--package-lock-only"]),
            "ci" => args.extend(["--offline", "--dry-run"]),
            "run" => args.push("show"),
            _ => args.extend(["--no-git-tag-version", "preminor"]),
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let path = root.join("observed");
        let observed = fs::read_to_string(&path).unwrap();
        assert_eq!(observed, r#"["rc","release-","note"]"#, "{action}");
        fs::remove_file(path).unwrap();
    }
    let check = |flags: &[&str], expected: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(flags)
            .args(["run", "show", "--silent"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{flags:?}: {out:?}");
        let path = root.join("observed");
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        fs::remove_file(path).unwrap();
    };
    check(&["--preid", "--tag-version-prefix", "r"], r#"[null,"r"]"#);
    check(&["--tag-version-prefix", "--preid", "a"], r#"["a",""]"#);
    check(
        &["--no-preid", "false", "--no-tag-version-prefix", "true"],
        r#"["true","false"]"#,
    );
}

// npm/cli test/lib/commands/run.js "default env, start, and restart scripts".
// The implicit npm start parses configuration up to its own delimiter.
#[test]
fn implicit_restart_binds_release_and_exec_operands_only_for_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"scripts":{
        "stop":"node args.cjs","start":"node args.cjs","postrestart":"node args.cjs"
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_lifecycle_event, e.npm_config_preid, e.npm_config_tag_version_prefix]
console.log(JSON.stringify([...row, ...process.argv.slice(2)]))"#;
    fs::write(root.join("args.cjs"), script).unwrap();
    let check = |args: &[&str], start: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in ["npm_config_preid", "npm_config_tag_version_prefix"] {
            cmd.env_remove(key).env_remove(key.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        let stop = r#"["stop",null,null]"#;
        let post = r#"["postrestart",null,null]"#;
        assert_eq!(lines, [stop, start, post]);
    };
    check(
        &[
            "--preid",
            "beta",
            "--tag-version-prefix=next-",
            "--package",
            "tool",
            "--call",
            "ignored",
            "--",
            "--preid",
            "after",
        ],
        r#"["start","beta","next-","--preid","after"]"#,
    );
    check(
        &["--package", "--preid", "plain", "--call", "-", "--", "-c"],
        r#"["start",null,null,"plain","-c"]"#,
    );
    check(
        &["--preid=rc", "--preid=", "--tag-version-prefix=v"],
        r#"["start",null,null]"#,
    );
    check(
        &[
            "--no-preid",
            "--no-tag-version-prefix",
            "false",
            "--",
            "--no-preid",
        ],
        r#"["start","false","true","--no-preid"]"#,
    );
    check(
        &["--preid", "--", "--preid"],
        r#"["start","true",null,"--preid"]"#,
    );
    check(
        &["--preid", "-", "--tag-version-prefix", "--silent"],
        r#"["start","-",""]"#,
    );
}

// npm/cli 7acc3775 test/lib/commands/run.js "default env, start, and
// restart scripts" and workspaces/config/lib/definitions/definitions.js.
// Only the nested start consumes these switches before its own separator.
#[test]
fn restart_exports_confirmation_and_display_overrides_only_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"scripts":{
        "stop":"node args.cjs","start":"node args.cjs","postrestart":"node args.cjs"
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_lifecycle_event, e.npm_config_yes, e.npm_config_progress,
  e.npm_config_unicode, e.npm_config_workspaces_update]
console.log(JSON.stringify([...row, ...process.argv.slice(2)]))"#;
    fs::write(root.join("args.cjs"), script).unwrap();
    let check = |args: &[&str], start: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in ["yes", "progress", "unicode", "workspaces_update"] {
            let key = format!("npm_config_{key}");
            cmd.env_remove(&key).env_remove(key.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("LC_ALL", "C")
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        let stop = r#"["stop",null,null,null,null]"#;
        let post = r#"["postrestart",null,null,null,null]"#;
        assert_eq!(lines, [stop, start, post]);
    };
    check(
        &[
            "-y",
            "--progress",
            "--unicode",
            "--no-workspaces-update",
            "--",
            "--no",
        ],
        r#"["start","true","true","true","","--no"]"#,
    );
    check(
        &["-n", "--no-progress", "--no-unicode"],
        r#"["start","",null,null,null]"#,
    );
    check(
        &["--yes", "--no-yes", "null", "tail"],
        r#"["start",null,null,null,null,"tail"]"#,
    );
    check(&["--no", "false"], r#"["start","true",null,null,null]"#);
}

// npm/cli 7acc3775 test/lib/commands/run.js "skip pre/post hooks when
// using ignoreScripts", with node_modules/nopt/lib/nopt-lib.js isBool
// lookahead and arguments on both sides of the literal separator.
#[test]
fn run_keeps_plain_inline_boolean_operands_in_script_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"scripts":{
        "show":"node args.cjs","pretest":"echo pre","test":"node args.cjs","posttest":"echo post"
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_lifecycle_event, e.npm_config_dry_run, e.npm_config_ignore_scripts]
console.log(JSON.stringify([...row, ...process.argv.slice(2)]))"#;
    fs::write(root.join("args.cjs"), script).unwrap();
    let check = |args: &[&str], expected: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in ["npm_config_dry_run", "npm_config_ignore_scripts"] {
            cmd.env_remove(key).env_remove(key.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .arg("--silent")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
        assert_eq!(text.trim(), expected);
    };
    check(
        &["run", "--if-present=show", "a", "--dry-run=b", "c"],
        r#"["show","true",null,"a","b","c"]"#,
    );
    check(
        &["test", "--ignore-scripts=0", "--", "--ignore-scripts=1"],
        r#"["test",null,"true","0","--ignore-scripts=1"]"#,
    );
    check(
        &["run", "--dry-run=show", "--json=", "--parseable=-"],
        r#"["show","true",null,"","-"]"#,
    );
}

// npm/cli 7acc3775 workspaces/config/test/set-envs.js "boolean edition"
// and the display options in workspaces/config/lib/definitions/definitions.js.
#[test]
fn display_options_reach_owner_scripts_without_becoming_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"name":"app","version":"1.0.0","scripts":{
        "preinstall":"node probe.cjs","show":"node probe.cjs","start":"node probe.cjs"
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_config_description, e.npm_config_link, e.npm_config_diff_name_only,
  e.npm_config_diff_text, e.npm_config_diff_no_prefix, e.npm_config_diff_ignore_all_space,
  ...process.argv.slice(2)]
require('fs').writeFileSync('observed', JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), script).unwrap();
    for args in [
        &["install", "--offline", "--package-lock-only"][..],
        &["ci", "--offline", "--dry-run"],
        &["run", "show"],
        &["restart", "--"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(args)
            // npm/cli workspaces/config/lib/definitions/index.js desc shorthand.
            .args(["--no-description", "false", "--desc", "false"])
            .args(["--link", "true", "--diff-name-only"])
            .args(["--diff-text", "--diff-no-prefix", "--diff-ignore-all-space"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let path = root.join("observed");
        let row = fs::read_to_string(&path).unwrap();
        assert_eq!(
            row, r#"["","true","true","true","true","true"]"#,
            "{args:?}"
        );
        fs::remove_file(path).unwrap();
    }
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js and test/lib/commands/run.js.
// The config value belongs to the parent. Only the literal tail reaches node.
#[test]
fn script_strings_preserve_the_separator_and_export_true() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"name":"app","scripts":{"show":"node probe.cjs"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const key = 'npm_config_' + process.argv[2]
console.log(JSON.stringify([process.env[key], ...process.argv.slice(3)]))"#;
    fs::write(root.join("probe.cjs"), script).unwrap();
    for key in ["init-type", "init-license", "tag", "scope", "save-prefix"] {
        let flag = format!("--{key}");
        let name = key.replace('-', "_");
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["run", "show", "--silent", &flag, "--", &name, "--offline"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{flag}: {out:?}");
        let result = String::from_utf8(out.stdout).unwrap();
        assert_eq!(result.trim(), r#"["true","--offline"]"#, "{flag}");
    }
}

// npm/cli 7acc3775 lib/commands/run.js restart invokes another npm start.
// Only the nested invocation parses options after the first separator.
#[test]
fn restart_applies_template_and_dependency_strings_to_implicit_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"scripts":{"start":"node probe.cjs"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
console.log(JSON.stringify([e.npm_config_init_type, e.npm_config_init_license,
  e.npm_config_tag, e.npm_config_scope, e.npm_config_save_prefix, e.npm_config_init_version,
  ...process.argv.slice(2)]))"#;
    fs::write(root.join("probe.cjs"), script).unwrap();
    let check = |args: &[&str], expected: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for name in [
            "init_type",
            "init_license",
            "init_version",
            "tag",
            "scope",
            "save_prefix",
        ] {
            let key = format!("npm_config_{name}");
            cmd.env_remove(&key).env_remove(key.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.trim(), expected);
    };
    // nopt accepts any standalone run of two or more hyphens. The outer
    // command leaves the nested boundary untouched for start to interpret.
    check(
        &["--save-prefix", "---", "--tag", "alpha", "----"],
        r#"[null,null,null,null,"true",null,"--tag","alpha","----"]"#,
    );
    check(
        &["--omit", "----", "--tag", "alpha", "---"],
        r#"[null,null,null,null,null,null,"--tag","alpha","---"]"#,
    );
    check(
        &[
            "--init-type",
            "module",
            "--init-license=MIT",
            "--tag",
            "next",
            "--scope=demo",
            "--save-prefix=~",
            "--",
            "--tail",
        ],
        r#"["module","MIT","next","demo","~",null,"--tail"]"#,
    );
    check(
        &["--init-type", "--", "--tail"],
        r#"["true",null,null,null,null,null,"--tail"]"#,
    );
    check(
        &[
            "--no-init-type",
            "--no-tag",
            "--no-scope",
            "--no-save-prefix",
        ],
        r#"["false",null,"false","false","false",null]"#,
    );
    // npm/cli 7acc3775 definitions.js init-version is a Semver operand,
    // unlike the plain String template options. Only options get trimmed.
    check(
        &[
            "--init-type=\u{feff}module\u{feff}",
            "--init-license= MIT ",
            "--init-version",
            "v2.3.4+build",
            "--",
            " tail ",
        ],
        r#"["module","MIT",null,null,null,"2.3.4"," tail "]"#,
    );
    check(
        &["--init-version", "--init-type", "module", "here"],
        r#"[null,null,null,null,null,null,"module","here"]"#,
    );
    check(
        &["--init-version=1.0.0", "here"],
        r#"[null,null,null,null,null,null,"here"]"#,
    );
}

// npm/cli 7acc3775 test/lib/commands/run.js "default env, start, and
// restart scripts" and lib/utils/error-message.js shellout handling.
#[test]
fn restart_reports_nested_start_failures_before_the_parent_shellout_exit() {
    use serde_json::{Deserializer, Value, json};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    fs::write(&file, r#"{"name":"app","version":"1.0.0"}"#).unwrap();
    let check = |args: &[&str], code| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_json")
            .env_remove("NPM_CONFIG_JSON")
            .args(["restart", "--silent"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
        Deserializer::from_slice(&out.stdout)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let shell = |code: i32| json!({"error":{"code":code,"summary":"","detail":""}});
    let inner = check(&["--", "--json"], 1);
    assert_eq!(inner.len(), 1);
    let summary = inner[0]["error"]["summary"].as_str().unwrap();
    assert!(summary.starts_with("Missing script: \"start\""));
    assert_eq!(inner[0]["error"]["detail"], "");
    assert_eq!(check(&["--json"], 1), [inner[0].clone(), shell(1)]);
    assert_eq!(check(&["--json", "--", "--no-json"], 1), [shell(1)]);
    let pkg = json!({"name":"app","scripts":{"start":"node fail.cjs"}});
    fs::write(&file, pkg.to_string()).unwrap();
    fs::write(root.join("fail.cjs"), "process.exit(7)").unwrap();
    assert_eq!(check(&["--", "--json"], 7), [shell(7)]);
    assert_eq!(check(&["--json"], 7), [shell(7), shell(7)]);
    assert_eq!(check(&["--json", "--", "--no-json"], 7), [shell(7)]);
}

#[test]
fn restart_nested_silent_suppresses_missing_start_only() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), r#"{"name":"app"}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args(["restart", "--no-color", "--loglevel=notice"])
        .args(["--", "--silent"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("mod start --silent"), "{err}");
    assert!(!err.contains("Missing script"), "{err}");
}

#[test]
fn workspace_restart_reports_each_failed_lifecycle_at_its_own_log_level() {
    // npm/cli@7acc3775 test/lib/commands/run.js, "default env, start, and
    // restart scripts", with lib/commands/run.js execWorkspaces error handling.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"owner","workspaces":["a"]}"#,
    )
    .unwrap();
    let child = root.join("a");
    fs::create_dir(&child).unwrap();
    let file = child.join("package.json");
    fs::write(&file, r#"{"name":"aa","version":"1.0.0"}"#).unwrap();
    let run = |args: &[&str], code| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["restart", "-w", "aa", "--no-color", "--loglevel=error"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let outer = "Lifecycle script `restart` failed with error:";
    let inner = "Lifecycle script `start` failed with error:";
    let script = "mod stop --if-present && mod start";
    let err = run(&[], 1);
    let (start, restart) = err.split_once(outer).unwrap();
    assert!(start.contains(inner), "{err}");
    assert!(start.contains("Missing script: \"start\""), "{err}");
    assert!(start.contains("run --workspace=aa@1.0.0"), "{err}");
    assert!(restart.contains(script), "{err}");
    fs::write(
        &file,
        r#"{"name":"aa","version":"1.0.0","scripts":{"start":"node fail.cjs"}}"#,
    )
    .unwrap();
    fs::write(child.join("fail.cjs"), "process.exit(5)").unwrap();
    let err = run(&[], 5);
    let (start, restart) = err.split_once(outer).unwrap();
    assert!(start.contains(inner), "{err}");
    assert!(start.contains("node fail.cjs"), "{err}");
    assert!(restart.contains(script), "{err}");
    assert_eq!(err.matches("workspace aa@1.0.0").count(), 2);
    let err = run(&["--", "--silent"], 5);
    assert!(!err.contains(inner), "{err}");
    assert!(err.contains(outer), "{err}");
    assert!(err.contains(&format!("{script} --silent")), "{err}");
    assert!(run(&["--silent", "--json"], 5).is_empty());
}

// npm/cli 7acc3775 nopt clean() processes workspace filters, but the
// arguments after the separator are forwarded verbatim by run.js.
#[test]
fn run_trims_workspace_options_without_trimming_script_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"owner","workspaces":["a","b"]}"#,
    )
    .unwrap();
    for name in ["a", "b"] {
        let child = root.join(name);
        fs::create_dir(&child).unwrap();
        let pkg = serde_json::json!({"name":name,"scripts":{"probe":"node probe.cjs"}});
        fs::write(child.join("package.json"), pkg.to_string()).unwrap();
        fs::write(
            child.join("probe.cjs"),
            "console.log(JSON.stringify([process.env.npm_package_name,...process.argv.slice(2)]))",
        )
        .unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "probe", "--silent"])
        .args(["-w", "  a  ", "--workspace=\u{feff}b\t"])
        .args(["--", "-w", "  b  "])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [r#"["a","-w","  b  "]"#, r#"["b","-w","  b  "]"#]
    );
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js String lookahead.
#[test]
fn run_consumes_long_dash_prefixed_string_values_only_before_the_separator() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"probe":"node probe.cjs"}}"#,
    )
    .unwrap();
    let probe = r#"const env = process.env
const opts = [env.npm_config_init_license, env.npm_config_save_prefix]
console.log(JSON.stringify([...opts, ...process.argv.slice(2)]))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "probe", "--silent"])
        .args(["--init-license", "---custom", "--save-prefix", "---prefix"])
        .args(["--", "--tag", "alpha"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let row: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let expected = serde_json::json!(["---custom", "---prefix", "--tag", "alpha"]);
    assert_eq!(row, expected);
}

// npm/cli 7acc3775 lib/commands/run.js and node_modules/@npmcli/package-json/lib/normalize.js
// reject non-string bin entries before running any hooks.
#[test]
fn invalid_bin_keeps_the_node_path_error_before_running_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"app","bin":[1],"scripts":{"test":"echo ran > marker"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let summary = r#"The "path" argument must be of type string. Received type number (1)"#;
    for level in ["--silent", "--loglevel=error"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "test", "--json", "--no-color", level])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = serde_json::json!({
            "code": "ERR_INVALID_ARG_TYPE", "summary": summary, "detail": ""
        });
        assert_eq!(body["error"], error);
        let stderr = String::from_utf8(out.stderr).unwrap();
        if level == "--silent" {
            assert!(stderr.is_empty(), "{stderr}");
        } else {
            assert!(stderr.contains("mod error code ERR_INVALID_ARG_TYPE"));
            assert!(stderr.contains(&format!("mod error {summary}")));
        }
        assert!(!root.join("marker").exists());
    }
}

// npm/cli 7acc3775 lib/commands/run.js execWorkspaces calls setWorkspaces
// first. A bad manifest outside the filter must not leave partial side effects.
#[test]
fn workspace_bin_errors_precede_running_any_selected_script() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"workspaces":["a","b"]}"#).unwrap();
    for name in ["a", "b"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    let pkg = r#"{"name":"a","scripts":{"probe":"echo ran >marker"}}"#;
    fs::write(root.join("a/package.json"), pkg).unwrap();
    fs::write(root.join("b/package.json"), r#"{"name":"b","bin":[1]}"#).unwrap();
    for filter in ["--workspace=a", "--workspaces"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "probe", filter, "--json", "--silent"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["code"], "ERR_INVALID_ARG_TYPE");
        assert!(!root.join("a/marker").exists());
    }
}

// npm/cli 7acc3775 get-workspaces.js propagates root normalization errors.
// workspaces/config/lib/index.js loadLocalPrefix skips a bad ancestor instead.
#[test]
fn a_bad_workspace_owner_is_skipped_only_during_ancestor_discovery() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("a");
    fs::create_dir(&member).unwrap();
    let owner = r#"{"name":"root","bin":[1],"workspaces":["a"]}"#;
    fs::write(root.join("package.json"), owner).unwrap();
    let pkg = r#"{"name":"a","scripts":{"probe":"echo ran >marker"}}"#;
    fs::write(member.join("package.json"), pkg).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["run", "probe", "--workspace=a", "--json", "--silent"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["error"]["code"], "ERR_INVALID_ARG_TYPE");
    assert!(!member.join("marker").exists());

    fs::write(member.join(".npmrc"), "save-prefix=local\n").unwrap();
    let probe = r#"console.log(process.env.npm_config_save_prefix)"#;
    fs::write(member.join("probe.cjs"), probe).unwrap();
    let pkg = r#"{"name":"a","scripts":{"probe":"node probe.cjs"}}"#;
    fs::write(member.join("package.json"), pkg).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&member)
        .args(["run", "probe", "--silent"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "local");
}

// npm/cli 7acc3775 lib/commands/run.js #list and lib/utils/display.js
// getJsonBuffer keep earlier workspaces when Object.entries(null) fails.
#[test]
fn workspace_json_keeps_buffered_scripts_on_a_later_listing_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = r#"{"name":"root","workspaces":["a","b","c"]}"#;
    fs::write(root.join("package.json"), owner).unwrap();
    for dir in ["a", "b", "c"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let broken = r#"{"name":"b","scripts":null}"#;
    fs::write(root.join("b/package.json"), broken).unwrap();
    fs::write(root.join("c/package.json"), r#"{"name":"c"}"#).unwrap();
    let scripts = serde_json::json!({"probe":"echo ok"});
    let error = serde_json::json!({
        "summary":"Cannot convert undefined or null to object","detail":""
    });
    for name in ["a", "error", "0"] {
        let pkg = serde_json::json!({"name":name,"scripts":scripts});
        fs::write(root.join("a/package.json"), pkg.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "--workspaces", "--json", "--no-color"])
            .arg("--loglevel=warn")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let expected = match name {
            "0" => serde_json::json!([scripts]),
            "error" => serde_json::json!({"error":error}),
            _ => serde_json::json!({"a":scripts,"error":error}),
        };
        assert_eq!(body, expected, "{name}");
        let log = String::from_utf8(out.stderr).unwrap();
        let warning = "overwriting existing error on json output";
        assert_eq!(log.contains(warning), name == "error", "{log}");
        if let Some(warn) = log.find(warning) {
            let primary = log.find("Cannot convert undefined or null").unwrap();
            assert!(primary < warn, "{log}");
        }
    }
}

fn restart_option_probe(keys: [&'static str; 3]) -> impl Fn(&[&str], &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"scripts":{
        "stop":"node args.cjs","start":"node args.cjs","postrestart":"node args.cjs"
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let script = r#"const e = process.env
const row = [e.npm_lifecycle_event, ...e.PROBE_KEYS.split(',').map(k => e[k])]
console.log(JSON.stringify([...row, ...process.argv.slice(2)]))"#;
    fs::write(root.join("args.cjs"), script).unwrap();
    move |args: &[&str], start: &str| {
        let root = tmp.path();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for key in keys {
            cmd.env_remove(key).env_remove(key.to_ascii_uppercase());
        }
        let out = cmd
            .current_dir(root)
            .env("PROBE_KEYS", keys.join(","))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["restart", "--silent", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        let stop = r#"["stop",null,null,null]"#;
        let post = r#"["postrestart",null,null,null]"#;
        assert_eq!(lines, [stop, start, post]);
    }
}

// npm/cli 7acc3775 lib/commands/run.js starts another CLI for implicit
// restart. The platform options are nullable strings in definitions.js.
#[test]
fn implicit_restart_binds_platform_overrides_only_for_start() {
    let check = restart_option_probe(["npm_config_cpu", "npm_config_os", "npm_config_libc"]);
    check(
        &[
            "--cpu",
            "x64",
            "--os=linux",
            "--libc",
            "musl",
            "here",
            "--",
            "--cpu",
            "there",
        ],
        r#"["start","x64","linux","musl","here","--cpu","there"]"#,
    );
    check(
        &["--cpu", "--os", "linux", "--libc", "--", "tail"],
        r#"["start","--os",null,"true","linux","tail"]"#,
    );
    check(
        &["--cpu=arm64", "--cpu=false", "--os=", "--libc=null"],
        r#"["start",null,"",null]"#,
    );
}

// npm/cli 7acc3775 definitions.js and nopt/lib/nopt-lib.js: only the
// package list consumes --json as an operand, including before the verb.
#[test]
fn run_distinguishes_package_list_and_call_string_operands() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"name":"example","scripts":{"test":"node test.js"}}"#,
    )
    .unwrap();
    for (args, json) in [
        (["--package", "--json", "run"], false),
        (["run", "--package", "--json"], false),
        (["run", "--call", "--json"], true),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.starts_with('{'), json, "{args:?}: {text:?}");
        assert!(text.contains("node test.js"));
    }
}

// npm/cli 7acc3775 lib/commands/run.js and workspaces/config definitions.
// A nested start receives the validated choices, not the outer hooks.
#[test]
fn implicit_restart_validates_install_choices_before_the_nested_separator() {
    let check = restart_option_probe([
        "npm_config_install_strategy",
        "npm_config_lockfile_version",
        "npm_config_audit_level",
    ]);
    check(
        &[
            "--install-strategy",
            "nested",
            "--lockfile-version=2",
            "--audit-level",
            "moderate",
            "--",
            "--audit-level",
            "high",
        ],
        r#"["start","nested","2","moderate","--audit-level","high"]"#,
    );
    check(
        &[
            "--install-strategy=hoisted",
            "--no-lockfile-version",
            "3",
            "--no-audit-level=high",
        ],
        r#"["start",null,"3","high"]"#,
    );
    check(
        &[
            "--install-strategy",
            "invalid",
            "--audit-level=bad",
            "--lockfile-version=null",
            "plain",
        ],
        r#"["start",null,null,null,"plain"]"#,
    );
}

// npm/cli 7acc3775 workspaces/config definitions.js and nopt-lib.js.
// Nullable depth and plain numeric fetch options differ under negation.
#[test]
fn implicit_restart_normalizes_numeric_start_options_without_changing_tail() {
    let check = restart_option_probe([
        "npm_config_depth",
        "npm_config_fetch_retries",
        "npm_config_fetch_timeout",
    ]);
    check(
        &[
            "--depth=1e400",
            "--fetch-retries=0o10",
            "--fetch-timeout=-1e400",
        ],
        r#"["start","Infinity","8","-Infinity"]"#,
    );
    check(
        &[
            "--depth=2.5",
            "--fetch-retries=0x10",
            "--fetch-timeout=12e2",
            "here",
        ],
        r#"["start","2.5","16","1200","here"]"#,
    );
    check(
        &[
            "--depth=0",
            "--fetch-retries=2",
            "--fetch-timeout=300000",
            "--",
            "--fetch-retries",
        ],
        r#"["start","0",null,null,"--fetch-retries"]"#,
    );
    check(
        &[
            "--no-depth",
            "4",
            "--no-fetch-retries",
            "3",
            "--fetch-timeout",
            "--",
            "tail",
        ],
        r#"["start","4","0","1","3","tail"]"#,
    );
}

// npm/cli 7acc3775 run.js starts npm start with the nested options.
#[test]
fn implicit_restart_exports_version_message_only_to_start() {
    let check = restart_option_probe([
        "npm_config_message",
        "npm_config_preid",
        "npm_config_tag_version_prefix",
    ]);
    check(
        &["-m", "release %s", "--preid=rc", "--", "--message=literal"],
        r#"["start","release %s","rc",null,"--message=literal"]"#,
    );
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js and
// set-envs.js. Access is a nullable choice, never an install or run target.
#[test]
fn access_is_lifecycle_configuration_before_the_separator() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({"name":"app","version":"1.0.0","scripts":{
        "preinstall":"node probe.cjs","test":"node probe.cjs"
    }});
    let source = pkg.to_string();
    fs::write(root.join("package.json"), &source).unwrap();
    let lock = serde_json::json!({"lockfileVersion":3,"packages":{"":pkg}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let script = r#"const row = [process.env.npm_config_access, ...process.argv.slice(2)]
require('fs').writeFileSync('observed', JSON.stringify(row))"#;
    fs::write(root.join("probe.cjs"), script).unwrap();
    let probe = |args: &[&str], expected: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .env_remove("npm_config_access")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let path = root.join("observed");
        assert_eq!(fs::read_to_string(&path).unwrap(), expected, "{args:?}");
        fs::remove_file(path).unwrap();
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), source);
    };
    probe(&["ci", "--access", "public"], r#"["public"]"#);
    probe(
        &["install", "--access", "restricted", "--package-lock-only"],
        r#"["restricted"]"#,
    );
    probe(
        &["--access", "private", "test", "--", "--access=public"],
        r#"["private","--access=public"]"#,
    );
    probe(&["run", "--access=null", "test"], "[null]");
    probe(&["run", "--access=wrong", "test"], "[null]");
    probe(
        &["exec", "-c", "node probe.cjs", "--access", "public"],
        r#"["public"]"#,
    );
}

// npm/cli 7acc3775 run.js implicit restart invokes a nested npm start.
// Its diagnostics and access settings end at the second separator.
#[test]
fn restart_scopes_diagnostics_and_access_to_start() {
    let check = restart_option_probe([
        "npm_config_timing",
        "npm_config_logs_max",
        "npm_config_access",
    ]);
    check(
        &[
            "--timing",
            "--logs-max=0",
            "--access=restricted",
            "--",
            "--timing=false",
        ],
        r#"["start","true","0","restricted","--timing=false"]"#,
    );
}

// npm/cli 7acc3775 workspaces/config/test/index.js, invalid config warnings
// with both the key/value and its requirement passed through the log display.
#[test]
fn run_colors_both_invalid_option_warnings_without_disclosing_the_value() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["run", "--omit=private-value"])
        .args(["--color=always", "--loglevel=warn"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94minvalid config\x1b[39m";
    assert!(err.contains(&format!("{prefix} omit=(protected)")), "{err}");
    assert!(err.contains(&format!("{prefix} Must be ")), "{err}");
    assert!(!err.contains("private-value"));
}

// npm/cli@7acc3775 run.js normalizes before looking up scripts, even
// when --if-present would let a missing script succeed.
#[test]
fn falsy_manifest_fails_before_script_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("package.json");
    for input in ["null", "false", "0", "\"\""] {
        fs::write(&file, input).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["run", "test", "--if-present", "--json"])
            .env("npm_config_cache", tmp.path().join("cache"))
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = "Can not normalize without content";
        assert_eq!(
            report["error"],
            serde_json::json!({"summary":summary,"detail":""})
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(summary), "{err}");
        assert!(!err.contains("EJSONPARSE"), "{err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), input);
    }
}

// npm/cli@7acc3775 lib/utils/get-workspaces.js normalizes the project
// manifest before resolving either all workspaces or an explicit name.
#[test]
fn workspace_normalization_precedes_an_empty_script_selection() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "null").unwrap();
    for option in ["--workspaces", "--workspace=missing"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["run", "test", "--json", option, "--if-present"])
            .env("npm_config_cache", tmp.path().join("cache"))
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = "Can not normalize without content";
        assert_eq!(report["error"]["summary"], summary);
        assert!(report["error"].get("code").is_none());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(summary), "{err}");
        assert!(!err.contains("No workspaces found"), "{err}");
    }
}

// npm/cli@7acc3775 run.js, definitions.js and set-envs.js. The implicit
// restart invokes a fresh start command with its own option boundary.
#[test]
fn lifecycle_scripts_get_pack_destination_before_their_own_separator() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"app","scripts":{"start":"node report.js"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let probe = r#"const dest = process.env.npm_config_pack_destination
console.log(JSON.stringify([dest, ...process.argv.slice(2)]))"#;
    fs::write(root.join("report.js"), probe).unwrap();
    let invoke = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .arg("--silent")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let expected = serde_json::json!(["dist", "--pack-destination", "literal"]);
    for mut args in [
        vec!["--pack-destination", "dist", "start"],
        vec!["run", "start", "--pack-destination=dist"],
        vec!["restart", "--", "--pack-destination", "dist"],
    ] {
        args.extend(["--", "--pack-destination", "literal"]);
        assert_eq!(invoke(&args), expected, "{args:?}");
    }
    assert!(!root.join("dist").exists());
}

// npm/cli 7acc3775 base-cmd.js checkDevEngines catches normalization
// failures. Both run.js and the lifecycle wrapper then load the owner.
#[test]
fn malformed_owner_bins_take_precedence_over_dev_engines() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({
        "name":"app",
        "bin":[1],
        "devEngines":{"cpu":{"name":"impossible"}},
        "scripts":{"test":"echo ran > marker"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for args in [&["run"][..], &["run", "test"], &["test"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ERR_INVALID_ARG_TYPE");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"));
        assert!(!root.join("marker").exists());
    }
}

// npm/cli 7acc3775 config loadLocalPrefix accepts the CLI prefix before
// run.js calls PackageJson.normalize. POSIX readFile reports ENOTDIR.
#[cfg(unix)]
#[test]
fn script_prefix_reports_a_file_ancestor_without_running_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let pkg = r#"{"scripts":{"test":"echo unexpected > marker"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::write(root.join("blocked"), "keep").unwrap();
    for prefix in ["blocked", "blocked/child"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .args(["test", "--prefix", prefix, "--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(236), "{out:?}");
        let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let file = root.join(prefix).join("package.json");
        let summary = format!(
            "Could not read package.json: Error: ENOTDIR: not a directory, open '{}'",
            file.display()
        );
        assert_eq!(response["error"]["code"], "ENOTDIR");
        assert_eq!(response["error"]["summary"], summary);
        assert_eq!(response["error"]["detail"], "");
        assert!(out.stderr.is_empty());
        assert_eq!(fs::read_to_string(root.join("blocked")).unwrap(), "keep");
        assert!(!root.join("marker").exists());
    }
}
