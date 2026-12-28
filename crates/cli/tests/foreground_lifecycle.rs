//! npm/cli workspaces/arborist/lib/arborist/rebuild.js sortNodes and
//! linkAllBins. The foreground queue is serialized, including postinstall.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const PACKAGES: [&str; 4] = ["hook-dep", "hook.denied", "hook.dep", "hook_dep"];

fn archive(name: &str) -> Vec<u8> {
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
    if name != "hook.denied" {
        pkg["bin"] = json!({"modpkg-hook-probe":"bin.cjs"});
    }
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("probe.cjs"),
        r#"const fs = require('node:fs')
const path = require('node:path')
const e = process.env
const row = [e.npm_lifecycle_event, e.npm_package_name, e.NODE_ENV, e.npm_command]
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
        fs::write(seed.join(format!("{name}.tgz")), archive(name)).unwrap();
    }
    fs::write(seed.join("package.json"), project.to_string()).unwrap();
    let native = || Command::new(env!("CARGO_BIN_EXE_mod"));
    let oracle = std::env::var_os("MODPKG_NPM_ORACLE").map(|path| {
        move || {
            let mut cmd = Command::new("node");
            cmd.arg(&path);
            cmd
        }
    });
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
