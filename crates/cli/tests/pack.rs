//! Local package scenarios from npm/cli test/lib/commands/pack.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(cwd: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .arg("pack")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn dry_run_and_pack_destination() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"test-package","version":"1.0.0"}"#,
    )
    .unwrap();
    let filename = "test-package-1.0.0.tgz";
    assert_eq!(run(cwd, &["--dry-run"], true).trim(), filename);
    assert!(!cwd.join(filename).exists());
    let destination = cwd.join("tar-destination");
    fs::create_dir(&destination).unwrap();
    assert_eq!(
        run(cwd, &["--pack-destination", "tar-destination"], true).trim(),
        filename
    );
    assert!(destination.join(filename).is_file());
    fs::remove_file(destination.join(filename)).unwrap();
    assert_eq!(run(cwd, &[], true).trim(), filename);
    assert!(cwd.join(filename).is_file());
}

#[test]
fn scoped_manifest_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::create_dir(cwd.join("lib")).unwrap();
    let manifest = json!({"name":"@npm/test-package","version":"1.0.0","files":["lib"],"bin":"cli.js","patchedDependencies":{"a":"lib/a.patch"}});
    fs::write(cwd.join("package.json"), manifest.to_string()).unwrap();
    for path in [
        "README.md",
        "lib/a.js",
        "lib/a.patch",
        "cli.js",
        "private.txt",
        ".npmrc",
        "lib/.npmrc",
        "package-lock.json",
    ] {
        fs::write(cwd.join(path), "test").unwrap();
    }
    let output: Value = serde_json::from_str(&run(cwd, &["--json"], true)).unwrap();
    let info = &output["@npm/test-package"];
    assert_eq!(info["filename"], "npm-test-package-1.0.0.tgz");
    let bytes = fs::read(cwd.join("npm-test-package-1.0.0.tgz")).unwrap();
    assert_eq!(info["size"], bytes.len());
    assert!(info["integrity"].as_str().unwrap().starts_with("sha512-"));
    let files = info["files"].as_array().unwrap();
    assert_eq!(
        files
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["README.md", "cli.js", "lib/a.js", "package.json"]
    );
    assert_eq!(files[1]["mode"], 0o755);
    assert_eq!(
        fs::read_to_string(cwd.join("package.json")).unwrap(),
        manifest.to_string()
    );
}

#[test]
fn invalid_manifests_and_failing_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(cwd.join("package.json"), "{}").unwrap();
    run(cwd, &[], false);
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"prepack":"exit 9"}}"#,
    )
    .unwrap();
    run(cwd, &[], false);
    assert!(!cwd.join("a-1.0.0.tgz").exists());
    run(cwd, &["--ignore-scripts"], true);
    assert!(cwd.join("a-1.0.0.tgz").exists());
}
