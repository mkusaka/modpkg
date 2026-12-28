//! Adapt npm/cli test/bin/npm-shim.js to @modpkg/cli's native entry point.
//! This package has one executable and no dispatch to a global npm or npx.
mod launcher_fixture;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn stage(modules: &Path) -> PathBuf {
    let package = modules.join("@modpkg/cli");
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
    launcher
}

// Capture dispatch before any CLI operation. The process and module search
// inputs are scoped to the child and the installation under test.
fn capture(launcher: &Path, prefix: &Path, args: &[&str]) -> Output {
    Command::new("node")
        .current_dir(launcher.parent().unwrap())
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .env("npm_config_prefix", prefix)
        .args([
            "--no-global-search-paths",
            "-e",
            r#"require('node:child_process').spawnSync = (bin, args, options) => {
                const { env, ...rest } = options
                const same = env.MODPKG_LAUNCHER_NODE_VERSION === process.version &&
                    Object.keys(process.env).every(key =>
                        key === 'MODPKG_LAUNCHER_NODE_VERSION' || env[key] === process.env[key])
                // Never serialize inherited environment values in test output.
                console.log(JSON.stringify({ bin, args, options: rest, same }))
                return { status: 17 }
            }
            require(process.argv[1])"#,
            "--",
        ])
        .arg(launcher)
        .args(args)
        .output()
        .unwrap()
}

fn missing_native(launcher: &Path, prefix: &Path) -> String {
    let missing = capture(launcher, prefix, &["--version"]);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(missing.stdout.is_empty());
    let message = String::from_utf8(missing.stderr).unwrap();
    let name = message
        .trim_end()
        .strip_prefix("Missing native binary for ")
        .and_then(|s| s.strip_suffix(". Install with optional dependencies enabled."))
        .unwrap();
    let metadata: Value =
        serde_json::from_str(include_str!("../../../npm/cli/package.json")).unwrap();
    assert_eq!(metadata["optionalDependencies"][name], metadata["version"]);
    name.to_owned()
}

fn install(modules: &Path, name: &str) -> PathBuf {
    let dir = modules.join(name);
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join(if cfg!(windows) { "mod.exe" } else { "mod" });
    fs::write(&file, "").unwrap();
    file
}

fn check(launcher: &Path, prefix: &Path, file: &Path, args: &[&str]) {
    let out = capture(launcher, prefix, args);
    assert_eq!(out.status.code(), Some(17), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let seen: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(seen["same"], true);
    let resolved = Path::new(seen["bin"].as_str().unwrap());
    let actual = resolved.canonicalize().unwrap();
    assert_eq!(actual, file.canonicalize().unwrap());
    assert_eq!(seen["args"], json!(args));
    assert_eq!(seen["options"], json!({"stdio":"inherit"}));
}

#[test]
fn packaged_launcher_uses_nearest_native_dependency_and_preserves_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let modules = root.join("node_modules");
    let launcher = stage(&modules);
    let name = missing_native(&launcher, root);
    let args = ["install", "--save-dev", "a b", "", "--", "--version"];
    let hoisted = install(&modules, &name);
    check(&launcher, root, &hoisted, &args);
    let nested = install(&modules.join("@modpkg/cli/node_modules"), &name);
    check(&launcher, root, &nested, &args);
}

fn check_commands(launcher: &Path, prefix: &Path, file: &Path) {
    let install = ["install", "--save-dev", "a b", ""];
    check(launcher, prefix, file, &install);
    let exec = ["exec", "--", "install", "--save-dev", "a b", ""];
    check(launcher, prefix, file, &exec);
}

// test/bin/npm-shim.js:41. A global installation must run its own native
// package even when npm's two global JavaScript entry points are present.
#[test]
fn global_mod_and_exec_ignore_sibling_npm_launchers() {
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("global prefix");
    let modules = prefix.join("node_modules");
    let npm = modules.join("npm/bin");
    fs::create_dir_all(&npm).unwrap();
    for bin in ["npm-cli.js", "npx-cli.js"] {
        fs::write(npm.join(bin), "throw new Error('unexpected fallback')").unwrap();
    }
    let launcher = stage(&modules);
    let name = missing_native(&launcher, &prefix);
    let file = install(&modules, &name);
    check_commands(&launcher, &prefix, &file);
}

// test/bin/npm-shim.js:55
#[test]
fn local_mod_and_exec_with_empty_global_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("empty prefix");
    fs::create_dir(&prefix).unwrap();
    let modules = temp.path().join("project/node_modules");
    let launcher = stage(&modules);
    let name = missing_native(&launcher, &prefix);
    let file = install(&modules, &name);
    check_commands(&launcher, &prefix, &file);
    assert_eq!(fs::read_dir(prefix).unwrap().count(), 0);
}

// test/bin/npm-shim.js:67. The package entry point does not resolve npm's
// global prefix. Missing host packages are its own dispatch error.
#[test]
fn invalid_global_prefix_cannot_redirect_mod() {
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("not a directory");
    fs::write(&prefix, "").unwrap();
    let modules = temp.path().join("project/node_modules");
    let launcher = stage(&modules);
    let name = missing_native(&launcher, &prefix);
    let file = install(&modules, &name);
    check(&launcher, &prefix, &file, &["--version"]);
}
