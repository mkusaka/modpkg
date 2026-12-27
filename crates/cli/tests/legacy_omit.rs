//! npm/cli workspaces/config/lib/definitions/definitions.js buildOmitList.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn only_also_and_dev_drive_the_installed_tree() {
    let project = json!({
        "name":"project","version":"1.0.0","devDependencies":{"dev":"file:vendor/dev"}
    });
    let lock = json!({
        "name":"project","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":project,
            "node_modules/dev":{"resolved":"vendor/dev","link":true},
            "vendor/dev":{"version":"1.0.0","dev":true}
        }
    })
    .to_string();
    for (flags, present) in [
        ("ci --only prod", false),
        ("--only production ci --production=false", false),
        ("ci --omit dev --also development", true),
        ("ci --only prod --dev", true),
        ("ci --only prod --include dev", true),
        ("ci --production --no-dev", false),
        ("--also dev ci --only=prod", true),
        ("ci --only=prod --no-dev", false),
        ("install --only production", false),
        ("install --only prod --dev true", true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("vendor/dev")).unwrap();
        fs::write(
            root.join("vendor/dev/package.json"),
            r#"{"name":"dev","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), &lock).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NODE_ENV", "development")
            .env("npm_config_cache", root.join("cache"))
            .args(flags.split_ascii_whitespace())
            .args(["--offline", "--ignore-scripts", "--no-audit", "--no-fund"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{flags}: {output:?}");
        assert_eq!(
            root.join("node_modules/dev/package.json").is_file(),
            present,
            "{flags}"
        );
        if flags.split_ascii_whitespace().any(|v| v == "ci") {
            let after = fs::read_to_string(root.join("package-lock.json")).unwrap();
            assert_eq!(after, lock);
        }
    }
}
