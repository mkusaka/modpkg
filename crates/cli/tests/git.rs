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
    fs::write(
        source.join("package.json"),
        r#"{"name":"test-git","version":"1.0.0"}"#,
    )
    .unwrap();
    git(&["add", "package.json"]);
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
    assert!(!run(&["install", "--allow-git=none"]).status.success());
    let result = run(&["install", "--allow-git=root"]);
    assert!(result.status.success(), "{result:?}");
    let file = project.join("package-lock.json");
    let lock = fs::read_to_string(&file).unwrap();
    assert!(lock.contains(&format!("{spec}#")));
    assert!(!run(&["ci", "--allow-git=none"]).status.success());
    let result = run(&["ci", "--allow-git=root"]);
    assert!(result.status.success(), "{result:?}");
    assert!(project.join("node_modules/test-git/package.json").exists());
    assert_eq!(fs::read_to_string(file).unwrap(), lock);
}
