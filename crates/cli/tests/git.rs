use std::{fs, process::Command};
#[test]
fn git_lock_requires_opt_in_and_pins_commit() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("src");
    let project = temp.path().join("app");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&project).unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .current_dir(&source)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    };
    git(&["init", "--quiet", "--template="]);
    let mut manifest = serde_json::json!({
        "name": "test-git",
        "version": "1.0.0",
        "files": ["index.js", "bin.js"],
        "bin": {"test-git": "bin.js"}
    });
    fs::write(source.join("package.json"), manifest.to_string()).unwrap();
    fs::write(source.join("index.js"), "module.exports = 42;").unwrap();
    fs::write(source.join("bin.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(source.join("prepare.js"), "process.exit(1)").unwrap();
    fs::write(source.join(".npmrc"), "audit=false\n").unwrap();
    git(&["add", "-f", "."]);
    git(&["commit", "-qm", "fixture"]);
    let spec = format!("git+{}", url::Url::from_file_path(&source).unwrap());
    let package =
        serde_json::json!({"name":"root","version":"1.0.0","dependencies":{"test-git":spec}});
    fs::write(project.join("package.json"), package.to_string()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .current_dir(&project)
            .output()
            .unwrap()
    };
    let check_files = || {
        let dep = project.join("node_modules/test-git");
        assert!(dep.join("package.json").is_file());
        assert!(dep.join("index.js").is_file());
        assert!(dep.join("bin.js").is_file());
        assert!(!dep.join("prepare.js").exists());
        assert!(!dep.join(".npmrc").exists());
    };
    assert!(!run(&["install", "--allow-git=none"]).status.success());
    let result = run(&["install", "--allow-git=root"]);
    assert!(result.status.success(), "{result:?}");
    check_files();
    let file = project.join("package-lock.json");
    let lock = fs::read_to_string(&file).unwrap();
    assert!(lock.contains(&format!("{spec}#")));
    assert!(!run(&["ci", "--allow-git=none"]).status.success());
    let result = run(&["ci", "--allow-git=root"]);
    assert!(result.status.success(), "{result:?}");
    check_files();
    assert_eq!(fs::read_to_string(&file).unwrap(), lock);

    // Opting out of preparation must not opt out of package file selection.
    manifest["scripts"] = serde_json::json!({"prepare":"node prepare.js"});
    fs::write(source.join("package.json"), manifest.to_string()).unwrap();
    git(&["commit", "-qam", "add prepare hook"]);
    fs::remove_file(&file).unwrap();
    fs::remove_dir_all(project.join("node_modules")).unwrap();
    for command in ["install", "ci"] {
        let result = run(&[command, "--allow-git=root", "--ignore-scripts"]);
        assert!(result.status.success(), "{result:?}");
        check_files();
    }
}
