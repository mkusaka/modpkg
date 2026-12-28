//! npm/cli lib/commands/explain.js resolves getNodes paths from the invocation
//! directory, but exact inventory keys are relative to npm.prefix.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    let dep = root.join("node_modules/@example/tool");
    fs::create_dir_all(&dep).unwrap();
    fs::create_dir_all(root.join("src/nested")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"@example/tool":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"@example/tool","version":"1.2.0"}"#,
    )
    .unwrap();
    temp
}

fn compare(root: &Path, args: &[&str]) {
    let run = |mut command: Command| {
        let home = tempfile::tempdir().unwrap();
        command.current_dir(root.join("src/nested")).env_clear();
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
            .arg("--json")
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?} {result:?}");
        assert!(result.stderr.is_empty(), "{args:?} {result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    let doc: Value = serde_json::from_str(&actual).unwrap();
    assert_eq!(doc.as_array().unwrap().len(), 1);
    assert_eq!(doc[0]["name"], "@example/tool");
    assert_eq!(doc[0]["location"], "node_modules/@example/tool");
    assert_eq!(doc[0]["version"], "1.2.0");
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm), "{args:?}");
    }
}

#[test]
fn why_resolves_relative_paths_without_requiring_intermediate_directories() {
    let temp = project();
    let root = temp.path().join("app");
    compare(
        &root,
        &["why", "../../node_modules/absent/../@example/tool/"],
    );
    compare(&root, &["explain", r"..\..\node_modules\@example\tool"]);
    compare(
        &root,
        &["--prefix=../..", "why", "../../node_modules/@example/tool"],
    );
}

#[test]
fn scoped_names_ranges_and_locations_select_the_same_node_once() {
    let temp = project();
    let root = temp.path().join("app");
    compare(&root, &["explain", "@example/tool"]);
    compare(&root, &["why", "@example/tool@^1"]);
    compare(&root, &["explain", "node_modules/@example/tool/"]);
    let absolute = root.join("node_modules/@example/tool");
    compare(
        &root,
        &[
            "why",
            absolute.to_str().unwrap(),
            "@example/tool",
            "../../node_modules/@example/tool",
        ],
    );
}
