//! npm/cli workspaces/arborist/test/arborist/rebuild.js:1827 and
//! reify.js:1525. Prepare creates the workspace binary before bin linking.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn prepared_workspace_bin_is_callable_during_postinstall_and_repeated_ci() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/app");
    fs::create_dir_all(&member).unwrap();
    let project = json!({"name":"workspace-root","version":"1.0.0","workspaces":["packages/*"]});
    let package = json!({
        "name":"app","version":"1.0.0","bin":{"workspace-probe":"generated.cjs"},
        "scripts":{
            "preinstall":"node record.cjs","prepare":"node record.cjs",
            "install":"node record.cjs","postinstall":"workspace-probe \"from workspace\""
        }
    });
    let lock = json!({
        "name":"workspace-root","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":project,
            "node_modules/app":{"resolved":"packages/app","link":true},
            "packages/app":{"version":"1.0.0","bin":package["bin"],"hasInstallScript":true}
        }
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    fs::write(member.join("package.json"), package.to_string()).unwrap();
    let probe = include_str!("fixtures/workspace-bin.cjs");
    fs::write(member.join("record.cjs"), probe).unwrap();
    let bin = root.join("node_modules/.bin/workspace-probe");
    let generated = member.join("generated.cjs");
    let mut expected = Vec::new();
    for action in ["ci", "install", "ci"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_ignore_scripts", "false")
            .args([
                action,
                "--offline",
                "--no-audit",
                "--no-fund",
                "--strict-allow-scripts",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{action}: {output:?}");
        assert!(root.join("node_modules/.package-lock.json").is_file());
        assert!(generated.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let target = std::path::Path::new("../app/generated.cjs");
            assert_eq!(fs::read_link(&bin).unwrap(), target);
            let mode = generated.metadata().unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0);
        }
        #[cfg(windows)]
        assert!(bin.with_extension("cmd").is_file());
        for event in ["preinstall", "prepare", "install", "postinstall"] {
            expected.push(json!([event, action, package["scripts"][event]]));
        }
        let rows = fs::read_to_string(member.join("events")).unwrap();
        let actual: Vec<_> = rows
            .lines()
            .map(|line| {
                let entry: Value = serde_json::from_str(line).unwrap();
                assert_eq!(entry[3], "packages/app/package.json");
                assert_eq!(entry[4], json!(["", "", "", ""]));
                assert_eq!(
                    entry[5],
                    json!([
                        "packages/app/node_modules/.bin",
                        "packages/node_modules/.bin",
                        "node_modules/.bin"
                    ])
                );
                json!([entry[0], entry[1], entry[2]])
            })
            .collect();
        assert_eq!(actual, expected);
    }
}
