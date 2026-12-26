//! CLI version and workspaces/libnpmversion/test/version.js release cases.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("version")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
fn read(root: &Path, file: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(file)).unwrap()).unwrap()
}

#[test]
fn list_and_update_lockfile() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        "{\r\n\t\"name\": \"fixture\",\r\n\t\"version\": \"1.2.0\",\r\n\t\"_id\": \"old\"\r\n}\r\n",
    )
    .unwrap();
    let lock = json!({"version":"1.2.0","lockfileVersion":3,"packages":{"":{"version":"1.2.0"},"node_modules/foo":{"version":"5.6.7"}}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let listed: Value = serde_json::from_str(&run(root, &["--json"], true)).unwrap();
    assert_eq!(listed["fixture"], "1.2.0");
    assert_eq!(listed["mod"], env!("CARGO_PKG_VERSION"));
    assert!(run(root, &[], true).contains("fixture: 1.2.0"));
    for (request, want) in [
        ("major", "2.0.0"),
        ("minor", "2.1.0"),
        ("patch", "2.1.1"),
        ("prepatch", "2.1.2-beta.0"),
        ("prerelease", "2.1.2-beta.1"),
        ("v3.4.5", "3.4.5"),
    ] {
        assert_eq!(
            run(
                root,
                &[request, "--preid=beta", "--no-git-tag-version"],
                true
            ),
            format!("v{want}")
        );
        assert_eq!(
            read(root, "package.json"),
            json!({"name":"fixture","version":want})
        );
        let updated = read(root, "package-lock.json");
        assert_eq!(updated["packages"][""]["version"], want);
        assert_eq!(updated["version"], want);
        assert_eq!(updated["packages"]["node_modules/foo"]["version"], "5.6.7");
    }
    assert!(
        fs::read_to_string(root.join("package.json"))
            .unwrap()
            .contains("\r\n\t\"version\"")
    );
    run(root, &["3.4.5"], false);
    run(root, &["nonsense"], false);
    assert_eq!(
        run(
            root,
            &[
                "3.4.5",
                "--allow-same-version",
                "--tag-version-prefix=release-"
            ],
            true
        ),
        "release-3.4.5"
    );
}

#[test]
fn preversion_failure_and_ignore_scripts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"foo","scripts":{"preversion":"exit 3"}}"#,
    )
    .unwrap();
    run(root, &["minor"], false);
    assert!(read(root, "package.json").get("version").is_none());
    assert_eq!(run(root, &["minor", "--ignore-scripts"], true), "v0.1.0");
}

#[test]
#[cfg(unix)]
fn lifecycle_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let script =
        "echo $npm_lifecycle_event $npm_package_version $npm_old_version $npm_new_version >> trace";
    let pkg = json!({"name":"fixture","version":"1.0.0","scripts":{"preversion":script,"version":script,"postversion":script}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    run(root, &["patch"], true);
    assert_eq!(
        fs::read_to_string(root.join("trace")).unwrap(),
        "preversion 1.0.0 1.0.0 1.0.1\nversion 1.0.1 1.0.0 1.0.1\npostversion 1.0.1 1.0.0 1.0.1\n"
    );
}

#[test]
fn only_tag_when_explicit_and_clean() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["config", "commit.gpgSign", "false"]);
    git(&["config", "tag.gpgSign", "false"]);
    fs::write(
        root.join("package.json"),
        r#"{"name":"foo","version":"1.0.0"}"#,
    )
    .unwrap();
    git(&["add", "package.json"]);
    git(&["commit", "-qm", "fixture"]);
    run(root, &["patch"], true);
    assert_eq!(git(&["tag"]), "");
    run(root, &["patch", "--git-tag-version"], false);
    assert_eq!(read(root, "package.json")["version"], "1.0.1");
    git(&["commit", "-qam", "before tag"]);
    run(
        root,
        &["minor", "--git-tag-version", "--message", "release %s"],
        true,
    );
    assert_eq!(git(&["tag"]), "v1.1.0");
    assert_eq!(git(&["log", "-1", "--format=%s"]), "release 1.1.0");
    run(root, &["patch", "--no-git-tag-version"], true);
    assert_eq!(run(root, &["from-git"], true), "v1.1.0");
    assert_eq!(git(&["status", "--porcelain"]), "");
}
