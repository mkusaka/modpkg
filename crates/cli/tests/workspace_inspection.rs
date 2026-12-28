//! Offline command comparisons for npm/cli lib/commands/{query,sbom,run,pack,pkg,version,exec,diff}.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let root = json!({
        "name":"team","version":"1.0.0","workspaces":["packages/*"],
        "dependencies":{"direct":"1"},"scripts":{"stamp":"echo ran > chosen.marker"}
    });
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let mut lock = json!({
        "name":"team","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":root,"node_modules/direct":{"version":"1.0.0"}}
    });
    for name in ["a", "b"] {
        let location = format!("packages/{name}");
        let leaf = format!("leaf-{name}");
        let member = json!({
            "name":name,"version":"1.0.0","dependencies":{(leaf.clone()):"1"},
            "scripts":{"stamp":"echo ran > chosen.marker"}
        });
        fs::create_dir_all(dir.join(&location)).unwrap();
        fs::write(dir.join(&location).join("package.json"), member.to_string()).unwrap();
        lock["packages"][&location] = member;
        lock["packages"][format!("node_modules/{name}")] = json!({"link":true,"resolved":location});
        lock["packages"][format!("node_modules/{leaf}")] = json!({"version":"1.0.0"});
    }
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    temp
}

fn names(dir: &Path, mut command: Command, args: &[&str]) -> Vec<String> {
    let output = command
        .current_dir(dir)
        .args(args)
        .arg("--package-lock-only")
        .env("npm_config_offline", "true")
        .env("npm_config_update_notifier", "false")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    let items = if args[0] == "sbom" {
        &data["packages"]
    } else {
        &data
    };
    let mut names = items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn configured_workspace_changes_query_scope_and_sbom_component_membership() {
    let temp = fixture();
    let root = temp.path();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let check = |config: &str, options: &[&str], query: &[&str], sbom: &[&str]| {
        fs::write(root.join(".npmrc"), config).unwrap();
        for (mut args, expected) in [
            (vec!["query", ":scope"], query),
            (vec!["sbom", "--sbom-format=spdx"], sbom),
        ] {
            args.extend_from_slice(options);
            let actual = names(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
            assert_eq!(actual, expected, "{config:?} {args:?}");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(actual, names(root, npm, &args), "{config:?} {args:?}");
            }
        }
    };
    check("workspaces=false\n", &[], &["team"], &["direct", "team"]);
    check("workspace[]=a\n", &[], &["a"], &["a", "leaf-a", "team"]);
    check(
        "workspace[]=a\n",
        &["--workspace=b"],
        &["b"],
        &["b", "leaf-b", "team"],
    );
    check(
        "workspaces=false\n",
        &["--workspaces"],
        &["a", "b"],
        &["a", "b", "leaf-a", "leaf-b", "team"],
    );
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(!root.join("node_modules").exists());
}

fn listing(dir: &Path, mut command: Command, args: &[&str]) -> Value {
    let output = command
        .current_dir(dir)
        .args(args)
        .arg("--json")
        .env("npm_config_offline", "true")
        .env("npm_config_update_notifier", "false")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    if args[0] == "version" {
        let mut versions = json!({});
        for name in ["a", "b", "team"] {
            if let Some(version) = data.get(name) {
                versions[name] = version.clone();
            }
        }
        return versions;
    }
    if args[0] != "pack" {
        return data;
    }
    let mut packs = json!({});
    for (name, tar) in data.as_object().unwrap() {
        assert_eq!(tar["name"], name.as_str());
        packs[name] = tar["filename"].clone();
    }
    packs
}

#[test]
fn configured_run_listings_and_pack_dry_runs_select_the_same_members() {
    let temp = fixture();
    let root = temp.path();
    let check = |config: &str, flags: &[&str], members: &[&str]| {
        fs::write(root.join(".npmrc"), config).unwrap();
        let mut scripts = json!({});
        let mut packs = json!({});
        for &member in members {
            scripts[member] = json!({"stamp":"echo ran > chosen.marker"});
            packs[member] = json!(format!("{member}-1.0.0.tgz"));
        }
        for (mut args, expected) in [
            (vec!["run"], scripts),
            (vec!["pack", "--dry-run", "--ignore-scripts"], packs),
        ] {
            args.extend_from_slice(flags);
            let actual = listing(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
            assert_eq!(actual, expected, "{config:?} {args:?}");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(actual, listing(root, npm, &args), "{config:?} {args:?}");
            }
        }
    };
    check("workspace[]=a\n", &[], &["a"]);
    check("workspace[]=a\n", &["--workspace=b"], &["b"]);
    check(
        "workspace[]=a\n",
        &["--include-workspace-root"],
        &["team", "a"],
    );
    check("workspaces=true\n", &[], &["a", "b"]);
    for name in ["a", "b", "team"] {
        assert!(!root.join(format!("{name}-1.0.0.tgz")).exists());
    }
}

#[test]
fn run_executes_only_the_configured_member_or_its_cli_replacement() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    for (flags, target) in [(vec![], "a"), (vec!["--workspace=b"], "b")] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["run", "stamp"])
            .args(flags)
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(!root.join("chosen.marker").exists());
        for name in ["a", "b"] {
            let path = root.join(format!("packages/{name}/chosen.marker"));
            assert_eq!(path.is_file(), name == target, "{path:?}");
            if name == target {
                fs::remove_file(path).unwrap();
            }
        }
    }
}

#[test]
fn pkg_and_version_report_configured_members_and_respect_cli_overrides() {
    let temp = fixture();
    let root = temp.path();
    let check = |dir: &Path, flags: &[&str], members: &[&str]| {
        let mut packages = json!({});
        let mut versions = json!({"team":"1.0.0"});
        for &name in members {
            packages[name] = json!({"name":name});
            versions[name] = json!("1.0.0");
        }
        for (mut args, expected) in [
            (vec!["pkg", "get", "name"], packages),
            (vec!["version"], versions),
        ] {
            args.extend_from_slice(flags);
            let actual = listing(dir, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
            assert_eq!(actual, expected, "{dir:?} {args:?}");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(actual, listing(dir, npm, &args), "{dir:?} {args:?}");
            }
        }
    };
    check(&root.join("packages/b"), &[], &["b"]);
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    check(root, &[], &["a"]);
    check(root, &["--workspaces"], &["a"]);
    check(&root.join("packages/b"), &[], &["a"]);
    check(root, &["--workspace=b"], &["b"]);
    check(root, &["--include-workspace-root"], &["team", "a"]);
}

#[test]
fn pkg_and_version_mutate_only_the_selected_manifest() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    let before = fs::read(root.join("package.json")).unwrap();
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for args in [
        &["pkg", "set", "description=selected"][..],
        &[
            "version",
            "patch",
            "--workspace=b",
            "--no-workspaces-update",
            "--no-git-tag-version",
            "--ignore-scripts",
        ],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
    }
    let member = |name: &str| -> Value {
        let path = root.join(format!("packages/{name}/package.json"));
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let a = member("a");
    let b = member("b");
    assert_eq!(a["description"], "selected");
    assert_eq!(a["version"], "1.0.0");
    assert!(b.get("description").is_none());
    assert_eq!(b["version"], "1.0.1");
    assert_eq!(fs::read(root.join("package.json")).unwrap(), before);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(!root.join("node_modules").exists());
}

#[test]
fn configured_exec_call_runs_in_the_selected_workspace_directory() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    for (flags, target) in [(vec![], "a"), (vec!["--workspace=b"], "b")] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .arg("exec")
            .args(flags)
            .arg("--call=echo ran > exec.marker")
            .env("npm_config_offline", "true")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(!root.join("exec.marker").exists());
        for name in ["a", "b"] {
            let path = root.join(format!("packages/{name}/exec.marker"));
            assert_eq!(path.is_file(), name == target, "{path:?}");
            if name == target {
                fs::remove_file(path).unwrap();
            }
        }
    }
    assert!(!root.join("node_modules").exists());
}

#[test]
fn diff_compares_a_local_directory_to_the_selected_members_only() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    for name in ["a", "b"] {
        fs::write(root.join(format!("packages/{name}/{name}.txt")), name).unwrap();
    }
    let baseline = root.join("baseline");
    fs::create_dir(&baseline).unwrap();
    fs::write(
        baseline.join("package.json"),
        r#"{"name":"baseline","version":"1.0.0"}"#,
    )
    .unwrap();
    let diff = |mut command: Command, flags: &[&str]| {
        let output = command
            .current_dir(root)
            .arg("diff")
            .args(flags)
            .arg(format!("--diff={}", baseline.display()))
            .args(["--diff-name-only", "a.txt", "b.txt"])
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        assert!(output.status.success(), "{flags:?} {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    for (flags, expected) in [(vec![], "a.txt"), (vec!["--workspace=b"], "b.txt")] {
        let actual = diff(Command::new(env!("CARGO_BIN_EXE_mod")), &flags);
        assert_eq!(actual.trim(), expected, "{flags:?}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, diff(npm, &flags), "{flags:?}");
        }
    }
}

#[test]
fn config_only_queries_and_sboms_read_the_selected_locked_dependencies() {
    let temp = fixture();
    let root = temp.path();
    fs::write(
        root.join(".npmrc"),
        "workspace[]=a\npackage-lock-only=true\nsbom-format=cyclonedx\nsbom-type=application\n",
    )
    .unwrap();
    let inspect = |mut cmd: Command, args: &[&str]| {
        let output = cmd
            .current_dir(root)
            .args(args)
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        let (items, kind) = if args[0] == "query" {
            (&data, Value::Null)
        } else if data["bomFormat"] == "CycloneDX" {
            (
                &data["components"],
                data["metadata"]["component"]["type"].clone(),
            )
        } else {
            (
                &data["packages"],
                data["packages"][0]["primaryPackagePurpose"].clone(),
            )
        };
        let mut names: Vec<_> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap())
            .collect();
        names.sort_unstable();
        json!([kind, names])
    };
    for (args, expected) in [
        (vec!["query", "#leaf-a"], json!([null, ["leaf-a"]])),
        (
            vec!["query", "#leaf-a", "--no-package-lock-only"],
            json!([null, []]),
        ),
        (vec!["sbom"], json!(["application", ["a", "leaf-a"]])),
        (
            vec!["sbom", "--sbom-format=spdx", "--sbom-type=framework"],
            json!(["FRAMEWORK", ["a", "leaf-a", "team"]]),
        ),
    ] {
        let actual = inspect(Command::new(env!("CARGO_BIN_EXE_mod")), &args);
        assert_eq!(actual, expected, "{args:?}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, inspect(npm, &args), "{args:?}");
        }
    }
    assert!(!root.join("node_modules").exists());
}

#[test]
fn configured_query_expectations_check_the_selected_result_count() {
    let temp = fixture();
    let root = temp.path();
    for (setting, override_flag, warning) in [
        (
            "expect-results=false",
            "--expect-results",
            "Expected no results, got 1",
        ),
        (
            "expect-result-count=2",
            "--expect-result-count=1",
            "Expected 2 results, got 1",
        ),
    ] {
        fs::write(root.join(".npmrc"), format!("workspace[]=a\n{setting}\n")).unwrap();
        let check = |mut cmd: Command, replace: bool| {
            cmd.current_dir(root)
                .args(["query", ":scope", "--package-lock-only"])
                .env("npm_config_offline", "true")
                .env("npm_config_update_notifier", "false");
            if replace {
                cmd.arg(override_flag);
            }
            let output = cmd.output().unwrap();
            let status = if replace { 0 } else { 1 };
            assert_eq!(output.status.code(), Some(status), "{setting}: {output:?}");
            let items: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0]["name"], "a");
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(stderr.contains(warning), !replace, "{setting}: {stderr}");
        };
        for replace in [false, true] {
            check(Command::new(env!("CARGO_BIN_EXE_mod")), replace);
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                check(npm, replace);
            }
        }
    }
}

#[test]
fn selected_sbom_resolves_configured_omit_and_explicit_include() {
    let temp = fixture();
    let root = temp.path();
    let lock_path = root.join("package-lock.json");
    let mut lock: Value = serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
    let member = &mut lock["packages"]["packages/a"];
    member["optionalDependencies"] = json!({"leaf-a":"1"});
    member.as_object_mut().unwrap().remove("dependencies");
    fs::write(root.join("packages/a/package.json"), member.to_string()).unwrap();
    lock["packages"]["node_modules/leaf-a"]["optional"] = json!(true);
    fs::write(&lock_path, lock.to_string()).unwrap();
    fs::write(root.join(".npmrc"), "workspace[]=a\nomit[]=optional\n").unwrap();

    let check = |flags: &[&str], expected: &[&str]| {
        let mut args = vec!["sbom", "--sbom-format=spdx"];
        args.extend_from_slice(flags);
        let actual = names(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
        assert_eq!(actual, expected, "{args:?}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, names(root, npm, &args), "{args:?}");
        }
    };
    check(&[], &["a", "team"]);
    check(&["--include=optional"], &["a", "leaf-a", "team"]);
    check(&["--omit", "dev"], &["a", "leaf-a", "team"]);
    check(&["--omit=optional", "--omit=dev"], &["a", "team"]);
}

#[test]
fn locked_query_matches_complete_member_and_dependency_records() {
    let temp = fixture();
    check_member_records(temp.path(), "--package-lock-only");
}

#[test]
fn actual_query_follows_workspace_links_and_keeps_logical_edge_locations() {
    let temp = fixture();
    let root = temp.path();
    fs::remove_file(root.join("package-lock.json")).unwrap();
    let modules = root.join("node_modules");
    for name in ["direct", "leaf-a", "leaf-b"] {
        let path = modules.join(name);
        fs::create_dir_all(&path).unwrap();
        let package = json!({"name":name,"version":"1.0.0"});
        fs::write(path.join("package.json"), package.to_string()).unwrap();
    }
    for name in ["a", "b"] {
        let link = modules.join(name);
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("../packages/{name}"), link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(root.join("packages").join(name), link).unwrap();
    }
    check_member_records(root, "--no-package-lock-only");
    assert!(!root.join("package-lock.json").exists());
    assert!(!modules.join(".package-lock.json").exists());
}

fn check_member_records(root: &Path, mode: &str) {
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    let records = |mut command: Command, selector: &str, flags: &[&str]| {
        let output = command
            .current_dir(root)
            .args(["query", selector, mode])
            .args(flags)
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        assert!(output.status.success(), "{selector} {flags:?}: {output:?}");
        serde_json::from_slice::<Vec<Value>>(&output.stdout).unwrap()
    };
    for (flags, name) in [(vec![], "a"), (vec!["--workspace=b"], "b")] {
        let workspace = format!("packages/{name}");
        let dependency = format!("node_modules/leaf-{name}");
        let selector = format!("#leaf-{name}");
        for query in [":scope", selector.as_str()] {
            let items = records(Command::new(env!("CARGO_BIN_EXE_mod")), query, &flags);
            assert_eq!(items.len(), 1, "{query} {flags:?}: {items:?}");
            let item = &items[0];
            let location = if query == ":scope" {
                assert_eq!(item["to"], json!([dependency]));
                &workspace
            } else {
                assert_eq!(item["from"], json!([workspace]));
                &dependency
            };
            assert_eq!(item["location"], location.as_str());
            assert_eq!(item["path"], item["realpath"]);
            let path = item["path"].as_str().unwrap();
            assert!(Path::new(path).is_absolute(), "{path:?}");
            let suffix = location.replace('/', std::path::MAIN_SEPARATOR_STR);
            assert!(path.ends_with(&suffix), "{path:?} {suffix:?}");
            assert_eq!(item["version"], "1.0.0");
            assert_eq!(item["dev"], false);
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(oracle);
                assert_eq!(items, records(npm, query, &flags), "{query} {flags:?}");
            }
        }
    }
}

#[test]
fn workspace_scripts_match_native_paths_hook_policy_and_forwarded_arguments() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    for name in ["a", "b"] {
        let member = root.join("packages").join(name);
        let package = json!({
            "name":name,"version":"1.0.0",
            "scripts":{
                "preprobe":"node probe.cjs",
                "probe":"node probe.cjs",
                "postprobe":"node probe.cjs"
            }
        });
        fs::write(member.join("package.json"), package.to_string()).unwrap();
        // Record only the script contract, never the inherited environment.
        fs::write(
            member.join("probe.cjs"),
            r#"const { env, argv } = process
const path = require('node:path')
const entry = {
  event: env.npm_lifecycle_event,
  script: env.npm_lifecycle_script,
  name: env.npm_package_name,
  version: env.npm_package_version,
  manifest: env.npm_package_json,
  prefix: env.npm_config_local_prefix,
  initial: env.INIT_CWD,
  cwd: process.cwd(),
  bin: env.PATH.split(path.delimiter)[0],
  ignore: env.npm_config_ignore_scripts || '',
  args: argv.slice(2)
}
require('node:fs').appendFileSync('events.ndjson', JSON.stringify(entry) + '\n')
"#,
        )
        .unwrap();
    }
    let run = |mut cmd: Command, name: &str, ignore: bool| {
        cmd.current_dir(root)
            .arg("run")
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .env_remove("npm_config_ignore_scripts");
        if ignore {
            cmd.args(["--ignore-scripts", "--workspace=b"]);
        }
        let other = if name == "a" { "b" } else { "a" };
        let forwarded = format!("--workspace={other}");
        let result = cmd.args(["probe", "--", &forwarded]).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let member = root.join("packages").join(name);
        let trace = member.join("events.ndjson");
        assert!(!root.join("events.ndjson").exists());
        let sibling = root.join("packages").join(other);
        assert!(!sibling.join("events.ndjson").exists());
        let events: Vec<Value> = fs::read_to_string(&trace)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        fs::remove_file(trace).unwrap();
        let hooks = if ignore {
            vec!["probe"]
        } else {
            vec!["preprobe", "probe", "postprobe"]
        };
        assert_eq!(events.len(), hooks.len(), "{events:?}");
        for (event, hook) in events.iter().zip(hooks) {
            let origin = Path::new(event["initial"].as_str().unwrap());
            assert_eq!(origin.canonicalize().unwrap(), root.canonicalize().unwrap());
            let cwd = origin.join("packages").join(name);
            assert_eq!(event["event"], hook);
            assert_eq!(event["script"], "node probe.cjs");
            assert_eq!(event["name"], name);
            assert_eq!(event["version"], "1.0.0");
            assert_eq!(event["prefix"], json!(origin));
            assert_eq!(event["cwd"], json!(cwd));
            assert_eq!(event["manifest"], json!(cwd.join("package.json")));
            assert_eq!(event["bin"], json!(cwd.join("node_modules").join(".bin")));
            let args = if hook == "probe" {
                json!([forwarded])
            } else {
                json!([])
            };
            assert_eq!(event["args"], args);
        }
        events
    };
    for (name, ignore) in [("a", false), ("b", true)] {
        let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")), name, ignore);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, run(npm, name, ignore));
        }
    }
}

#[test]
fn member_relative_selectors_do_not_silently_expand_to_root_paths() {
    let temp = fixture();
    let root = temp.path();
    let cwd = root.join("packages").join("b");
    let read = |mut command: Command, selector: &str, expected: Option<&str>| {
        let output = command
            .current_dir(&cwd)
            .args(["pkg", "get", "name", "--json"])
            .arg(format!("--workspace={selector}"))
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        if let Some(name) = expected {
            assert!(output.status.success(), "{selector}: {output:?}");
            let map: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(map, json!({(name):{"name":name}}), "{selector}");
        } else {
            assert!(!output.status.success(), "{selector}: {output:?}");
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                error.contains("No workspaces found"),
                "{selector}: {output:?}"
            );
        }
    };
    for (selector, expected) in [
        (".", Some("b")),
        ("../a", Some("a")),
        ("..", Some("a")),
        ("packages/a", None),
        ("packages", None),
    ] {
        read(Command::new(env!("CARGO_BIN_EXE_mod")), selector, expected);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            read(npm, selector, expected);
        }
    }

    let paths = [
        root.join("package.json"),
        root.join("packages/a/package.json"),
        cwd.join("package.json"),
    ];
    let manifests = || paths.each_ref().map(|path| fs::read(path).unwrap());
    let before = manifests();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&cwd)
        .args(["pkg", "set", "description=changed", "--workspace=packages"])
        .output()
        .unwrap();
    assert!(!result.status.success(), "{result:?}");
    assert_eq!(manifests(), before);
}

#[test]
fn workspace_parent_wildcards_skip_dot_directories_without_hiding_explicit_members() {
    let temp = fixture();
    let root = temp.path();
    let project = json!({
        "name":"team",
        "workspaces":["packages/*","packages/.hidden","groups/visible/app","groups/.private/app"]
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    for (path, name) in [
        ("packages/.hidden", "hidden"),
        ("groups/visible/app", "visible"),
        ("groups/.private/app", "private-app"),
    ] {
        fs::create_dir_all(root.join(path)).unwrap();
        let package = json!({"name":name,"version":"1.0.0"});
        fs::write(root.join(path).join("package.json"), package.to_string()).unwrap();
    }
    for (selector, names) in [
        ("packages", vec!["a", "b"]),
        ("packages/.hidden", vec!["hidden"]),
        ("hidden", vec!["hidden"]),
        ("groups/*", vec!["visible"]),
        ("groups/.private", vec!["private-app"]),
    ] {
        let mut expected = json!({});
        for name in names {
            expected[name] = json!({"name":name});
        }
        let flag = format!("--workspace={selector}");
        let args = ["pkg", "get", "name", &flag];
        let actual = listing(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
        assert_eq!(actual, expected, "{selector}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, listing(root, npm, &args), "{selector}");
        }
    }
}

#[test]
fn same_named_member_replaces_the_root_without_running_a_second_edit() {
    let temp = fixture();
    let root = temp.path();
    let project = json!({"name":"a","description":"project","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::remove_file(root.join("package-lock.json")).unwrap();
    for name in ["a", "b"] {
        let path = root.join("packages").join(name).join("package.json");
        let package = json!({"name":name,"description":format!("member-{name}")});
        fs::write(path, package.to_string()).unwrap();
    }
    let check = |dir: &Path, flags: &[&str], expected: &str| {
        let read = |mut cmd: Command| {
            let result = cmd
                .current_dir(dir)
                .args(["pkg", "get", "description"])
                .args(flags)
                .env("npm_config_offline", "true")
                .env("npm_config_update_notifier", "false")
                .output()
                .unwrap();
            assert!(result.status.success(), "{flags:?}: {result:?}");
            String::from_utf8(result.stdout).unwrap()
        };
        let actual = read(Command::new(env!("CARGO_BIN_EXE_mod")));
        assert_eq!(actual, expected, "{flags:?}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, read(npm), "{flags:?}");
        }
    };
    check(
        root,
        &["--workspace=a", "--include-workspace-root"],
        "a member-a\n",
    );
    check(
        &root.join("packages/a"),
        &["--include-workspace-root"],
        "a member-a\n",
    );
    fs::write(root.join(".npmrc"), "include-workspace-root=true\n").unwrap();
    check(
        root,
        &["--workspace=b", "--workspace=a"],
        "a member-a\nb member-b\n",
    );
    let before = fs::read(root.join("package.json")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["pkg", "set", "description=changed", "--workspace=a"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read(root.join("package.json")).unwrap(), before);
    for (name, expected) in [("a", "changed"), ("b", "member-b")] {
        let path = root.join("packages").join(name).join("package.json");
        let manifest: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(manifest["description"], expected);
    }
}

#[test]
fn pkg_get_selects_a_bom_prefixed_workspace_manifest_by_package_name() {
    let temp = fixture();
    let root = temp.path();
    let path = root.join("packages/a/package.json");
    let source = "\u{feff}{\"name\":\"renamed\",\"version\":\"1.0.0\"}\n";
    fs::write(&path, source).unwrap();
    let args = ["pkg", "get", "name", "--workspace=renamed"];
    let actual = listing(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
    assert_eq!(actual, json!({"renamed":{"name":"renamed"}}));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(oracle);
        assert_eq!(actual, listing(root, npm, &args));
    }
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn overlapping_workspace_exclusions_do_not_broaden_command_scope() {
    let temp = fixture();
    let root = temp.path();
    let args = ["pkg", "get", "name", "--workspaces"];
    for (gap, expected) in [
        (false, json!({"b":{"name":"b"}})),
        (true, json!({"a":{"name":"a"},"b":{"name":"b"}})),
    ] {
        let mut patterns = vec!["packages/*", "!packages/a"];
        if gap {
            patterns.push("!packages/other");
        }
        patterns.extend(["!packages/a", "packages/a"]);
        let pkg = json!({"name":"team","workspaces":patterns});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let actual = listing(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
        assert_eq!(actual, expected);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, listing(root, npm, &args));
        }
    }
}

#[test]
fn workspace_output_orders_paths_by_english_collation_within_each_pattern() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = json!({"name":"team","workspaces":["packages/z","packages/*"]});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    for (path, name) in [
        ("a.a", "dot"),
        ("a-a", "dash"),
        ("a_a", "underscore"),
        ("z", "last"),
    ] {
        let dir = root.join("packages").join(path);
        fs::create_dir_all(&dir).unwrap();
        let package = json!({"name":name,"description":path});
        fs::write(dir.join("package.json"), package.to_string()).unwrap();
    }
    let read = |mut cmd: Command| {
        let result = cmd
            .current_dir(root)
            .args(["pkg", "get", "description", "--workspaces"])
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let actual = read(Command::new(env!("CARGO_BIN_EXE_mod")));
    assert_eq!(actual, "last z\nunderscore a_a\ndash a-a\ndot a.a\n");
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(oracle);
        assert_eq!(actual, read(npm));
    }
}

#[test]
fn one_of_extglobs_select_workspace_declarations_and_parent_filters() {
    let temp = fixture();
    let root = temp.path();
    let project = json!({"name":"team","workspaces":["@(apps|packages|tools)/*","!packages/b"]});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    for name in ["apps", "tools", "other"] {
        let dir = root.join(name).join("child");
        fs::create_dir_all(&dir).unwrap();
        let package = json!({"name":name});
        fs::write(dir.join("package.json"), package.to_string()).unwrap();
    }
    for (flag, names) in [
        ("--workspaces", vec!["a", "apps", "tools"]),
        ("--workspace=@(apps|packages)", vec!["a", "apps"]),
        ("--workspace=@(tools)", vec!["tools"]),
    ] {
        let args = ["pkg", "get", "name", flag];
        let mut expected = json!({});
        for name in names {
            expected[name] = json!({"name":name});
        }
        let actual = listing(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args);
        assert_eq!(actual, expected, "{flag}");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, listing(root, npm, &args), "{flag}");
        }
    }
}

#[test]
fn workspace_parent_filters_keep_explicit_dot_components() {
    let temp = fixture();
    let root = temp.path();
    let project = json!({"name":"team","workspaces":["direct","packages/*"]});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::create_dir(root.join("direct")).unwrap();
    fs::write(root.join("direct/package.json"), r#"{"name":"app"}"#).unwrap();
    let read = |mut command: Command, filter: &str, expected: Option<&Value>| {
        let result = command
            .current_dir(root)
            .args(["pkg", "get", "name", "--json"])
            .arg(format!("--workspace={filter}"))
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap();
        if let Some(expected) = expected {
            assert!(result.status.success(), "{filter}: {result:?}");
            let value: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(&value, expected, "{filter}");
        } else {
            assert!(!result.status.success(), "{filter}: {result:?}");
            let err = String::from_utf8_lossy(&result.stderr);
            assert!(err.contains("No workspaces found"), "{filter}: {result:?}");
        }
    };
    let direct = json!({"app":{"name":"app"}});
    let nested = json!({"a":{"name":"a"},"b":{"name":"b"}});
    for (filter, expected) in [
        ("./", Some(&direct)),
        ("./packages", Some(&nested)),
        (".//packages//", Some(&nested)),
        ("././packages", None),
    ] {
        read(Command::new(env!("CARGO_BIN_EXE_mod")), filter, expected);
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            read(npm, filter, expected);
        }
    }
}
