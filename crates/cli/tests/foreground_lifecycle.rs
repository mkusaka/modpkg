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
                assert_eq!(data["packages"]["node_modules/hook-good"]["version"], "1.0.0");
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
fs.appendFileSync(path.join(env.INIT_CWD, 'events'), JSON.stringify(row) + '\n')
"#,
        )
        .unwrap();
        fs::write(seed.join(format!("tool-{version}.tgz")), pack(dir.path())).unwrap();
    }
    let consumer = tempfile::tempdir().unwrap();
    let manifest = json!({
        "name":"consumer","version":"1.0.0","dependencies":{"tool":"file:tool-2.tgz"},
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
    let expected = [
        json!(["consumer", "install", "2.0.0", local]),
        json!(["consumer", "postinstall", "2.0.0", local]),
        json!(["app", "postinstall", "1.0.0", ["node_modules/.bin"]]),
    ];
    for action in ["ci", "install"] {
        let replay = |command: Command| {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            for name in [
                "package.json",
                "package-lock.json",
                "consumer.tgz",
                "tool-1.tgz",
                "tool-2.tgz",
            ] {
                fs::copy(seed.join(name), root.join(name)).unwrap();
            }
            run(
                root,
                command,
                &[action, "--foreground-scripts", "--strict-allow-scripts"],
            );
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
            assert_eq!(actual, replay(npm()), "{action}");
        }
    }
}
