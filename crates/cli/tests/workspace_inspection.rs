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
    let root = temp.path();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    let records = |mut command: Command, selector: &str, flags: &[&str]| {
        let output = command
            .current_dir(root)
            .args(["query", selector, "--package-lock-only"])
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
