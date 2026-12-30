use std::{fs, process::Command};
#[test]
fn local_dependency_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("vendor")).unwrap();
    fs::write(
        root.join("vendor/package.json"),
        r#"{"name":"fixture","version":"1.2.3"}"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        "{\r\n\t\"name\": \"root\"\r\n}\r\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    run(&["install", "./vendor", "--offline"]);
    let file = fs::read_to_string(root.join("package.json")).unwrap();
    assert!(file.contains("\r\n\t\"dependencies\""));
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for command in ["ci", "install"] {
        run(&[command, "--offline"]);
        assert_eq!(
            fs::canonicalize(root.join("node_modules/fixture")).unwrap(),
            fs::canonicalize(root.join("vendor")).unwrap()
        );
        assert_eq!(lock, fs::read(root.join("package-lock.json")).unwrap());
    }
    run(&["uninstall", "fixture", "--offline"]);
    assert!(!root.join("node_modules/fixture").exists());
    assert!(root.join("vendor/package.json").exists());
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// #add calls npa(rawSpec) before rebasing the resolved directory.
#[test]
fn prefixed_install_uses_the_callers_local_request_before_saving() {
    for spec in ["./vendor", "file:./vendor", "alias@file:./vendor"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let caller = root.join("caller");
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        for (folder, name) in [("vendor", "wrong"), ("caller/vendor", "wanted")] {
            let dir = root.join(folder);
            fs::create_dir_all(&dir).unwrap();
            let pkg = serde_json::json!({"name":name,"version":"1.0.0"});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&caller)
            .args(["install", "--prefix", ".."])
            .args(["--offline", "--ignore-scripts"])
            .arg(spec)
            .output()
            .unwrap();
        assert!(out.status.success(), "{spec} {out:?}");
        let name = if spec.starts_with("alias@") {
            "alias"
        } else {
            "wanted"
        };
        let data = fs::read(root.join("package.json")).unwrap();
        let pkg: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(pkg["dependencies"][name], "file:caller/vendor");
        assert_eq!(
            fs::canonicalize(root.join("node_modules").join(name)).unwrap(),
            fs::canonicalize(caller.join("vendor")).unwrap()
        );
        assert!(!root.join("node_modules/wrong").exists());
        assert!(!caller.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js skips
// mkdir for dryRun and packageLockOnly before resolving the actual path.
#[test]
fn read_only_install_reports_the_first_missing_prefix_component() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = root.join("package.json");
    let original = r#"{"name":"caller","scripts":{"preinstall":"echo ran > marker"}}"#;
    fs::write(&pkg, original).unwrap();
    for flags in [
        &["install", "--dry-run"][..],
        &["i", "--package-lock-only"],
        &["install", "--dry-run", "file:./vendor"],
        &["update", "--dry-run"],
        &["up", "--package-lock-only"],
        &["rm", "foo", "--dry-run"],
        &["uninstall", "foo", "--package-lock-only"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--prefix", "absent/nested"])
            .args(["--offline", "--silent", "--json"])
            .args(flags)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{flags:?} {out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &data["error"];
        assert_eq!(error["code"], "ENOENT");
        let summary = error["summary"].as_str().unwrap();
        assert!(summary.contains(", lstat '"), "{summary}");
        assert!(summary.ends_with("absent'"), "{summary}");
        assert_eq!(
            error["detail"],
            "This is related to mod not being able to find a file."
        );
        assert_eq!(fs::read_to_string(&pkg).unwrap(), original);
        for name in ["marker", "absent", "package-lock.json", "node_modules"] {
            assert!(!root.join(name).exists(), "{flags:?} {name}");
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js "no args local" and
// test/lib/commands/update.js "no args": validation precedes reification.
#[test]
fn missing_edit_prefix_reports_command_errors_before_writing_a_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("absent");
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--prefix", "absent", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    for (args, error) in [
        (&["rm"][..], "Must provide a package name to remove"),
        (&["uninstall", "dep@1"], "ERMARGS"),
        (&["update", "dep@1"], "EUPDATEARGS"),
    ] {
        let out = invoke(args);
        assert!(!out.status.success(), "{args:?} {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(error), "{out:?}");
        assert!(!target.join("package-lock.json").exists());
        if args.len() == 1 {
            assert!(!target.exists());
        }
    }
    let out = invoke(&["update"]);
    assert!(out.status.success(), "{out:?}");
    assert!(target.join("package-lock.json").is_file());
    assert!(!target.join("package.json").exists());
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js includes
// explicit removals in updatedTrees and loads package.json with create:true.
#[test]
fn uninstall_from_an_empty_project_obeys_manifest_and_lock_switches() {
    for (flags, manifest, lock) in [
        (&[][..], true, true),
        (&["--no-save"], false, false),
        (&["--dry-run"], false, false),
        (&["--package-lock-only"], true, true),
        (&["--no-package-lock"], true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = root.join("empty");
        fs::create_dir(&target).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["--prefix", "empty", "rm", "missing", "--offline"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{flags:?} {out:?}");
        let path = target.join("package.json");
        assert_eq!(path.is_file(), manifest, "{flags:?}");
        if manifest {
            let data = fs::read(path).unwrap();
            let pkg: serde_json::Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(pkg, serde_json::json!({}));
        }
        assert_eq!(target.join("package-lock.json").exists(), lock);
        assert!(!root.join("package.json").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn dry_run_and_clean_reinstall() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"test","version":"1.0.0","scripts":{"postinstall":"node -e \"require('fs').writeFileSync('ran','true')\""}} "#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--offline", "--json"])
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        let result: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(result["added"], 0);
    };
    run(&["install", "--dry-run"]);
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
    assert_eq!(fs::read_to_string(root.join("ran")).unwrap(), "true");
    fs::remove_file(root.join("ran")).unwrap();
    run(&["install", "--ignore-scripts"]);
    let lock = root.join("package-lock.json");
    let bytes = fs::read_to_string(&lock).unwrap() + "\n";
    fs::write(&lock, &bytes).unwrap();
    assert!(!root.join("node_modules").exists());
    fs::create_dir(root.join("node_modules")).unwrap();
    let marker = root.join("node_modules/manual");
    fs::write(&marker, "test").unwrap();
    run(&["install", "--ignore-scripts"]);
    assert!(marker.exists());
    run(&["ci", "--dry-run"]);
    assert!(marker.exists());
    assert_eq!(fs::read_to_string(root.join("ran")).unwrap(), "true");
    fs::remove_file(root.join("ran")).unwrap();
    run(&["ci", "--ignore-scripts"]);
    assert!(!marker.exists());
    assert!(!root.join("ran").exists());
    assert_eq!(fs::read_to_string(&lock).unwrap(), bytes);
    assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
}

#[test]
fn save_a_workspace_dependency_in_selected_manifests() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let original = r#"{"name":"root","workspaces":["packages/*"]}"#;
    fs::write(dir.join("package.json"), original).unwrap();
    for name in ["app", "docs", "shared"] {
        let member = dir.join("packages").join(name);
        fs::create_dir_all(&member).unwrap();
        fs::write(
            member.join("package.json"),
            serde_json::json!({"name":name,"version":"1.2.3"}).to_string(),
        )
        .unwrap();
    }
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .args(["--ignore-scripts", "--offline"])
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    run(&["install", "shared", "-w", "app", "-w", "docs"]);
    run(&["ci"]);
    let load = |path: &str| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join(path)).unwrap()).unwrap()
    };
    for name in ["app", "docs"] {
        let key = format!("packages/{name}");
        assert_eq!(
            load(&format!("{key}/package.json"))["dependencies"]["shared"],
            "^1.2.3"
        );
        assert_eq!(
            load("package-lock.json")["packages"][key]["dependencies"]["shared"],
            "^1.2.3"
        );
    }
    run(&["remove", "shared", "--workspace=docs"]);
    assert_eq!(
        fs::read_to_string(dir.join("package.json")).unwrap(),
        original
    );
    assert!(
        load("packages/docs/package.json")
            .get("dependencies")
            .is_none()
    );
    assert!(
        load("packages/app/package.json")
            .get("dependencies")
            .is_some()
    );
    run(&["ci"]);
}

#[test]
fn trailing_prefix_and_explicit_booleans_are_applied_before_install() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nested project");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("package.json"),
        r#"{"scripts":{"install":"exit 1"}}"#,
    )
    .unwrap();
    let run = |options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["i", "--prefix"])
            .arg(&project)
            .args(options)
            .output()
            .unwrap()
    };
    let dry = run(&["--dry-run=true", "--ignore-scripts=true"]);
    assert!(dry.status.success(), "{dry:?}");
    assert!(!project.join("package-lock.json").exists());
    let real = run(&[
        "--dry-run",
        "--dry-run=false",
        "--ignore-scripts=true",
        "--bin-links=false",
    ]);
    assert!(real.status.success(), "{real:?}");
    assert!(project.join("package-lock.json").is_file());
    assert!(!dir.path().join("node_modules").exists());
    assert!(!dir.path().join("package-lock.json").exists());
    assert!(!run(&["--dry-run=maybe"]).status.success());
}

#[test]
fn bare_save_prefix_preserves_dry_run_and_conflicting_save_flags_fail_early() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let manifest = r#"{"name":"example","version":"1.0.0"}"#;
    let lock = format!(r#"{{"lockfileVersion":3,"packages":{{"":{manifest}}}}}"#);
    fs::write(root.join("package.json"), manifest).unwrap();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    let run = |command: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([command, "--offline", "--ignore-scripts", "--no-audit"])
            .args(args)
            .output()
            .unwrap()
    };
    for command in ["install", "ci"] {
        let before = ["--save-prefix", "--dry-run"];
        let after = ["--dry-run", "--save-prefix"];
        for args in [before, after] {
            let out = run(command, &args);
            assert!(out.status.success(), "{out:?}");
        }
        let out = run(command, &["-D", "--no-save-optional"]);
        assert!(!out.status.success(), "{out:?}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("--save-optional cannot be provided when using --save-dev"));
        assert!(!root.join("node_modules").exists());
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
