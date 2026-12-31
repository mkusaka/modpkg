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
    let canonical = fs::read_to_string(&lock).unwrap();
    assert!(canonical.ends_with('\n') && !canonical.ends_with("\n\n"));
    let bytes = format!("{canonical}\n");
    fs::write(&lock, &bytes).unwrap();
    assert!(!root.join("node_modules").exists());
    fs::create_dir(root.join("node_modules")).unwrap();
    let marker = root.join("node_modules/manual");
    fs::write(&marker, "test").unwrap();
    for flag in ["--no-save", "--dry-run"] {
        run(&["install", flag, "--ignore-scripts"]);
        assert_eq!(fs::read_to_string(&lock).unwrap(), bytes);
    }
    run(&["install", "--ignore-scripts"]);
    assert_eq!(fs::read_to_string(&lock).unwrap(), canonical);
    // Preserve mod's protection of untracked files independently of lock formatting.
    assert!(marker.exists());
    // A frozen command must preserve an actual noncanonical input, not merely
    // whatever bytes the preceding saved install happened to write.
    fs::write(&lock, &bytes).unwrap();
    run(&["ci", "--dry-run"]);
    assert_eq!(fs::read_to_string(&lock).unwrap(), bytes);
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
