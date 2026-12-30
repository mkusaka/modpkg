// Translated pkg get scenarios from npm/cli test/lib/commands/pkg.js.
use std::process::Command;
fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture"))
        .args(args)
        .output()
        .unwrap()
}
fn get(args: &[&str]) -> String {
    let out = run(&[&["pkg", "get"][..], args].concat());
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}
#[test]
fn no_args() {
    assert!(get(&[]).starts_with("name = 'foo'\nversion = '1.1.1'"))
}
#[test]
fn single_arg() {
    assert_eq!(get(&["version"]), "1.1.1")
}
#[test]
fn non_string() {
    assert_eq!(get(&["dependencies"]), "{ '@npmcli/test': '*' }")
}
#[test]
fn nested() {
    assert_eq!(get(&["contributors[0].name"]), "Alice");
    assert_eq!(get(&["scripts[test.unit]"]), "test");
    assert_eq!(
        get(&["contributors.name"]),
        "contributors[0].name = 'Alice'"
    );
}
#[test]
fn invalid() {
    assert!(!run(&["pkg", "get", "contributors[]"]).status.success());
    assert!(!run(&["pkg", "get", "--bogus"]).status.success());
}

#[test]
fn string_indexes_and_json_flags() {
    let fields = get(&["--json=true", "name[1]", "name.length", "missing"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&fields).unwrap(),
        serde_json::json!({"name[1]":"o","name.length":3})
    );
    let out = run(&["-g", "pk", "get", "name"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("EPKGGLOBAL"));
}

#[test]
fn workspace_array_edits_preserve_crlf_tabs_and_compact_json() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg("pkg")
            .args(args)
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let original = r#"{"name":"app","workspaces":["packages/*"]}"#;
    fs::write(root.join("package.json"), original).unwrap();
    for dir in ["packages/a", "packages/b"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    let a = root.join("packages/a/package.json");
    let b = root.join("packages/b/package.json");
    fs::write(&a, "{\r\n\t\"name\": \"@scope/a\"\r\n}\r\n").unwrap();
    fs::write(&b, r#"{"name":"b"}"#).unwrap();
    run(&[
        "set",
        "people[].name=Ada",
        "people[].name=Bob",
        "--workspaces",
    ]);
    let tabbed = fs::read_to_string(&a).unwrap();
    assert!(tabbed.contains("\r\n\t\"people\": [\r\n\t\t{\r\n\t\t\t\"name\": \"Ada\""));
    assert!(!tabbed.replace("\r\n", "").contains('\n'));
    run(&["delete", "people[0]", "-w", "packages/b"]);
    assert_eq!(fs::read_to_string(&a).unwrap(), tabbed);
    assert_eq!(
        fs::read_to_string(&b).unwrap(),
        r#"{"name":"b","people":[{"name":"Bob"}]}"#
    );
    let output = run(&[
        "get",
        "people.name",
        "people[01].name",
        "people[+1].name",
        "name[01]",
        "--workspaces",
        "--json",
    ]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&output).unwrap(),
        serde_json::json!({
            "@scope/a":{"people[0].name":"Ada","people[1].name":"Bob"},
            "b":{"people[0].name":"Bob"}
        })
    );
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        original
    );
    assert!(!root.join("package-lock.json").exists());

    run(&[
        "set",
        r#"notes="one\r\ntwo\tend""#,
        r#"title="Ada's""#,
        "--json",
    ]);
    assert_eq!(
        run(&["get", "notes", "title"]),
        "notes = 'one\\r\\ntwo\\tend'\ntitle = \"Ada's\"\n"
    );
}

#[test]
fn pkg_boolean_operands_and_numeric_array_keys() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("package.json");
    std::fs::write(&path, r#"{"name":"p","arr":["a","b","c"]}"#).unwrap();
    let run = |args: &[&str], ok: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), ok, "{args:?}: {output:?}");
        output
    };

    run(&["--json", "false", "pkg", "set", "raw=plain"], true);
    let numbers = ["pkg", "--json", "true", "set", "data=[1.0,1e3,-0,2.5]"];
    run(&numbers, true);
    run(&["pkg", "set", "arr[1.0]=decimal"], true);
    run(&["pkg", "delete", "arr[0x02]"], true);
    let expected = r#"{"name":"p","arr":["a","decimal"],"raw":"plain","data":[1,1000,0,2.5]}"#;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    let fields = ["pkg", "get", "--json", "true", "arr[1.0]", "arr[1]"];
    let get = run(&fields, true);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&get.stdout).unwrap(),
        serde_json::json!({"arr[1]":"decimal"})
    );
    let error = run(&["pkg", "--force", "false", "set", "name.key=k"], false);
    assert!(String::from_utf8_lossy(&error.stderr).contains("EOVERRIDEVALUE"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
}

#[test]
fn usage_errors_include_the_pkg_reference_before_loading_a_manifest() {
    let dir = tempfile::tempdir().unwrap();
    for (args, prefix) in [
        (vec![], ""),
        (vec!["unknown"], ""),
        (
            vec!["set"],
            "npm pkg set expects a key=value pair of args.\n\n",
        ),
        (vec!["delete"], "npm pkg delete expects key args.\n\n"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .arg("pkg")
            .args(args)
            .args(["--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(report.starts_with("{\n  \"error\": {\n    \"code\": \"EUSAGE\","));
        let result: serde_json::Value = serde_json::from_str(&report).unwrap();
        let error = &result["error"];
        assert_eq!(error["code"], "EUSAGE");
        assert_eq!(error["detail"], "");
        let summary = error["summary"].as_str().unwrap();
        let header = format!("{prefix}Manages your package.json\n\nUsage:\nmod pkg set ");
        assert!(summary.starts_with(&header), "{summary}");
        assert!(summary.contains("\nmod pkg fix\n\nOptions:"));
        assert!(summary.ends_with("Run \"mod help pkg\" for more info"));
        assert!(!dir.path().join("package.json").exists());
    }
}

#[test]
fn logging_flags_are_not_pkg_fields() {
    for args in [
        vec!["pkg", "--loglevel", "silent", "get", "name"],
        vec!["pkg", "--loglevel=silent", "get", "name"],
        vec!["pkg", "get", "-s", "name"],
    ] {
        let result = run(&args);
        assert!(result.status.success(), "{args:?}: {result:?}");
        assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), "foo");
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn end_of_options_keeps_literal_fields_for_reads_and_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    std::fs::write(&path, r#"{"name":"literal"}"#).unwrap();
    let invoke = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .arg("pkg")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    invoke(&["set", "--", "--json=plain", "--force=true", "-a=2"]);
    assert_eq!(invoke(&["get", "--", "--json"]).trim(), "plain");
    assert_eq!(invoke(&["--", "get", "--force"]).trim(), "true");
    let out = invoke(&["get", "--json", "--", "--force", "-a"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap(),
        serde_json::json!({"--force":"true","-a":"2"})
    );
    invoke(&["delete", "--", "--json", "--force", "-a"]);
    let restored = std::fs::read_to_string(path).unwrap();
    assert_eq!(restored, r#"{"name":"literal"}"#);
}

#[test]
fn literal_flags_cannot_switch_the_pkg_action_or_output_mode() {
    for flag in ["--help", "--json", "--version", "-g"] {
        let output = run(&["pkg", "--", flag]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("EUSAGE"));
    }
}

#[test]
fn location_is_an_option_before_and_after_pkg() {
    for args in [
        ["--global", "false", "pkg", "get", "version"],
        ["pkg", "--global", "--local", "get", "version"],
        ["pkg", "get", "version", "--no-global", "true"],
        ["--location", "project", "pkg", "get", "version"],
        ["pkg", "--location", "user", "get", "version"],
        ["pkg", "get", "version", "--location", "project"],
    ] {
        let out = run(&args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "1.1.1");
    }
    for args in [
        ["--no-global", "false", "pkg", "get", "name"],
        ["pkg", "--local", "--global", "get", "name"],
        ["pkg", "get", "name", "--location=global", "-g=false"],
        ["--location", "global", "pkg", "get", "name"],
        ["pkg", "--location", "global", "get", "name"],
    ] {
        let out = run(&args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("EPKGGLOBAL"));
    }
}

#[test]
fn global_pkg_checks_follow_usage_and_diagnostic_options() {
    let usage = run(&["pkg", "--help"]);
    let global = run(&["-g", "pkg", "--help"]);
    assert!(global.status.success(), "{global:?}");
    assert_eq!(usage.stdout, global.stdout);

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("package.json");
    let original = r#"{"name":"unchanged"}"#;
    std::fs::write(&path, original).unwrap();
    for args in [
        ["-g", "pkg", "set", "name=changed"],
        ["pkg", "set", "name=changed", "--global"],
        ["--location=global", "pkg", "set", "name=changed"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(args)
            .args(["--json", "-s"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EPKGGLOBAL");
        assert_eq!(
            report["error"]["summary"],
            "There's no package.json file to manage on global mode"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn projected_object_layout_and_depth() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = serde_json::json!({
        "name": "example",
        "scripts": {"build": "x".repeat(70), "test": "node test.js"},
        "meta": {"a": {"b": {"c": {"d": 1}}}},
        "labels": {"$custom": true, "a-b": false}
    });
    std::fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    let output = |fields: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["pkg", "get"])
            .args(fields)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(
        output(&["scripts"]),
        format!(
            "{{\n  build: '{}',\n  test: 'node test.js'\n}}\n",
            "x".repeat(70)
        )
    );
    assert_eq!(output(&["meta"]), "{ a: { b: { c: [Object] } } }\n");
    assert_eq!(
        output(&["meta", "labels"]),
        "meta = {\n  a: { b: { c: { d: 1 } } }\n}\nlabels = { '$custom': true, 'a-b': false }\n"
    );
}

#[test]
fn invalid_pkg_projections_leave_the_original_manifest_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    let original = r#"{"name":"demo","keywords":["a"],"scripts":{"test":"echo test"}}"#;
    std::fs::write(&path, original).unwrap();
    for (action, field, code) in [
        ("get", "keywords[]", "EINVALIDSYNTAX"),
        ("set", "name.extra=1", "EOVERRIDEVALUE"),
        ("set", "keywords.style=1", "ENOADDPROP"),
        ("set", "scripts[]=1", "ENOAPPEND"),
        ("set", "constructor=1", "EFORBIDDENKEY"),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(dir.path()).args(["pkg", action, "--json"]);
        if action == "set" {
            cmd.arg("first=1");
        }
        let out = cmd.arg(field).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], code);
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(!summary.starts_with(code));
        let terminal = String::from_utf8(out.stderr).unwrap();
        let expected = format!("mod error code {code}\nmod error {summary}\n");
        assert!(terminal.starts_with(&expected), "{terminal}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn pkg_color_does_not_reflow_objects_or_color_json() {
    let plain = get(&["dependencies"]);
    let out = run(&["--color", "always", "pkg", "get", "dependencies"]);
    assert!(out.status.success(), "{out:?}");
    let colored = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        colored.trim_end(),
        "{ \x1b[32m'@npmcli/test'\x1b[39m: \x1b[32m'*'\x1b[39m }"
    );
    assert_eq!(
        get(&["--color=always", "--no-color", "dependencies"]),
        plain
    );
    assert_eq!(
        get(&["--color=always", "--json", "dependencies"]),
        get(&["--json", "dependencies"])
    );
}

#[test]
fn pkg_usage_errors_prefix_each_line_of_the_command_reference() {
    for action in ["set", "delete"] {
        let out = run(&["pkg", action, "--logs-max=0"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.starts_with("mod error code EUSAGE\nmod error\nmod error npm pkg "));
        assert!(err.contains("\nmod error Usage:\nmod error mod pkg set "));
        assert!(err.lines().all(|line| line.starts_with("mod error")));
    }
}

#[test]
fn pkg_delete_loads_the_manifest_before_validating_individual_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    let original = r#"{"name":"demo"}"#;
    let delete = |keys: &[&str], code: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["pkg", "delete", "--json", "--logs-max=0"])
            .args(keys)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], code);
    };
    delete(&[], "EUSAGE");
    delete(&[""], "ENOENT");
    assert!(!path.exists());
    std::fs::write(&path, original).unwrap();
    delete(&["name", ""], "EUSAGE");
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/utils/queryable.js
// The setter applies Number(key) to object paths. A query keeps the spelling.
#[test]
fn numeric_object_edits_preserve_literal_lookup_and_index_order() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("package.json");
    let original = concat!(
        r#"{"name":"demo","config":{"1":{"id":"old"},"01":{"id":"literal"},"#,
        r#""2":"gone","0":"zero","mode":"keep"}}"#
    );
    std::fs::write(&file, original).unwrap();
    let pkg = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .arg("pkg")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        out.stdout
    };
    pkg(&[
        "set",
        "config[01].id=new",
        "config[-0]=changed",
        "config[0b11]=added",
    ]);
    pkg(&["delete", "config[0x02]"]);
    let expected = concat!(
        r#"{"name":"demo","config":{"0":"changed","1":{"id":"new"},"#,
        r#""3":"added","01":{"id":"literal"},"mode":"keep"}}"#
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), expected);
    let out = pkg(&["get", "--json", "config[01].id", "config[1].id"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out).unwrap(),
        serde_json::json!({"config[01].id":"literal","config[1].id":"new"})
    );
}

// npm/cli 7acc3775 test/lib/commands/pkg.js, single arg and workspaces:
// numeric fields pass through JSON.parse and Number string conversion.
#[test]
fn number_text_in_single_and_workspace_projections() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("pkg");
    std::fs::create_dir(&child).unwrap();
    let manifest = concat!(
        r#"{"name":"member","tiny":1e-6,"large":9007199254740993,"#,
        r#""list":[1e20,1e21,null,1e-7]}"#
    );
    std::fs::write(child.join("package.json"), manifest).unwrap();
    let get = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(["pkg", "get"])
            .args(args)
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let app = r#"{"name":"app","workspaces":["pkg"]}"#;
    std::fs::write(root.join("package.json"), app).unwrap();
    assert_eq!(get(&["tiny", "-w", "member"]), "member 0.000001\n");
    assert_eq!(
        get(&["list", "-w", "member"]),
        "member 100000000000000000000,1e+21,,1e-7\n"
    );
    std::fs::write(root.join("package.json"), manifest).unwrap();
    assert_eq!(get(&["tiny"]), "0.000001\n");
    assert_eq!(get(&["large"]), "9007199254740992\n");
    assert_eq!(
        get(&["--json", "tiny", "large"]),
        "{\n  \"tiny\": 0.000001,\n  \"large\": 9007199254740992\n}\n"
    );
    let saved = std::fs::read_to_string(root.join("package.json")).unwrap();
    assert_eq!(saved, manifest);
}

// npm/cli 7acc3775 lib/npm.js execCommandClass runs BaseCommand's
// checkDevEngines before pkg.js reads or updates the selected manifest.
#[test]
fn developer_requirements_precede_pkg_reads_and_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    let original = r#"{"name":"app","devEngines":{"runtime":{"name":"not-node"}}}"#;
    std::fs::write(&manifest, original).unwrap();
    let pkg = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_force")
            .env_remove("NPM_CONFIG_FORCE")
            .arg("pkg")
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["get", "name"][..],
        &["set", "name=changed"],
        &["delete", "name"],
        &["fix"],
    ] {
        let out = pkg(args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"));
        assert!(out.stdout.is_empty());
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), original);
    }
    let out = pkg(&["get", "name", "--force"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"));
    assert_eq!(out.stdout, b"app\n");
    let out = pkg(&["get", "name", "--global"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("EPKGGLOBAL"));
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), original);
}
