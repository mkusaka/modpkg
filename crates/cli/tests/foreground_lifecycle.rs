//! npm/cli workspaces/arborist/lib/arborist/rebuild.js sortNodes and
//! linkAllBins. The foreground queue is serialized, including postinstall.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const PACKAGES: [&str; 4] = ["hook-dep", "hook.denied", "hook.dep", "hook_dep"];

fn archive(name: &str, fail_at: Option<&str>) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = json!({
        "name": name, "version":"1.0.0",
        "scripts": {
            "preinstall":"node probe.cjs",
            "install":"node probe.cjs && modpkg-hook-probe",
            "postinstall":"node probe.cjs"
        }
    });
    if let Some(event) = fail_at {
        pkg["bin"] = json!({"modpkg-optional-probe":"bin.cjs"});
        pkg["scripts"][event] = json!("node probe.cjs fail");
    } else if name != "hook.denied" {
        pkg["bin"] = json!({"modpkg-hook-probe":"bin.cjs"});
    }
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const fs = require('node:fs')
const path = require('node:path')
const e = process.env
const row = [e.npm_lifecycle_event, e.npm_package_name, e.NODE_ENV, e.npm_command]
if (process.argv[2] === 'fail') process.exitCode = 23
fs.appendFileSync(path.join(e.INIT_CWD, 'events'), JSON.stringify(row) + '\n')
"#,
    )
    .unwrap();
    fs::write(
        root.join("bin.cjs"),
        r#"#!/usr/bin/env node
const fs = require('node:fs')
const path = require('node:path')
const row = ['bin', require('./package.json').name, process.env.npm_package_name]
fs.appendFileSync(path.join(process.env.INIT_CWD, 'events'), JSON.stringify(row) + '\n')
"#,
    )
    .unwrap();
    pack(root)
}

fn pack(root: &Path) -> Vec<u8> {
    Package::load(root)
        .unwrap()
        .archive(
            &Options {
                dry_run: true,
                destination: root.to_owned(),
                ignore_scripts: true,
                foreground: false,
                workspace_prefix: None,
                global_ignore_file: None,
            },
            &[],
        )
        .unwrap()
        .data
}

fn run(root: &Path, mut command: Command, args: &[&str]) {
    let result = command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_update_notifier", "false")
        .env_remove("NODE_ENV")
        .env_remove("NODE_PATH")
        .args(args)
        .args(["--offline", "--no-audit", "--no-fund"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
}

fn native() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mod"))
}

fn oracle() -> Option<impl Fn() -> Command> {
    std::env::var_os("MODPKG_NPM_ORACLE").map(|path| {
        move || {
            let mut cmd = Command::new("node");
            cmd.arg(&path);
            cmd
        }
    })
}

#[test]
fn approved_foreground_hooks_and_shared_bin_use_english_path_order() {
    let fixture = tempfile::tempdir().unwrap();
    let seed = fixture.path();
    let mut project = json!({
        "name":"app", "version":"1.0.0", "dependencies":{}, "allowScripts":{}
    });
    for name in PACKAGES {
        let spec = format!("file:{name}.tgz");
        project["allowScripts"][spec.as_str()] = json!(name != "hook.denied");
        project["dependencies"][name] = spec.into();
        fs::write(seed.join(format!("{name}.tgz")), archive(name, None)).unwrap();
    }
    fs::write(seed.join("package.json"), project.to_string()).unwrap();
    let oracle = oracle();
    run(
        seed,
        oracle.as_ref().map_or_else(native, |npm| npm()),
        &["install", "--package-lock-only", "--ignore-scripts"],
    );
    let lock = fs::read(seed.join("package-lock.json")).unwrap();
    for action in ["ci", "install", "rebuild"] {
        let replay = |command: &dyn Fn() -> Command| {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            for name in PACKAGES {
                let file = format!("{name}.tgz");
                fs::copy(seed.join(&file), root.join(&file)).unwrap();
            }
            fs::copy(seed.join("package.json"), root.join("package.json")).unwrap();
            fs::write(root.join("package-lock.json"), &lock).unwrap();
            if action == "rebuild" {
                run(root, command(), &["ci", "--ignore-scripts", "--omit=dev"]);
                assert!(!root.join("events").exists());
                assert!(root.join("node_modules/.package-lock.json").is_file());
            }
            run(
                root,
                command(),
                &[
                    action,
                    "--foreground-scripts",
                    "--strict-allow-scripts",
                    "--omit=dev",
                ],
            );
            assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
            for name in PACKAGES {
                let manifest = root.join("node_modules").join(name).join("package.json");
                assert!(manifest.is_file());
            }
            let events: Vec<Value> = fs::read_to_string(root.join("events"))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
            (events, hidden)
        };
        let mut expected = Vec::new();
        for phase in ["preinstall", "install", "postinstall"] {
            for name in ["hook_dep", "hook-dep", "hook.dep"] {
                expected.push(json!([phase, name, "production", action]));
                if phase == "install" {
                    expected.push(json!(["bin", "hook_dep", name]));
                }
            }
        }
        let actual = replay(&native);
        assert_eq!(actual.0, expected, "{action}");
        if let Some(npm) = &oracle {
            assert_eq!(actual, replay(npm), "{action}");
        }
    }
}

#[test]
fn failed_optional_hooks_retire_their_own_bin_and_preserve_required_siblings() {
    let oracle = oracle();
    for phase in ["preinstall", "install", "postinstall"] {
        let fixture = tempfile::tempdir().unwrap();
        let seed = fixture.path();
        let app = json!({
            "name":"app","version":"1.0.0",
            "dependencies":{"hook-good":"file:good.tgz"},
            "optionalDependencies":{"hook-bad":"file:bad.tgz"},
            "allowScripts":{"file:good.tgz":true,"file:bad.tgz":true}
        });
        fs::write(seed.join("package.json"), app.to_string()).unwrap();
        fs::write(seed.join("bad.tgz"), archive("hook-bad", Some(phase))).unwrap();
        fs::write(seed.join("good.tgz"), archive("hook-good", None)).unwrap();
        run(
            seed,
            oracle.as_ref().map_or_else(native, |npm| npm()),
            &["install", "--package-lock-only", "--ignore-scripts"],
        );
        let lock = fs::read(seed.join("package-lock.json")).unwrap();
        for action in ["ci", "install"] {
            let replay = |command: Command| {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path();
                for name in ["package.json", "package-lock.json", "bad.tgz", "good.tgz"] {
                    fs::copy(seed.join(name), root.join(name)).unwrap();
                }
                run(
                    root,
                    command,
                    &[
                        action,
                        "--foreground-scripts",
                        "--strict-allow-scripts",
                        "--omit=dev",
                    ],
                );
                assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
                let modules = root.join("node_modules");
                assert!(modules.join("hook-good/package.json").is_file());
                assert!(modules.join("hook-bad").symlink_metadata().is_err());
                let bins = modules.join(".bin");
                assert!(bins.join("modpkg-hook-probe").is_file());
                for suffix in ["", ".cmd", ".ps1"] {
                    let retired = bins.join(format!("modpkg-optional-probe{suffix}"));
                    assert!(retired.symlink_metadata().is_err(), "{retired:?}");
                }
                let hidden = fs::read(modules.join(".package-lock.json")).unwrap();
                let data: Value = serde_json::from_slice(&hidden).unwrap();
                assert_eq!(
                    data["packages"]["node_modules/hook-good"]["version"],
                    "1.0.0"
                );
                assert!(data["packages"].get("node_modules/hook-bad").is_none());
                let events: Vec<Value> = fs::read_to_string(root.join("events"))
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                (events, hidden)
            };
            let mut expected = Vec::new();
            let mut active = true;
            for event in ["preinstall", "install", "postinstall"] {
                if active {
                    expected.push(json!([event, "hook-bad", "production", action]));
                    active = event != phase;
                    if event == "install" && active {
                        expected.push(json!(["bin", "hook-good", "hook-bad"]));
                    }
                }
                expected.push(json!([event, "hook-good", "production", action]));
                if event == "install" {
                    expected.push(json!(["bin", "hook-good", "hook-good"]));
                }
            }
            let actual = replay(native());
            assert_eq!(actual.0, expected, "{action} {phase}");
            if let Some(npm) = &oracle {
                assert_eq!(actual, replay(npm()), "{action} {phase}");
            }
        }
    }
}

#[test]
fn lifecycle_path_prefers_a_private_bin_over_the_root_version() {
    check_lifecycle_path(false);
}

#[test]
fn linked_bin_can_resolve_the_callers_sibling_dependency() {
    check_lifecycle_path(true);
}

fn check_lifecycle_path(linked: bool) {
    let fixture = tempfile::tempdir().unwrap();
    let seed = fixture.path();
    let app = json!({
        "name":"app","version":"1.0.0",
        "dependencies":{"consumer":"file:consumer.tgz","tool":"file:tool-1.tgz"},
        "allowScripts":{"file:consumer.tgz":true},
        "scripts":{"postinstall":"modpkg-path-probe"}
    });
    fs::write(seed.join("package.json"), app.to_string()).unwrap();
    for version in [1, 2] {
        let dir = tempfile::tempdir().unwrap();
        let tool = json!({
            "name":"tool","version":format!("{version}.0.0"),
            "bin":{"modpkg-path-probe":"bin.cjs"}
        });
        fs::write(dir.path().join("package.json"), tool.to_string()).unwrap();
        fs::write(
            dir.path().join("bin.cjs"),
            r#"#!/usr/bin/env node
const fs = require('node:fs')
const path = require('node:path')
const env = process.env
const count = env.npm_package_name === 'consumer' ? 3 : 1
const paths = env.PATH.split(path.delimiter).slice(0, count)
  .map(dir => path.relative(process.cwd(), dir).split(path.sep).join('/'))
const row = [env.npm_package_name, env.npm_lifecycle_event, require('./package.json').version, paths]
if (env.npm_package_name === 'consumer') {
  const sibling = require('modpkg-sibling/package.json')
  const first = env.NODE_PATH?.split(path.delimiter)[0]
  row.push(sibling.version, first ? path.relative(process.cwd(), first) : null)
}
fs.appendFileSync(path.join(env.INIT_CWD, 'events'), JSON.stringify(row) + '\n')
"#,
        )
        .unwrap();
        fs::write(seed.join(format!("tool-{version}.tgz")), pack(dir.path())).unwrap();
    }
    let sibling = tempfile::tempdir().unwrap();
    let data = json!({"name":"modpkg-sibling","version":"3.0.0"});
    fs::write(sibling.path().join("package.json"), data.to_string()).unwrap();
    fs::write(seed.join("sibling.tgz"), pack(sibling.path())).unwrap();
    let consumer = tempfile::tempdir().unwrap();
    let manifest = json!({
        "name":"consumer","version":"1.0.0",
        "dependencies":{"tool":"file:tool-2.tgz","modpkg-sibling":"file:sibling.tgz"},
        "scripts":{"install":"modpkg-path-probe","postinstall":"modpkg-path-probe"}
    });
    let path = consumer.path().join("package.json");
    fs::write(path, manifest.to_string()).unwrap();
    fs::write(seed.join("consumer.tgz"), pack(consumer.path())).unwrap();
    let oracle = oracle();
    run(
        seed,
        oracle.as_ref().map_or_else(native, |npm| npm()),
        &["install", "--package-lock-only", "--ignore-scripts"],
    );
    let lock = fs::read(seed.join("package-lock.json")).unwrap();
    // path.relative shares the node_modules ancestor with the root bin.
    let local = ["node_modules/.bin", "../node_modules/.bin", "../.bin"];
    let node_path = linked.then_some("..");
    let expected = [
        json!(["consumer", "install", "2.0.0", local, "3.0.0", node_path]),
        json!([
            "consumer",
            "postinstall",
            "2.0.0",
            local,
            "3.0.0",
            node_path
        ]),
        json!(["app", "postinstall", "1.0.0", ["node_modules/.bin"]]),
    ];
    for action in ["ci", "install"] {
        // Local tarball store keys include the full source path. Use the
        // same path twice, moving the first checkout and cache aside.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("app");
        let replay = |command: Command| {
            let root = path.as_path();
            fs::create_dir(root).unwrap();
            for name in [
                "package.json",
                "package-lock.json",
                "consumer.tgz",
                "sibling.tgz",
                "tool-1.tgz",
                "tool-2.tgz",
            ] {
                fs::copy(seed.join(name), root.join(name)).unwrap();
            }
            let mut args = vec![action, "--foreground-scripts", "--strict-allow-scripts"];
            if linked {
                args.push("--install-strategy=linked");
            }
            run(root, command, &args);
            if linked {
                let modules = root.join("node_modules");
                assert!(modules.join("consumer").is_symlink());
                assert!(!modules.join("modpkg-sibling").exists());
                let consumer = modules.join("consumer").canonicalize().unwrap();
                let manifest = consumer
                    .parent()
                    .unwrap()
                    .join("modpkg-sibling/package.json");
                assert!(manifest.is_file());
            }
            assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
            let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
            let events: Vec<Value> = fs::read_to_string(root.join("events"))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(events, expected, "{action}");
            hidden
        };
        let actual = replay(native());
        if let Some(npm) = &oracle {
            fs::rename(&path, tmp.path().join("native")).unwrap();
            assert_eq!(actual, replay(npm()), "{action}");
        }
    }
}

#[test]
fn workspace_selection_scopes_owner_hooks_and_separately_approved_dependencies() {
    let fixture = tempfile::tempdir().unwrap();
    let seed = fixture.path();
    let app = json!({
        "name":"project","version":"1.0.0","workspaces":["packages/*"],
        "dependencies":{"hook-good":"file:good.tgz","hook.denied":"file:denied.tgz"},
        "allowScripts":{"file:good.tgz":true,"file:denied.tgz":false}
    });
    let populate = |root: &Path| {
        fs::write(root.join("package.json"), app.to_string()).unwrap();
        for name in ["a", "b"] {
            let member = root.join("packages").join(name);
            fs::create_dir_all(&member).unwrap();
            let manifest = json!({
                "name":name,"version":"1.0.0",
                "scripts":{
                    "preinstall":"node owner.cjs","prepare":"node owner.cjs",
                    "install":"node owner.cjs","postinstall":"node owner.cjs"
                }
            });
            fs::write(member.join("package.json"), manifest.to_string()).unwrap();
            fs::write(
                member.join("owner.cjs"),
                r#"const fs = require('node:fs')
const path = require('node:path')
const e = process.env
const base = fs.realpathSync.native(e.INIT_CWD)
const member = path.relative(base, fs.realpathSync.native(process.cwd())).split(path.sep).join('/')
const row = [e.npm_lifecycle_event, e.npm_package_name, member, e.npm_command]
fs.appendFileSync(path.join(e.INIT_CWD, 'events'), JSON.stringify(row) + '\n')
"#,
            )
            .unwrap();
        }
    };
    populate(seed);
    fs::write(seed.join("good.tgz"), archive("hook-good", None)).unwrap();
    fs::write(seed.join("denied.tgz"), archive("hook.denied", None)).unwrap();
    let oracle = oracle();
    run(
        seed,
        oracle.as_ref().map_or_else(native, |npm| npm()),
        &["install", "--package-lock-only", "--ignore-scripts"],
    );
    let lock = fs::read(seed.join("package-lock.json")).unwrap();
    for action in ["ci", "install"] {
        for (flags, member, include_root) in [
            (&["--workspace=a"][..], Some("a"), false),
            (
                &["--workspace=b", "--include-workspace-root"],
                Some("b"),
                true,
            ),
            (&["--workspaces=false"], None, true),
        ] {
            let mut expected = Vec::new();
            if include_root {
                expected.extend([
                    json!(["preinstall", "hook-good", "production", action]),
                    json!(["install", "hook-good", "production", action]),
                    json!(["bin", "hook-good", "hook-good"]),
                    json!(["postinstall", "hook-good", "production", action]),
                ]);
            }
            if let Some(name) = member {
                for phase in ["preinstall", "prepare", "install", "postinstall"] {
                    expected.push(json!([phase, name, format!("packages/{name}"), action]));
                }
            }
            let replay = |command: Command| {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path();
                populate(root);
                for name in ["package-lock.json", "good.tgz", "denied.tgz"] {
                    fs::copy(seed.join(name), root.join(name)).unwrap();
                }
                let mut args = vec![
                    action,
                    "--foreground-scripts",
                    "--strict-allow-scripts",
                    "--omit=dev",
                ];
                args.extend_from_slice(flags);
                run(root, command, &args);
                assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
                let modules = root.join("node_modules");
                for name in ["a", "b"] {
                    assert_eq!(modules.join(name).is_symlink(), member == Some(name));
                }
                for name in ["hook-good", "hook.denied"] {
                    assert_eq!(modules.join(name).is_dir(), include_root, "{args:?}");
                }
                let rows: Vec<Value> = fs::read_to_string(root.join("events"))
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                assert_eq!(rows, expected, "{args:?}");
                fs::read(modules.join(".package-lock.json")).unwrap()
            };
            let actual = replay(native());
            if let Some(npm) = &oracle {
                assert_eq!(actual, replay(npm()), "{action} {flags:?}");
            }
        }
    }
}

// npm/cli workspaces/arborist/lib/arborist/build-ideal-tree.js #add
// rebases a file spec against the workspace, but not its resolved URL.
#[test]
fn workspace_archive_add_and_clean_install_use_distinct_path_bases() {
    workspace_local_add("sample.tgz", false);
}

#[test]
fn workspace_directory_add_and_clean_install_link_an_in_project_nonmember() {
    workspace_local_add("vendor/sample", true);
}

fn workspace_local_add(path: &str, link: bool) {
    let source = tempfile::tempdir().unwrap();
    let manifest = json!({"name":"sample","version":"1.2.3"});
    fs::write(source.path().join("package.json"), manifest.to_string()).unwrap();
    let bytes = pack(source.path());
    let exercise = |client: &dyn Fn() -> Command| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app =
            json!({"name":"app","version":"1.0.0","private":true,"workspaces":["packages/*"]});
        fs::write(root.join("package.json"), app.to_string()).unwrap();
        if link {
            fs::create_dir_all(root.join(path)).unwrap();
            fs::write(root.join(path).join("package.json"), manifest.to_string()).unwrap();
        } else {
            fs::write(root.join(path), &bytes).unwrap();
        }
        let spec = format!("./{path}");
        for name in ["alpha", "beta"] {
            let dir = root.join("packages").join(name);
            fs::create_dir_all(&dir).unwrap();
            let member = json!({"name":name,"version":"1.0.0"});
            let text = serde_json::to_string_pretty(&member).unwrap();
            fs::write(dir.join("package.json"), format!("{text}\n")).unwrap();
        }
        let read = |name: &str| fs::read(root.join(name)).unwrap();
        let beta = read("packages/beta/package.json");
        let mut snapshots = Vec::new();
        for args in [
            &["install", spec.as_str(), "-w", "alpha", "--ignore-scripts"][..],
            &["ci", "-w", "alpha", "--ignore-scripts"],
        ] {
            run(root, client(), args);
            let member = read("packages/alpha/package.json");
            let pkg: Value = serde_json::from_slice(&member).unwrap();
            assert_eq!(pkg["dependencies"]["sample"], format!("file:../../{path}"));
            assert_eq!(read("packages/beta/package.json"), beta);
            assert!(!root.join("node_modules/beta").exists());
            let public = read("package-lock.json");
            let hidden = read("node_modules/.package-lock.json");
            for lock in [&public, &hidden] {
                let value: Value = serde_json::from_slice(lock).unwrap();
                let sample = &value["packages"]["node_modules/sample"];
                if link {
                    assert_eq!(sample["resolved"], path);
                    assert_eq!(sample["link"], true);
                    assert_eq!(value["packages"][path]["version"], "1.2.3");
                    assert_eq!(
                        root.join("node_modules/sample").canonicalize().unwrap(),
                        root.join(path).canonicalize().unwrap()
                    );
                } else {
                    assert_eq!(sample["resolved"], "file:sample.tgz");
                }
            }
            let installed = read("node_modules/sample/package.json");
            snapshots.push((member, public, hidden, installed));
        }
        assert_eq!(snapshots[0], snapshots[1]);
        snapshots
    };
    let actual = exercise(&native);
    if let Some(npm) = oracle() {
        assert_eq!(actual, exercise(&npm));
    }
}

// npm/cli shrinkwrap.js only builds the project header on a public commit.
#[test]
fn hidden_only_installs_retain_the_loaded_header_or_leave_it_absent() {
    let exercise = |client: &dyn Fn() -> Command| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("dep")).unwrap();
        fs::write(
            root.join("dep/package.json"),
            r#"{"name":"dep","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","version":"1.2.3","dependencies":{"dep":"file:dep"}}"#,
        )
        .unwrap();
        let public = root.join("package-lock.json");
        let hidden = root.join("node_modules/.package-lock.json");
        let mut snapshots = Vec::new();
        let mut saved = None;
        for (option, header) in [
            ("--no-save", false),
            ("--no-package-lock", false),
            ("--save", true),
            ("--no-package-lock", false),
            ("--no-save", true),
        ] {
            run(root, client(), &["install", "--ignore-scripts", option]);
            let bytes = fs::read(&hidden).unwrap();
            let lock: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                lock.get("name").and_then(Value::as_str),
                header.then_some("app"),
                "{option}"
            );
            assert_eq!(
                lock.get("version").and_then(Value::as_str),
                header.then_some("1.2.3"),
                "{option}"
            );
            assert_eq!(lock["packages"]["node_modules/dep"]["link"], true);
            if option == "--save" {
                saved = Some(fs::read(&public).unwrap());
            }
            assert_eq!(fs::read(&public).ok(), saved);
            snapshots.push((bytes, saved.clone()));
        }
        snapshots
    };
    let actual = exercise(&native);
    if let Some(npm) = oracle() {
        assert_eq!(actual, exercise(&npm));
    }
}
