use std::{fs, process::Command};
#[test]
fn ignore_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("node_modules/a");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","dependencies":{"a":"*"},"allowScripts":{"a":true}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"install":"echo ran > marker"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(["rebuild", "--ignore-scripts", "--json"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!child.join("marker").exists());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["scripts"],
        serde_json::json!([])
    );
}

// npm/cli test/lib/commands/rebuild.js, using real bin links.
#[test]
fn select_bins_by_name_range_or_directory() {
    for (spec, direct, nested) in [
        ("b", true, true),
        ("b@2", false, true),
        ("file:node_modules/b", true, false),
        ("b@3", false, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("package.json"), "{}").unwrap();
        for (location, name, version) in [
            ("node_modules/a", "a", "1.0.0"),
            ("node_modules/b", "b", "1.0.0"),
            ("node_modules/a/node_modules/b", "b", "2.0.0"),
        ] {
            let child = root.join(location);
            fs::create_dir_all(&child).unwrap();
            fs::write(
                child.join("package.json"),
                serde_json::json!({"name":name,"version":version,"bin":"index.js"}).to_string(),
            )
            .unwrap();
            fs::write(child.join("index.js"), "#!/usr/bin/env node\n").unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["rebuild", spec])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "rebuilt dependencies successfully"
        );
        assert!(!root.join("node_modules/.bin/a").exists());
        assert_eq!(root.join("node_modules/.bin/b").exists(), direct, "{spec}");
        assert_eq!(
            root.join("node_modules/a/node_modules/.bin/b").exists(),
            nested,
            "{spec}"
        );
    }
}

#[test]
fn reject_non_semver_registry_and_git_specifiers() {
    let dir = tempfile::tempdir().unwrap();
    for spec in ["git+ssh://github.com/npm/arborist", "a@latest"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["rebuild", spec])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("only supports SemVer version/range specifiers"),
            "{out:?}"
        );
    }
}
