//! Explicit file: arguments grant access for one install, never for a lock alone.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn command(project: &Path, args: &[&str], copy: bool) -> std::process::Output {
    let option = if copy {
        "--install-links"
    } else {
        "--no-install-links"
    };
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(project)
        .args(args)
        .args([option, "--ignore-scripts", "--offline", "--no-audit"])
        .env("npm_config_cache", project.join(".cache"))
        .env("npm_config_userconfig", project.join("user.npmrc"))
        .output()
        .unwrap()
}

fn run(project: &Path, args: &[&str], copy: bool) {
    let result = command(project, args, copy);
    assert!(result.status.success(), "{args:?}: {result:?}");
}

fn denied(project: &Path, args: &[&str], copy: bool) {
    let result = command(project, args, copy);
    assert!(!result.status.success(), "{args:?}: {result:?}");
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("EINVALIDLOCATION"), "{args:?}: {result:?}");
}

fn fixture(project: &Path, lib: &Path) {
    fs::create_dir_all(project).unwrap();
    fs::create_dir_all(lib).unwrap();
    fs::write(
        project.join("package.json"),
        json!({"name":"project","version":"1.0.0"}).to_string(),
    )
    .unwrap();
    fs::write(
        lib.join("package.json"),
        json!({"name":"lib","version":"1.0.0","files":["index.js"]}).to_string(),
    )
    .unwrap();
    fs::write(lib.join("index.js"), "version one").unwrap();
    fs::write(lib.join("private.txt"), "not in packlist").unwrap();
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn explicit_internal_directory_remains_a_link_on_clean_replay() {
    for copy in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = project.join("lib");
        fixture(&project, &lib);
        run(&project, &["install", "file:./lib"], copy);
        let target = project.join("node_modules/lib");
        assert!(target.is_symlink());
        assert_eq!(target.canonicalize().unwrap(), lib.canonicalize().unwrap());
        let lockfile = project.join("package-lock.json");
        let lock = json_file(&lockfile);
        assert_eq!(lock["packages"]["node_modules/lib"]["link"], true);
        assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "lib");
        let bytes = fs::read(&lockfile).unwrap();
        fs::write(lib.join("index.js"), "version two").unwrap();
        run(&project, &["ci"], copy);
        assert!(target.is_symlink());
        assert_eq!(
            fs::read_to_string(target.join("index.js")).unwrap(),
            "version two"
        );
        assert_eq!(fs::read(&lockfile).unwrap(), bytes);
    }
}

#[test]
fn explicit_sibling_authorization_expires_after_each_install() {
    for copy in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let lib = tmp.path().join("lib");
        fixture(&project, &lib);
        let args = ["install", "file:../lib"];
        run(&project, &args, copy);
        let target = project.join("node_modules/lib");
        let lockfile = project.join("package-lock.json");
        let manifest = json_file(&project.join("package.json"));
        assert_eq!(manifest["dependencies"]["lib"], "file:../lib");
        let lock = json_file(&lockfile);
        let record = &lock["packages"]["node_modules/lib"];
        assert_eq!(target.is_symlink(), !copy);
        assert_eq!(target.join("private.txt").exists(), !copy);
        if copy {
            assert_eq!(record["resolved"], "file:../lib");
            assert_ne!(record["link"], true);
        } else {
            assert_eq!(record["link"], true);
            assert_eq!(record["resolved"], "../lib");
            assert_eq!(target.canonicalize().unwrap(), lib.canonicalize().unwrap());
        }
        let bytes = fs::read(&lockfile).unwrap();
        let hidden = project.join("node_modules/.package-lock.json");
        let cache = fs::read(&hidden).unwrap();
        for cmd in ["ci", "install"] {
            denied(&project, &[cmd], copy);
            assert_eq!(fs::read(&lockfile).unwrap(), bytes);
            assert_eq!(fs::read(&hidden).unwrap(), cache);
            assert_eq!(
                fs::read_to_string(target.join("index.js")).unwrap(),
                "version one"
            );
        }
        run(&project, &args, copy);
        assert_eq!(target.is_symlink(), !copy);
        assert_eq!(
            fs::read_to_string(lib.join("index.js")).unwrap(),
            "version one"
        );
    }
}

#[test]
fn an_explicit_argument_cannot_authorize_an_unrelated_lock_record() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fixture(&project, &tmp.path().join("lib"));
    let args = ["install", "file:../lib"];
    run(&project, &args, false);
    let lockfile = project.join("package-lock.json");
    let mut lock = json_file(&lockfile);
    fs::create_dir(tmp.path().join("other")).unwrap();
    lock["packages"]["../other"] = json!({"version":"1.0.0"});
    fs::write(&lockfile, lock.to_string()).unwrap();
    denied(&project, &args, false);
    assert_eq!(json_file(&lockfile), lock);
    assert!(project.join("node_modules/lib").is_symlink());
}
