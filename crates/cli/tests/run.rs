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
        vec!["--prefix", "project", "t", "-s", "--"],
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
        assert!(out.status.success(), "{args:?}: {out:?}");
        let observed: Value = serde_json::from_slice(&out.stdout).unwrap();
        // npm exec consumes --json until the option terminator, even
        // when the command name precedes the flag.
        let mut expected_args = forwarded.to_vec();
        if !args.contains(&"--") {
            expected_args.retain(|arg| *arg != "--json");
        }
        assert_eq!(observed[3], json!(expected_args), "{args:?}");
        for (i, expected) in [dir.as_path(), temp.path(), dir.as_path()]
            .iter()
            .enumerate()
        {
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
