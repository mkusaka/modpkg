//! npm/cli test/lib/commands/init.js using local manifests and installed initializers.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(root: &Path, args: &[&str], ok: bool) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("init")
        .args(args)
        .env("npm_config_offline", "true")
        .env_remove("npm_config_init_private")
        .env_remove("NPM_CONFIG_INIT_PRIVATE")
        .env("HOME", root)
        .env("USERPROFILE", root)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{out:?}");
    out
}
fn read(root: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(name)).unwrap()).unwrap()
}

// The default tempfile prefix starts with a dot, which is invalid when
// npm init -y derives the package name from the directory itself.
fn unnamed_project() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("app-").tempdir().unwrap()
}

#[test]
fn interactive_help_and_cancel() {
    let tmp = tempfile::tempdir().unwrap();
    let out = invoke(tmp.path(), &[], true);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("This utility will walk you through creating a package.json file."));
    for part in [
        "It only covers the most common items",
        "mod help init",
        "mod install <pkg>",
        "Press ^C at any time to quit.",
    ] {
        assert!(text.contains(part));
    }
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("init canceled")
    );
    assert!(!tmp.path().join("package.json").exists());
}

#[test]
fn defaults_and_explicit_private() {
    for flag in [None, Some(true), Some(false)] {
        let tmp = unnamed_project();
        let mut args = vec!["-y"];
        if let Some(value) = flag {
            args.push(if value {
                "--init-private"
            } else {
                "--no-init-private"
            });
        }
        invoke(tmp.path(), &args, true);
        let pkg = read(tmp.path(), "package.json");
        assert_eq!(pkg["version"], "1.0.0");
        assert!(pkg.get("license").is_none());
        assert_eq!(pkg.get("private").map(Value::as_bool), flag.map(Some));
    }
}

#[test]
fn workspace_root_and_member_defaults() {
    for private in [false, true] {
        let tmp = unnamed_project();
        let root = tmp.path();
        let mut args = vec!["-y", "--include-workspace-root", "-w", "packages/a"];
        if private {
            args.push("--init-private");
        }
        let out = invoke(root, &args, true);
        let pkg = read(root, "package.json");
        let ws = read(root, "packages/a/package.json");
        assert_eq!(pkg["workspaces"], json!(["packages/a"]));
        assert_eq!(ws["name"], "a");
        for item in [pkg, ws] {
            assert_eq!(item["version"], "1.0.0");
            assert!(item.get("license").is_none());
            assert_eq!(item.get("private"), private.then_some(&Value::Bool(true)));
        }
        let lock = read(root, "package-lock.json");
        assert_eq!(lock["packages"]["packages/a"]["version"], "1.0.0");
        assert_eq!(lock["packages"]["node_modules/a"]["link"], true);
        assert!(root.join("node_modules/a/package.json").is_file());
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .contains("added 1 package")
        );
    }
}
#[test]
fn existing_workspace_preserves_version() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("packages/a")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"top-level","workspaces":["packages/a"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("packages/a/package.json"),
        r#"{"name":"a","version":"2.0.0"}"#,
    )
    .unwrap();
    invoke(
        root,
        &["-y", "-w", "packages/a", "--no-workspaces-update"],
        true,
    );
    let pkg = read(root, "packages/a/package.json");
    assert_eq!(pkg["name"], "a");
    assert_eq!(pkg["version"], "2.0.0");
    assert!(pkg.get("license").is_none());
    assert!(!root.join("package-lock.json").exists());
}
#[test]
fn reject_policy_before_template() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let before = r#"{"name":"project","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), before).unwrap();
    for include in ["--include-workspace-root", "--no-include-workspace-root"] {
        let out = invoke(
            root,
            &[
                "-y",
                "-w",
                "packages/a",
                include,
                "--strict-allow-scripts",
                "--allow-scripts=native",
            ],
            false,
        );
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("EALLOWSCRIPTS")
        );
        assert_eq!(
            fs::read_to_string(root.join("package.json")).unwrap(),
            before
        );
        assert!(!root.join("packages/a").exists());
    }
}
#[test]
fn invalid_root_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let out = invoke(root, &["-w", "a"], false);
    let msg = String::from_utf8(out.stderr).unwrap();
    assert!(
        msg.contains("ENOENT")
            && msg.contains("init Missing package.json. Try with `--include-workspace-root`."),
        "{msg}"
    );
    fs::write(root.join("package.json"), "{{{{").unwrap();
    for args in [vec!["-w", "a"], vec!["-y", "-w", "a"], vec!["-y"]] {
        let out = invoke(root, &args, false);
        let msg = String::from_utf8(out.stderr).unwrap();
        assert!(
            msg.contains("EJSONPARSE") && !msg.contains("mod warn"),
            "{msg}"
        );
        assert!(!root.join("a").exists());
    }
}
#[test]
fn unsupported_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let out = invoke(tmp.path(), &["something.tgz"], false);
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("Unrecognized initializer: something.tgz")
    );
}
#[test]
fn initializer_errors_use_configured_output_and_cli_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();

    let out = invoke(root, &["something.tgz"], false);
    assert!(out.stderr.is_empty(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EUNSUPPORTED");

    let out = invoke(
        root,
        &["something.tgz", "--no-json", "--loglevel=notice"],
        false,
    );
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("mod error code EUNSUPPORTED"));

    let out = invoke(root, &["something.tgz", "--no-json", "--", "--json"], false);
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert!(!root.join("package.json").exists());
}

#[test]
fn installed_workspace_initializer() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("tools/a")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"host","workspaces":["tools/a"],"dependencies":{"@npmcli/create":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("tools/a/package.json"),
        r#"{"name":"@npmcli/create","version":"1.0.0","bin":{"init-create":"index.js"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("tools/a/index.js"),
        r#"#!/usr/bin/env node
if (process.argv[2]==='fail') process.exit(7)
const e = process.env
const args = process.argv.slice(2)
if (args[0] === 'where') {
  const path = require('path')
  const cwd = path.relative(e.npm_config_local_prefix, process.cwd()).split(path.sep).join('/')
  const row = [e.npm_package_name, e.npm_config_init_license, path.basename(e.INIT_CWD), cwd]
  require('fs').writeFileSync('where.json', JSON.stringify(row))
  process.exit(0)
}
const values = args[0] === 'template'
  ? [e.npm_config_init_license, e.npm_config_init_type, e.npm_config_init_version,
     e.npm_config_pack_destination, ...args.slice(1)]
  : args[0] === 'display'
    ? [e.npm_config_parseable, e.npm_config_all, e.npm_config_long,
       e.npm_config_rebuild_bundle, e.npm_config_if_present,
       e.npm_config_strict_npmrc, ...args.slice(1)]
    : args[0] === 'release'
      ? [e.npm_config_preid, e.npm_config_tag_version_prefix, e.npm_config_git_tag_version,
         e.npm_config_allow_same_version, ...args.slice(1)]
      : [e.npm_config_init_private, ...args]
require('fs').writeFileSync('npm-init-test-success', JSON.stringify(values))
"#,
    )
    .unwrap();
    let install = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["install", "--offline", "--ignore-scripts", "--no-audit"])
        .output()
        .unwrap();
    assert!(install.status.success(), "{install:?}");
    for (flag, expected) in [
        ("", Value::Null),
        ("--init-private", json!("true")),
        // npm/cli 7acc3775 set-envs.js skips a default that was
        // not overridden by the environment, including explicit false.
        ("--no-init-private", Value::Null),
        ("--init-private=false", Value::Null),
    ] {
        let mut args = vec!["@npmcli", "-w", "tools/b"];
        if !flag.is_empty() {
            args.push(flag);
        }
        args.extend(["--", "--option", "one two"]);
        invoke(root, &args, true);
        assert_eq!(
            read(root, "tools/b/npm-init-test-success"),
            json!([expected, "--option", "one two"])
        );
        assert_eq!(read(root, "package.json")["workspaces"], json!(["tools/a"]));
    }
    // npm/cli 7acc3775 test/lib/commands/init.js "init pkg - installed
    // workspace package": export configuration and preserve the literal tail.
    let template = [
        "@npmcli",
        "--init-license=MIT",
        "--init-type=module",
        "--init-version=2.3.4",
        "--pack-destination",
        "dist",
        "--",
        "template",
        "--init-license=ISC",
    ];
    invoke(root, &template, true);
    assert_eq!(
        read(root, "npm-init-test-success"),
        json!(["MIT", "module", "2.3.4", "dist", "--init-license=ISC"])
    );
    let release = [
        "@npmcli",
        "--preid",
        "rc",
        "--tag-version-prefix=rel",
        "--no-git-tag-version",
        "--allow-same-version",
        "-m",
        "release %s",
        "--",
        "release",
        "--preid",
        "child",
    ];
    invoke(root, &release, true);
    assert_eq!(
        read(root, "npm-init-test-success"),
        json!(["rc", "rel", "", "true", "--preid", "child"])
    );
    let long = ["--all", "--parseable", "--long"];
    for flags in [["-a", "-p", "-l"], long] {
        let mut args = vec!["@npmcli", "--if-present", "--no-rebuild-bundle"];
        args.extend(flags);
        args.extend(["--strict-npmrc", "true", "--", "display", "-l", "--all"]);
        invoke(root, &args, true);
        assert_eq!(
            read(root, "npm-init-test-success"),
            json!(["true", "true", "true", "", null, "true", "-l", "--all"])
        );
    }
    let out = invoke(root, &["@npmcli", "--", "fail"], false);
    // npm/cli 7acc3775 reports the failing command and its numeric status.
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.lines().any(|s| s == "mod error code 7"), "{err}");
    assert!(
        err.lines().any(|s| s == "mod error command failed"),
        "{err}"
    );
    assert!(err.contains("mod error path "), "{err}");
    // The same bin can also appear in a preceding run notice.
    let command = err
        .lines()
        .find(|s| s.starts_with("mod error command ") && s.contains("init-create"))
        .unwrap_or_else(|| panic!("{err}"));
    assert!(command.contains("fail"), "{command}");

    // npm/cli 7acc3775 "init pkg - installed workspace package" and
    // init.js execCreate distinguish localPrefix, runPath and INIT_CWD.
    fs::write(root.join(".npmrc"), "init-license=MIT\n").unwrap();
    for (start, target) in [("nested", "nested"), ("tools/a/sub", "tools/a")] {
        let cwd = root.join(start);
        fs::create_dir_all(&cwd).unwrap();
        invoke(&cwd, &["@npmcli", "--", "where"], true);
        let leaf = cwd.file_name().unwrap().to_str().unwrap();
        let observed = read(&root.join(target), "where.json");
        assert_eq!(observed, json!(["host", "MIT", leaf, target]));
        assert!(!cwd.join("package.json").exists());
    }
}

// A declined template leaves no manifest, like the no-op mock in the JS test.
#[test]
fn skipped_template_is_not_registered_or_locked() {
    use std::{io::Write, process::Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("b")).unwrap();
    fs::write(
        root.join("b/package.json"),
        r#"{"name":"b","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["b"]}"#,
    )
    .unwrap();
    invoke(root, &["-w", "a"], true);
    assert!(!root.join("package-lock.json").exists());
    let mut child = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["init", "-w", "a", "-w", "c", "--offline"])
        .env("HOME", root)
        .env("USERPROFILE", root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for answer in ["no", "yes"] {
        writeln!(pipe, "{}{answer}", "\n".repeat(10)).unwrap();
    }
    drop(pipe);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(read(root, "package.json")["workspaces"], json!(["b", "c"]));
    let lock = read(root, "package-lock.json");
    assert!(lock["packages"].get("a").is_none());
    assert_eq!(lock["packages"]["c"]["version"], "1.0.0");
}

// npm/cli 7acc3775 lib/commands/init.js execWorkspaces and setWorkspace,
// extending test/lib/commands/init.js "no args -- yes" with a name conflict.
#[test]
fn workspace_name_conflicts_are_checked_after_all_registrations() {
    for update in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"project","workspaces":["a"]}"#,
        )
        .unwrap();
        fs::create_dir(root.join("a")).unwrap();
        let original = r#"{"name":"same","version":"1.0.0"}"#;
        fs::write(root.join("a/package.json"), original).unwrap();
        let mut args = vec!["-y", "-w", "b/same", "-w", "c/second", "--ignore-scripts"];
        if !update {
            args.push("--no-workspaces-update");
        }
        let out = invoke(root, &args, !update);
        if update {
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("EDUPLICATEWORKSPACE"), "{err}");
            assert!(err.contains("package 'same'"), "{err}");
        }
        let owner = read(root, "package.json");
        assert_eq!(owner["workspaces"], json!(["a", "b/same", "c/second"]));
        assert_eq!(read(root, "b/same/package.json")["name"], "same");
        assert_eq!(read(root, "c/second/package.json")["name"], "second");
        let previous = fs::read_to_string(root.join("a/package.json")).unwrap();
        assert_eq!(previous, original);
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 lib/commands/init.js execWorkspaces receives nopt's
// string workspace operands, including the default for a trailing switch.
#[test]
fn init_keeps_a_missing_workspace_operand_separate_from_the_delimiter() {
    for tail in [&["-w"][..], &["--workspace", "--"]] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
        let mut args = vec!["-y", "--no-workspaces-update"];
        args.extend_from_slice(tail);
        invoke(root, &args, true);
        let owner = read(root, "package.json");
        assert_eq!(owner["workspaces"], json!(["true"]));
        assert_eq!(read(root, "true/package.json")["name"], "true");
        assert!(!root.join("--").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "no args -- yes", extending
// init-package-json's extras with @npmcli/package-json normalize-data.js
// fixFilesField, fixManField and fixBundleDependenciesField.
#[test]
fn init_repairs_package_metadata_before_deduplicating_optional_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = json!({
        "name": "app",
        "files": ["abc", false, "", 42, "abc"],
        "modules": {"demo": "abc"},
        "man": "foo.1",
        "bundleDependencies": ["a", false, "", "b", "opt"],
        "dependencies": {"a": "^2.0.0", "bad": 42},
        "devDependencies": ["tool@2"],
        "optionalDependencies": ["opt@1"],
        "custom": {"policy": false},
    });
    let path = root.join("package.json");
    fs::write(&path, original.to_string()).unwrap();
    invoke(root, &["-y"], true);
    let pkg = read(root, "package.json");
    assert_eq!(pkg["files"], json!(["abc", "abc"]));
    assert!(pkg.get("modules").is_none());
    assert_eq!(pkg["man"], json!(["foo.1"]));
    assert_eq!(pkg["bundleDependencies"], json!(["a", "b", "opt"]));
    assert_eq!(pkg["dependencies"], json!({"a":"^2.0.0", "b":"*"}));
    assert_eq!(pkg["devDependencies"], json!({"tool":"2"}));
    assert_eq!(pkg["optionalDependencies"], json!({"opt":"1"}));
    assert_eq!(pkg["custom"], original["custom"]);
    let saved = fs::read(&path).unwrap();
    invoke(root, &["-y"], true);
    assert_eq!(fs::read(path).unwrap(), saved);
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/init-package-json.js
// restores the prompt answer after normalize-data.js fixDescriptionField.
#[test]
fn init_reads_manifest_readme_only_when_deriving_a_description() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    let input = r#"{"name":"demo","readme":42}"#;
    fs::write(&path, input).unwrap();
    fs::write(root.join("README.md"), "Disk fallback").unwrap();
    let out = invoke(root, &["-y"], false);
    let stderr = String::from_utf8(out.stderr).unwrap();
    let message = "description.trim is not a function";
    assert!(stderr.contains(message), "{stderr}");
    assert_eq!(fs::read_to_string(&path).unwrap(), input);
    for (description, readme, expected) in [
        (json!("Existing"), json!(42), Some("Existing")),
        (json!(42), json!(false), Some("Disk fallback")),
        (json!({}), json!("# Header\n\nHello"), Some("Hello")),
        (json!(true), json!("# Only a header"), None),
    ] {
        let data = json!({"name":"demo","description":description,"readme":readme});
        fs::write(&path, data.to_string()).unwrap();
        invoke(root, &["-y"], true);
        let pkg = read(root, "package.json");
        assert_eq!(pkg.get("description").cloned(), expected.map(Value::from));
        assert!(pkg.get("readme").is_none());
    }
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js clean() and
// lib/commands/init.js execWorkspaces resolve each trimmed selector.
#[test]
fn init_trims_repeated_workspace_operands_before_resolving_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"owner"}"#).unwrap();
    let args = [
        "-y",
        "--no-workspaces-update",
        "-w",
        "  packages/a  ",
        "--workspace=\u{feff}packages/b\t",
    ];
    invoke(root, &args, true);
    let owner = read(root, "package.json");
    assert_eq!(owner["workspaces"], json!(["packages/a", "packages/b"]));
    assert_eq!(read(root, "packages/a/package.json")["name"], "a");
    assert_eq!(read(root, "packages/b/package.json")["name"], "b");
    assert!(!root.join("  packages").exists());
    assert!(!root.join("\u{feff}packages").exists());
}

// npm/cli 7acc3775 test/lib/commands/init.js "bad package.json when setting
// workspace" and lib/commands/init.js execWorkspaces' PackageJson.normalize.
#[test]
fn workspace_owner_normalization_precedes_mkdir_and_initializer_resolution() {
    for initializer in [None, Some("demo")] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let body = json!({"name":"app","bin":[1]}).to_string();
        fs::write(root.join("package.json"), &body).unwrap();
        let mut args = vec!["-y", "-w", "packages/new", "--json", "--silent"];
        args.extend(initializer);
        let out = invoke(root, &args, false);
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["error"]["code"], "ERR_INVALID_ARG_TYPE");
        assert!(!root.join("packages").exists());
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), body);

        let file = root.join("package.json");
        fs::write(&file, "false").unwrap();
        let out = invoke(root, &args, false);
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = json!({"summary":"Can not normalize without content","detail":""});
        assert_eq!(result["error"], error);
        assert_eq!(fs::read_to_string(file).unwrap(), "false");
        assert!(!root.join("packages").exists());
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn workspace_registration_writes_the_raw_owner_after_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = json!({"name":"app","version":"1.0.0","bin":"./tool.js","_custom":"keep"});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    invoke(root, &["-y", "-w", "packages/new", "--no-bin-links"], true);
    pkg["workspaces"] = json!(["packages/new"]);
    assert_eq!(read(root, "package.json"), pkg);
    assert_eq!(read(root, "packages/new/package.json")["name"], "new");
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js passes the outer npm
// config to reifyFinish. The template itself still writes its normal text.
#[test]
fn workspace_updates_keep_the_effective_json_mode_after_template_output() {
    for json in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
        fs::write(root.join(".npmrc"), format!("json={}\n", !json)).unwrap();
        let flag = if json { "--json" } else { "--no-json" };
        let out = invoke(root, &["-y", "-w", "packages/new", flag], true);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.starts_with("Wrote to "), "{text}");
        if !json {
            assert!(text.contains("added 1 package"), "{text}");
            continue;
        }
        assert!(!text.contains("added 1 package"), "{text}");
        let start = text.rfind("\n{").unwrap();
        let summary: Value = serde_json::from_str(&text[start..]).unwrap();
        assert_eq!(summary["added"], 1);
        assert_eq!(summary["audited"], 0);
        assert_eq!(summary["funding"], 0);
        let entry = &summary["add"][0];
        assert_eq!(entry["name"], "new");
        assert!(Path::new(entry["path"].as_str().unwrap()).ends_with("node_modules/new"));
        assert!(root.join("node_modules/new/package.json").is_file());
    }
}

// npm/cli 7acc3775 init-package-json/lib/default-input.js and
// init-package-json.js select author before dropping an empty answer.
#[test]
fn init_does_not_replace_an_empty_author_object_name_with_personal_defaults() {
    for (author, expected) in [
        (json!({"name":""}), None),
        (json!({"name":[]}), None),
        (json!({"name":0}), Some("0")),
        (json!(""), Some("Default Name")),
        (Value::Null, Some("Default Name")),
    ] {
        let temp = unnamed_project();
        let root = temp.path();
        let pkg = json!({"name":"app","author":author});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        invoke(root, &["-y", "--init-author-name=Default Name"], true);
        let result = read(root, "package.json");
        assert_eq!(result.get("author"), expected.map(Value::from).as_ref());
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "npm init git spec".
// Route the translated named request through source policy without fetching it.
#[test]
fn named_hosted_initializers_reach_policy_with_the_alias_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["tool@github:owner/pkg", "tool@owner/pkg"] {
        let out = invoke(root, &["--allow-git=none", "--json", name], false);
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EALLOWGIT", "{out:?}");
        let detail = r#"Refusing to fetch "tool@github:owner/create-pkg""#;
        assert_eq!(report["error"]["detail"], detail);
    }
    assert!(!root.join("package.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 test/lib/commands/init.js "workspaces". Both init.js
// branches await recursive mkdir before invoking the template or creator.
#[test]
fn workspace_mkdir_distinguishes_a_file_from_a_blocked_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = r#"{"name":"owner"}"#;
    fs::write(root.join("package.json"), owner).unwrap();
    let file = root.join("blocked");
    fs::write(&file, "keep").unwrap();
    for (target, code) in [("blocked", "EEXIST"), ("blocked/new", "ENOTDIR")] {
        for creator in [None, Some("demo")] {
            let mut args = vec!["-y", "-w", target, "--json", "--no-color"];
            args.extend(creator);
            let out = invoke(root, &args, false);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("mod error syscall mkdir"), "{err}");
            let result: Value = serde_json::from_slice(&out.stdout).unwrap();
            let error = &result["error"];
            assert_eq!(error["code"], code, "{error}");
            let summary = error["summary"].as_str().unwrap();
            if code == "EEXIST" {
                let (first, path) = summary.split_once("\nFile exists: ").unwrap();
                assert_eq!(first, format!("EEXIST: file already exists, mkdir '{path}'"));
                assert_eq!(fs::read_to_string(path).unwrap(), "keep");
                assert!(err.contains("mod error File exists: "), "{err}");
            } else {
                assert!(summary.starts_with("ENOTDIR: not a directory, mkdir '"));
                assert_eq!(error["detail"], "");
            }
            assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
            assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), owner);
            assert!(!root.join("node_modules").exists());
            assert!(!root.join("package-lock.json").exists());
        }
    }
}

// npm/cli 7acc3775 init-package-json/lib/init-package-json.js loads with
// create:true, then normalizes the existing content before asking questions.
#[test]
fn init_normalizes_falsy_manifests_before_writing_or_registering_a_member() {
    for workspace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let owner = r#"{"name":"owner"}"#;
        let mut args = vec!["-y", "--json", "--silent"];
        let file = if workspace {
            args.extend(["-w", "lib"]);
            fs::write(root.join("package.json"), owner).unwrap();
            fs::create_dir(root.join("lib")).unwrap();
            root.join("lib/package.json")
        } else {
            root.join("package.json")
        };
        for content in ["null", "false", "0", "\"\""] {
            fs::write(&file, content).unwrap();
            let out = invoke(root, &args, false);
            let result: Value = serde_json::from_slice(&out.stdout).unwrap();
            let error = json!({"summary":"Can not normalize without content","detail":""});
            assert_eq!(result["error"], error);
            assert_eq!(fs::read_to_string(&file).unwrap(), content);
            if workspace {
                assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), owner);
            }
            assert!(!root.join("node_modules").exists());
            assert!(!root.join("package-lock.json").exists());
        }
    }
}
