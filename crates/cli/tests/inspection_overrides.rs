//! CLI-level checks for Node.overridden and Node.satisfies in npm/cli.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn package(dir: &Path, manifest: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}

fn compare(root: &Path, args: &[&str]) -> String {
    let run = |mut command: Command| {
        let home = tempfile::tempdir().unwrap();
        command.current_dir(root).env_clear();
        for key in [
            "PATH",
            "SystemRoot",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let result = command
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("npm_config_userconfig", home.path().join("user.npmrc"))
            .env("npm_config_globalconfig", home.path().join("global.npmrc"))
            .env("npm_config_update_notifier", "false")
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?} {result:?}");
        assert!(result.stderr.is_empty(), "{args:?} {result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm), "{args:?}");
    }
    actual
}

#[test]
fn rewritten_edges_and_overridden_nodes_have_distinct_flags() {
    // Extend npm/cli test/lib/commands/ls.js:226 with a range override.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("test-overridden");
    package(
        &root.join("node_modules/foo"),
        json!({
            "name":"foo","version":"1.0.0","dependencies":{"bar":"^2.0.0"}
        }),
    );
    package(
        &root.join("node_modules/bar"),
        json!({"name":"bar","version":"1.0.0"}),
    );
    for (rule, expected) in [("1.0.0", true), ("^1.0.0", false)] {
        package(
            &root,
            json!({
                "name":"test-overridden","version":"1.0.0",
                "dependencies":{"foo":"^1.0.0"},"overrides":{"bar":rule}
            }),
        );
        let lines = compare(&root, &["ls", "--all", "--parseable", "--long"]);
        assert_eq!(
            lines.lines().last().unwrap().ends_with(":OVERRIDDEN"),
            expected
        );
        let explanation: Value =
            serde_json::from_str(&compare(&root, &["why", "--json", "bar"])).unwrap();
        let node = &explanation[0];
        assert_eq!(node["overridden"], expected);
        let edge = &node["dependents"][0];
        assert_eq!(edge["spec"], rule);
        assert_eq!(edge["rawSpec"], "^2.0.0");
        assert_eq!(edge["overridden"], true);
    }
}

#[test]
fn ls_filters_install_names_and_explain_filters_package_names() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    package(
        &root,
        json!({
            "name":"app","version":"1.0.0",
            "dependencies":{"alias":"npm:real@^1.0.0"}
        }),
    );
    package(
        &root.join("node_modules/alias"),
        json!({"name":"real","version":"1.2.0"}),
    );
    for filter in ["alias", "alias@^1.0.0", "alias@npm:real@^1"] {
        let lines = compare(&root, &["list", "--parseable", "--long", filter]);
        assert_eq!(lines.lines().count(), 1);
        assert!(
            lines.trim_end().ends_with(":alias@npm:real@1.2.0"),
            "{lines}"
        );
    }
    let explanation: Value =
        serde_json::from_str(&compare(&root, &["explain", "real", "--json"])).unwrap();
    assert_eq!(explanation[0]["location"], "node_modules/alias");
    assert_eq!(explanation[0]["dependents"][0]["name"], "alias");
}

#[test]
fn long_json_preserves_manifest_identity_and_javascript_key_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    package(
        &root,
        json!({
            "name":"app","version":"1.0.0","dependencies":{
                "alias":"npm:real@^1.0.0","10":"1.0.0","2":"1.0.0"
            }
        }),
    );
    for name in ["10", "2"] {
        package(
            &root.join("node_modules").join(name),
            json!({"name":name,"version":"1.0.0"}),
        );
    }
    package(
        &root.join("node_modules/alias"),
        json!({
            "description":"Alias metadata","name":"real","version":"1.2.0",
            "extra":{"x":2.0,"10":"ten","2":"two"}
        }),
    );
    for flags in [&["ls", "--json", "--long"][..], &["ll", "--json"][..]] {
        let output: Value = serde_json::from_str(&compare(&root, flags)).unwrap();
        let deps = &output["dependencies"];
        assert_eq!(
            deps.as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["2", "10", "alias"]
        );
        assert_eq!(deps["alias"]["name"], "real");
        assert_eq!(deps["alias"]["_id"], "real@1.2.0");
        assert_eq!(deps["alias"]["extra"]["x"].as_i64(), Some(2));
        assert_eq!(deps["alias"]["devDependencies"], json!({}));
        assert_eq!(deps["alias"]["peerDependencies"], json!({}));
    }
}
