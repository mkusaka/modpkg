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
