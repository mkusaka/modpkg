//! Boolean lookahead and negation from npm/cli node_modules/nopt/lib/nopt-lib.js.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_cache", dir.join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn install_boolean_values_do_not_become_packages() {
    // The npmrc layer already rewrites save-prefix when save-exact is
    // enabled. A CLI false alone does not recreate the original prefix.
    for (exact, options, expected) in [
        (false, vec!["--save-exact", "false"], "^1.2.3"),
        (false, vec!["-E", "--no-save-exact"], "^1.2.3"),
        (true, vec!["--save-exact", "false"], "1.2.3"),
        (true, vec!["-E", "--no-save-exact"], "1.2.3"),
        (true, vec!["--no-save-exact", "--save-prefix=^"], "^1.2.3"),
        (
            false,
            vec!["--save-exact=false", "--no-save-exact=false"],
            "1.2.3",
        ),
        (false, vec!["--no-save-exact", "-E", "true"], "1.2.3"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let settings = format!("save-exact={exact}\nsave-prefix=^\n");
        fs::write(root.join(".npmrc"), settings).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","workspaces":["packages/*"]}"#,
        )
        .unwrap();
        for name in ["app", "shared"] {
            let dir = root.join("packages").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("package.json"),
                serde_json::json!({"name":name,"version":"1.2.3"}).to_string(),
            )
            .unwrap();
        }
        let mut args = vec![
            "-S",
            "false",
            "i",
            "shared",
            "-w",
            "app",
            "--offline",
            "--ignore-scripts",
            "--no-save",
            "--save",
            "true",
            "--package-lock-only",
            "true",
        ];
        args.extend(options);
        let out = run(root, &args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        let read = |file: &str| {
            serde_json::from_slice::<Value>(&fs::read(root.join(file)).unwrap()).unwrap()
        };
        let app = read("packages/app/package.json");
        let deps = serde_json::json!({"shared": expected});
        assert_eq!(app["dependencies"], deps, "{exact} {args:?}");
        let lock = read("package-lock.json");
        assert_eq!(
            lock["packages"]["packages/app"]["dependencies"],
            app["dependencies"]
        );
        assert!(!root.join("node_modules").exists());
    }
}

#[test]
fn install_can_override_lock_only_and_skip_saving() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let original = r#"{"name":"root"}"#;
    fs::write(dir.join("package.json"), original).unwrap();
    fs::write(dir.join(".npmrc"), "package-lock-only=true\n").unwrap();
    fs::create_dir(dir.join("vendor")).unwrap();
    fs::write(
        dir.join("vendor/package.json"),
        r#"{"name":"dep","version":"1.2.3"}"#,
    )
    .unwrap();
    let out = run(
        dir,
        &[
            "install",
            "./vendor",
            "--offline",
            "--ignore-scripts",
            "--save",
            "false",
            "--package-lock-only",
            "--package-lock-only=false",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(dir.join("node_modules/dep/package.json").is_file());
    assert_eq!(
        fs::read_to_string(dir.join("package.json")).unwrap(),
        original
    );
    assert!(!dir.join("package-lock.json").exists());
}

#[test]
fn lifecycle_booleans_respect_negation_order_and_argument_separator() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"demo","scripts":{"precheck":"echo BEFORE","check":"echo MAIN"}}"#,
    )
    .unwrap();
    for args in [
        vec!["run", "--if-present", "true", "missing"],
        vec!["run", "--no-if-present=false", "missing"],
        vec!["run", "missing", "--if-present=false", "--if-present"],
    ] {
        let out = run(dir, &args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty());
    }
    let out = run(dir, &["run", "--if-present", "false", "missing"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Missing script: \"missing\""));

    let out = run(
        dir,
        &[
            "run",
            "--silent",
            "--ignore-scripts",
            "true",
            "check",
            "--",
            "--if-present",
            "false",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains("BEFORE"), "{stdout}");
    assert!(stdout.contains("MAIN"));
    assert!(stdout.contains("--if-present") && stdout.contains("false"));

    let out = run(
        dir,
        &["run", "--silent", "--ignore-scripts", "false", "check"],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("BEFORE") && stdout.contains("MAIN"));
}

#[test]
fn flags_before_run_agree_with_exit_json_and_preserve_child_options() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"root","scripts":{"check":"echo ok"}}"#,
    )
    .unwrap();
    let listed = run(dir, &["-p", "true", "run-script"]);
    assert!(listed.status.success(), "{listed:?}");
    assert_eq!(
        String::from_utf8(listed.stdout).unwrap().trim(),
        "check:echo ok"
    );
    let skipped = run(dir, &["--if-present", "true", "run", "missing"]);
    assert!(skipped.status.success(), "{skipped:?}");

    for args in [
        vec!["--json", "true", "run", "missing", "--", "--no-json"],
        vec!["run", "--json", "false", "--no-json=false", "missing"],
    ] {
        let out = run(dir, &args);
        assert!(!out.status.success(), "{args:?}");
        let err: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            err["error"]["summary"]
                .as_str()
                .unwrap()
                .contains("missing")
        );
    }
    for args in [
        vec!["--json", "false", "run", "missing", "--", "--json"],
        vec!["run", "--json", "--no-json", "true", "missing"],
    ] {
        let out = run(dir, &args);
        assert!(!out.status.success(), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("Missing script: \"missing\""));
    }
}

#[test]
fn dry_run_operands_never_become_package_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"name":"project","version":"1.0.0"}"#;
    let lock = serde_json::json!({
        "name": "project",
        "version": "1.0.0",
        "lockfileVersion": 3,
        "packages": {"": serde_json::from_str::<Value>(manifest).unwrap()}
    })
    .to_string();
    fs::write(root.join("package.json"), manifest).unwrap();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    let keep = root.join("node_modules/keep");
    fs::create_dir_all(&keep).unwrap();
    fs::write(keep.join("sentinel"), "ok").unwrap();
    for flags in [
        &["--dry-run", "true", "ci"][..],
        &["ci", "--no-dry-run", "false"],
        &["install", "--dry-run", "true"],
        &["--prefer-dedupe", "false", "install", "--dry-run", "true"],
    ] {
        let mut args = flags.to_vec();
        args.extend([
            "--ignore-scripts",
            "--fund",
            "false",
            "--no-audit",
            "--json",
        ]);
        let result = run(root, &args);
        assert!(result.status.success(), "{flags:?}: {result:?}");
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["added"], 0);
        assert_eq!(report["removed"], 1);
        assert_eq!(report["remove"][0]["name"], "keep");
        assert_eq!(fs::read_to_string(keep.join("sentinel")).unwrap(), "ok");
        assert_eq!(
            fs::read_to_string(root.join("package.json")).unwrap(),
            manifest
        );
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock
        );
    }
}
