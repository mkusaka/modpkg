//! Local fixtures from npm/cli workspaces/libnpmexec/test/local.js.
//! Use local executable files only. No registry lookup or installation.
use modpkg_libnpmexec::{exec, needs_install};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn package(root: &Path, pkg: Value) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
}

fn script(path: &Path, key: &str, value: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path,format!(r#"#!/usr/bin/env node
require("node:fs").writeFileSync("{key}.json", JSON.stringify({{value:"{value}",args:process.argv.slice(2),event:process.env.npm_lifecycle_event}}))
"#)).unwrap();
}

fn check(root: &Path, key: &str, value: &str, args: &[&str]) {
    let path = root.join(format!("{key}.json"));
    let actual: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(actual, json!({"value":value,"args":args,"event":"npx"}));
    fs::remove_file(path).unwrap();
}

fn install(root: &Path, name: &str, version: &str, bin: &str) {
    let dir = root.join("node_modules").join(name);
    let pkg = json!({"name":name,"version":version,"bin":{(bin):"index.js"}});
    package(&dir, pkg.clone());
    script(&dir.join("index.js"), bin, &format!("local-{version}"));
    modpkg_bin_links::BinLinks::default()
        .link(&dir, &pkg, false, false, false)
        .unwrap();
}

fn run(root: &Path, packages: &[&str], call: Option<&str>, args: &[&str]) {
    let packages: Vec<_> = packages.iter().map(|s| s.to_string()).collect();
    let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
    assert!(!needs_install(root, &packages, &args));
    assert_eq!(exec(root, root, &packages, call, &args).unwrap(), 0);
}

#[test]
fn project_bin_before_installed_shim() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        json!({"name":"@npmcli/local-pkg-bin-test","version":"1.0.0","bin":{"b":"does-not-exist.js","a":"local-bin-test.js","a-nested":"bin-dir/nested-bin-test.js","conflicting-bin":"conflicting-bin-test.js"}}),
    );
    let bin = root.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    for (key, path) in [
        ("a", "local-bin-test.js"),
        ("a-nested", "bin-dir/nested-bin-test.js"),
        ("conflicting-bin", "conflicting-bin-test.js"),
    ] {
        script(&root.join(path), key, "LOCAL PKG");
    }
    for key in ["a", "a-nested"] {
        let arg = format!("argument-{key}");
        run(root, &[], None, &[key, &arg]);
        check(root, key, "LOCAL PKG", &[&arg]);
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 0);
    }
    install(root, "pkg-with-conflicting-bin", "1.0.0", "conflicting-bin");
    run(root, &[], None, &["conflicting-bin"]);
    check(root, "conflicting-bin", "LOCAL PKG", &[]);
    assert!(exec(root, root, &[], None, &["b".into()]).is_err());
}

#[test]
fn scoped_package_and_explicit_version() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    install(root, "@npmcli/npx-local-test", "2.0.0", "npx-local-test");
    install(root, "@npmcli/create-index", "1.0.0", "create-index");
    run(root, &[], None, &["@npmcli/npx-local-test", "arg"]);
    check(root, "npx-local-test", "local-2.0.0", &["arg"]);
    run(root, &[], None, &["@npmcli/create-index@1.0.0"]);
    check(root, "create-index", "local-1.0.0", &[]);
    for raw in [
        "@npmcli/create-index@^2",
        "@npmcli/create-index@2.0.0",
        "@npmcli/create-index@latest",
    ] {
        assert!(needs_install(root, &[raw.into()], &[]));
        assert!(exec(root, root, &[raw.into()], Some("create-index"), &[]).is_err());
        assert!(!root.join("create-index.json").exists());
    }
}

#[test]
fn named_packages_ranges_and_multiple_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    install(root, "@npmcli/create-index", "2.0.0", "create-index");
    run(
        root,
        &["@npmcli/create-index"],
        Some("create-index arg"),
        &[],
    );
    check(root, "create-index", "local-2.0.0", &["arg"]);
    run(
        root,
        &["@npmcli/create-index@^2.0.0"],
        Some("create-index resfile"),
        &[],
    );
    check(root, "create-index", "local-2.0.0", &["resfile"]);
    install(root, "@npmcli/create-foo", "2.0.0", "create-foo");
    install(root, "@npmcli/create-bar", "1.0.0", "create-bar");
    run(
        root,
        &["@npmcli/create-foo", "@npmcli/create-bar"],
        Some("create-foo resfile && create-bar bar"),
        &[],
    );
    check(root, "create-foo", "local-2.0.0", &["resfile"]);
    check(root, "create-bar", "local-1.0.0", &["bar"]);
}

#[test]
fn explicit_directory_and_temporary_call_bins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("a pkg");
    package(
        &dir,
        json!({"name":"a","bin":{"a":"./index.js"},"scripts":{"prepare":"exit 9"}}),
    );
    script(&dir.join("index.js"), "a", "LOCAL PKG");
    let absolute = format!("file:{}", dir.display());
    for raw in [absolute.as_str(), "./a pkg", "file:./a pkg"] {
        run(root, &[], None, &[raw, "resfile"]);
        check(root, "a", "LOCAL PKG", &["resfile"]);
        run(root, &[raw], None, &["a", "direct"]);
        check(root, "a", "LOCAL PKG", &["direct"]);
        run(root, &[raw], Some("a called"), &[]);
        check(root, "a", "LOCAL PKG", &["called"]);
        assert!(!root.join("node_modules").exists());
        assert!(!dir.join("node_modules").exists());
    }
}

#[test]
fn sequential_workspaces_use_their_own_bins() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        let root = tmp.path().join("packages").join(name);
        package(
            &root,
            json!({"name":format!("workspace-{name}"),"version":"1.0.0","bin":{"shared-bin":"cli.js"}}),
        );
        script(&root.join("cli.js"), "shared-bin", &name.to_uppercase());
        run(&root, &[], None, &["shared-bin"]);
        check(&root, "shared-bin", &name.to_uppercase(), &[]);
    }
}

#[test]
fn directories_bin_is_normalized_before_install_decision() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        json!({"name":"project","directories":{"bin":"commands"}}),
    );
    script(&root.join("commands/run.js"), "directory", "PROJECT");
    run(root, &[], None, &["run.js"]);
    check(root, "directory", "PROJECT", &[]);
}

#[cfg(unix)]
#[test]
fn escaped_directory_targets_cannot_be_executed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("a");
    package(&dir, json!({"name":"a","bin":"index.js"}));
    script(&root.join("outside.js"), "outside", "invalid");
    std::os::unix::fs::symlink("../outside.js", dir.join("index.js")).unwrap();
    assert!(exec(root, root, &[], None, &["file:./a".into()]).is_err());
    assert!(exec(root, root, &["./a".into()], Some("a"), &[]).is_err());
    assert!(!root.join("outside.json").exists());
}

#[cfg(unix)]
#[test]
fn literal_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, json!({"name":"project","bin":"command.cjs"}));
    script(&root.join("command.cjs"), "argv", "native");
    let args = [
        "two words",
        "literal&argument",
        "literal^argument",
        "\"quoted\"",
        "single'quote",
    ];
    run(root, &[], None, &[&["project"][..], &args].concat());
    check(root, "argv", "native", &args);
}

#[test]
fn missing_manifest_still_runs_call() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    run(
        root,
        &[],
        Some("echo first > result && echo second >> result"),
        &[],
    );
    assert_eq!(
        fs::read_to_string(root.join("result"))
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert!(!root.join("package.json").exists());
}

#[test]
fn normalized_missing_bin_does_not_run_as_script() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let names = if cfg!(windows) {
        vec![
            "missing&echo injected>cli170-marker",
            "missing|echo injected>cli170-marker",
            "echo injected>cli170-marker",
            "%COMSPEC%",
            "!COMSPEC!",
        ]
    } else {
        vec![
            "missing$(echo injected>cli170-marker)",
            "missing`echo injected>cli170-marker`",
            "missing';echo injected>cli170-marker;#",
        ]
    };
    for name in names {
        package(
            root,
            json!({"name":"test","version":"1.0.0","bin":{(name):"bin.js"}}),
        );
        assert!(!needs_install(root, &[], &[name.into()]));
        assert!(exec(root, root, &[], None, &[name.into()]).is_err());
        assert!(!root.join("cli170-marker").exists());
    }
}

// workspaces/libnpmexec/test/prompt.js: a hoisted executable remains usable
// from both the project and its workspace, each with its own working directory.
#[test]
fn hoisted_workspace_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let workspace = root.join("a");
    package(root, json!({"workspaces":["a"], "dependencies":null}));
    package(
        &workspace,
        json!({"name":"a","version":"1.0.0","dependencies":{"@npmcli/create-index":"2.0.0"}}),
    );
    install(root, "@npmcli/create-index", "2.0.0", "create-index");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../a", root.join("node_modules/a")).unwrap();
    for cwd in [root, workspace.as_path()] {
        run(cwd, &[], None, &["create-index"]);
        check(cwd, "create-index", "local-2.0.0", &[]);
    }
}

// workspaces/libnpmexec/test/run-script.js: test a real PowerShell process
// only on Windows. The fixture is generated here and never downloaded.
#[cfg(windows)]
#[test]
fn powershell_executes_inferred_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        json!({"name":"project","bin":{"tool":"with space.cjs"}}),
    );
    script(&root.join("with space.cjs"), "argv", "native");
    let mut opts = modpkg_run_script::RunOptions::new(root, "npx");
    opts.script_shell = Some("powershell.exe".into());
    let args = ["tool", "two words", "literal&argument", "O'Brien"];
    assert_eq!(
        modpkg_libnpmexec::exec_with_options(root, opts, &[], None, &args.map(String::from))
            .unwrap(),
        0
    );
    check(root, "argv", "native", &args[1..]);
}

#[test]
fn directory_cache_skips_reify_on_second_run() {
    use modpkg_libnpmexec::{cache::cache_key, exec_with_directory_cache};
    use modpkg_run_script::RunOptions;
    use std::time::{Duration, SystemTime};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("a");
    package(&dir, json!({"name":"a","bin":{"a":"./index.js"}}));
    script(&dir.join("index.js"), "a", "LOCAL PKG");
    let cache = root.join("_npx");
    let spec = format!("file:{}", dir.display());
    let install = cache.join(cache_key(&[dir.display().to_string()]));
    let execute = |raw: &str| {
        exec_with_directory_cache(
            root,
            RunOptions::new(root, "npx"),
            &[],
            None,
            &[raw.into(), "resfile".into()],
            Some(&cache),
        )
    };
    assert_eq!(execute(&spec).unwrap(), 0);
    check(root, "a", "LOCAL PKG", &["resfile"]);
    let modules = install.join("node_modules");
    let link = modules.join("a");
    assert_eq!(link.canonicalize().unwrap(), dir.canonicalize().unwrap());
    let filename = if cfg!(windows) { "a.cmd" } else { "a" };
    let shim = modules.join(".bin").join(filename);
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(&shim)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert_eq!(execute(&spec).unwrap(), 0);
    check(root, "a", "LOCAL PKG", &["resfile"]);
    assert_eq!(shim.metadata().unwrap().modified().unwrap(), stamp);

    // A relative request uses the same cache entry and the live source.
    script(&dir.join("index.js"), "a", "UPDATED");
    assert_eq!(execute("./a").unwrap(), 0);
    check(root, "a", "UPDATED", &["resfile"]);
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    assert!(!root.join("node_modules").exists());
    assert!(!dir.join("node_modules").exists());
}

#[cfg(unix)]
#[test]
fn directory_cache_rejects_an_unrelated_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("_npx");
    let dir = root.join("a");
    package(&dir, json!({"name":"a","bin":{"a":"index.js"}}));
    script(&dir.join("index.js"), "a", "LOCAL PKG");
    let key = modpkg_libnpmexec::cache::cache_key(&[dir.display().to_string()]);
    let modules = cache.join(key).join("node_modules");
    fs::create_dir_all(&modules).unwrap();
    std::os::unix::fs::symlink(root, modules.join("a")).unwrap();
    let result = modpkg_libnpmexec::exec_with_directory_cache(
        root,
        modpkg_run_script::RunOptions::new(root, "npx"),
        &[],
        None,
        &["./a".into()],
        Some(&cache),
    );
    let error = result.unwrap_err();
    assert!(error.contains("Unexpected npm exec directory link"));
    assert!(!root.join("a.json").exists());
}
