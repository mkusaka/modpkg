//! Adapt npm/cli test/bin/npm-shim.js to @modpkg/cli's native entry point.
//! This package has one executable and no dispatch to a global npm or npx.
mod launcher_fixture;
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn packaged_launcher_uses_nearest_native_dependency_and_preserves_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let package = root.join("node_modules/@modpkg/cli");
    fs::create_dir_all(package.join("bin")).unwrap();
    launcher_fixture::install_helpers(&package);
    fs::write(
        package.join("package.json"),
        include_str!("../../../npm/cli/package.json"),
    )
    .unwrap();
    let launcher = package.join("bin/mod.cjs");
    fs::write(&launcher, include_bytes!("../../../npm/cli/bin/mod.cjs")).unwrap();
    let metadata: Value =
        serde_json::from_str(include_str!("../../../npm/cli/package.json")).unwrap();
    assert_eq!(metadata["bin"], json!({"mod":"bin/mod.cjs"}));
    // Record native dispatch without executing a mocked binary. Exercise the
    // published JS as-is, including its resolution and failure handling.
    let run = || {
        Command::new("node")
            .current_dir(root)
            .args([
                "--no-global-search-paths",
                "-e",
                r#"require('node:child_process').spawnSync = (bin, args, options) => {
                    console.log(JSON.stringify({ bin, args, options }))
                    return { status: 17 }
                }
                require(process.argv[1])"#,
                "--",
            ])
            .arg(&launcher)
            .args(["install", "--save-dev", "a b", "", "--", "--version"])
            .output()
            .unwrap()
    };
    let missing = run();
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(missing.stdout.is_empty());
    let message = String::from_utf8(missing.stderr).unwrap();
    let name = message
        .strip_prefix("Missing native binary for ")
        .and_then(|s| s.split_once(". Install with optional dependencies enabled."))
        .unwrap()
        .0;
    assert_eq!(metadata["optionalDependencies"][name], metadata["version"]);
    // A hoisted package is visible first. A nested dependency, when
    // installed, must take precedence over that hoisted copy.
    for prefix in [root, package.as_path()] {
        let dir = prefix.join("node_modules").join(name);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(if cfg!(windows) { "mod.exe" } else { "mod" });
        fs::write(&file, "").unwrap();
        let out = run();
        assert_eq!(out.status.code(), Some(17), "{out:?}");
        assert!(out.stderr.is_empty());
        let seen: Value = serde_json::from_slice(&out.stdout).unwrap();
        let resolved = std::path::Path::new(seen["bin"].as_str().unwrap());
        assert_eq!(
            resolved.canonicalize().unwrap(),
            file.canonicalize().unwrap()
        );
        assert_eq!(
            seen["args"],
            json!(["install", "--save-dev", "a b", "", "--", "--version"])
        );
        assert_eq!(seen["options"], json!({"stdio":"inherit"}));
    }
}
