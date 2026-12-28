//! npm/cli workspaces/libnpmexec/lib/index.js directory-spec caching.
//! Only local scripts written by these tests can be selected.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, SystemTime},
};

fn local(root: &Path, folder: &str, name: &str, bin: &str, file: &str, label: &str) {
    let path = root.join(folder);
    fs::create_dir_all(&path).unwrap();
    let pkg = json!({
        "name": name, "version":"1.0.0", "bin":{(bin):file},
        "scripts":{"prepare":"exit 91","install":"exit 92"}
    });
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    let script = format!("console.log('{label}',process.argv[2])");
    fs::write(path.join(file), script).unwrap();
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .args(["exec", "--offline", "--cache=cache"])
        .args(args)
        .output()
        .unwrap()
}

fn check(root: &Path, args: &[&str], expected: &str) {
    let out = run(root, args);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
}

fn entry(root: &Path) -> PathBuf {
    let mut entries = fs::read_dir(root.join("cache/_npx")).unwrap();
    let dir = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none());
    let manifest = fs::read(dir.join("package.json")).unwrap();
    let pkg: Value = serde_json::from_slice(&manifest).unwrap();
    let packages: Vec<String> = serde_json::from_value(pkg["_npx"]["packages"].clone()).unwrap();
    let key = modpkg_libnpmexec::cache::cache_key(&packages);
    assert_eq!(dir, root.join("cache/_npx").join(key));
    dir
}

#[test]
fn package_and_call_share_a_live_scoped_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = r#"{"name":"project"}"#;
    fs::write(root.join("package.json"), project).unwrap();
    local(root, "source", "@test/tool", "say", "one.js", "first");
    let direct = ["--package=file:./source", "--", "say", "hello"];
    let call = ["--package", "./source", "--call", "say world"];
    check(root, &direct, "first hello");
    let install = entry(root);
    let package = fs::read(install.join("package.json")).unwrap();
    let pkg: Value = serde_json::from_slice(&package).unwrap();
    assert_eq!(pkg["dependencies"]["@test/tool"], "file:../../../source");
    let modules = install.join("node_modules");
    assert_eq!(
        modules.join("@test/tool").canonicalize().unwrap(),
        root.join("source").canonicalize().unwrap()
    );
    let file = if cfg!(windows) { "say.cmd" } else { "say" };
    let shim = modules.join(".bin").join(file);
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(&shim)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    check(root, &call, "first world");
    assert_eq!(shim.metadata().unwrap().modified().unwrap(), stamp);

    let original = fs::read(&shim).unwrap();
    fs::write(&shim, "exit 93\n").unwrap();
    check(root, &call, "first world");
    assert_eq!(fs::read(&shim).unwrap(), original);
    local(root, "source", "@test/tool", "say", "two.js", "updated");
    check(root, &call, "updated world");
    assert!(fs::read_to_string(&shim).unwrap().contains("two.js"));
    check(root, &direct, "updated hello");
    assert_eq!(entry(root).join("node_modules"), modules);
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        project
    );
    for path in ["node_modules", "source/node_modules", "package-lock.json"] {
        assert!(!root.join(path).exists());
    }
}

#[test]
fn package_sets_are_order_independent_and_policy_is_rechecked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    local(root, "left", "alpha", "sayleft", "index.js", "left");
    local(root, "right", "beta", "sayright", "index.js", "right");
    let left = "--package=./left";
    let right = "--package=./right";
    check(root, &[left, right, "--", "sayright", "1"], "right 1");
    let dir = entry(root);
    check(root, &[right, left, "--call", "sayleft 2"], "left 2");
    assert_eq!(dir, entry(root));
    for (name, path) in [("alpha", "left"), ("beta", "right")] {
        assert_eq!(
            dir.join("node_modules").join(name).canonicalize().unwrap(),
            root.join(path).canonicalize().unwrap()
        );
    }
    let denied = run(
        root,
        &["--allow-directory=none", left, right, "-c", "sayleft"],
    );
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("EALLOWDIRECTORY"));
    assert!(denied.stdout.is_empty());

    fs::write(dir.join("package.json"), r#"{"_npx":{"packages":[]}}"#).unwrap();
    let wrong = run(root, &[left, right, "--call", "sayright 3"]);
    assert!(!wrong.status.success());
    assert!(wrong.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn executable_directory_bins_use_relative_links_and_cache_locks() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    local(root, "source", "@test/tool", "say", "one.js", "first");
    let script = root.join("source/one.js");
    let content = "#!/usr/bin/env node\nconsole.log('first', process.argv[2])\n";
    fs::write(&script, content).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    check(root, &["--", "file:./source", "hello"], "first hello");
    let dir = entry(root);
    let modules = dir.join("node_modules");
    let link = modules.join("@test/tool");
    let shim = modules.join(".bin/say");
    assert_eq!(
        fs::read_link(&link).unwrap(),
        Path::new("../../../../../source")
    );
    assert_eq!(
        fs::read_link(&shim).unwrap(),
        Path::new("../@test/tool/one.js")
    );
    fn lock(path: PathBuf) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }
    let public = lock(dir.join("package-lock.json"));
    let hidden = lock(modules.join(".package-lock.json"));
    assert_eq!(
        public["packages"][""]["dependencies"]["@test/tool"],
        "file:../../../source"
    );
    assert!(hidden["packages"].get("").is_none());
    for table in [&public["packages"], &hidden["packages"]] {
        assert_eq!(table["../../../source"]["name"], "@test/tool");
        assert_eq!(
            table["node_modules/@test/tool"]["resolved"],
            "../../../source"
        );
        assert_eq!(table["node_modules/@test/tool"]["link"], true);
    }
    fs::remove_file(&shim).unwrap();
    fs::write(&shim, "exit 93\n").unwrap();
    check(
        root,
        &["--package=./source", "--call", "say again"],
        "first again",
    );
    assert_eq!(shim.canonicalize().unwrap(), script.canonicalize().unwrap());
    assert_eq!(fs::read_to_string(script).unwrap(), content);
}

#[test]
fn directory_paths_with_spaces_have_portable_lock_locations() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    local(root, "local tool", "@test/tool", "say", "tool.js", "ok");
    check(root, &["--", "file:./local tool", "first"], "ok first");
    let dir = entry(root);
    check(
        root,
        &["--package=./local tool", "--", "say", "next"],
        "ok next",
    );
    check(
        root,
        &["--package", "./local tool", "--call", "say last"],
        "ok last",
    );
    assert_eq!(entry(root), dir);
    let modules = dir.join("node_modules");
    let source = root.join("local tool").canonicalize().unwrap();
    assert_eq!(modules.join("@test/tool").canonicalize().unwrap(), source);
    for path in [
        dir.join("package-lock.json"),
        modules.join(".package-lock.json"),
    ] {
        let lock: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let entries = &lock["packages"];
        let link = &entries["node_modules/@test/tool"];
        assert_eq!(link["resolved"], "../../../local tool");
        assert_eq!(link["link"], true);
        assert_eq!(entries["../../../local tool"]["name"], "@test/tool");
    }
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}
