//! Port of npm/cli test/lib/commands/config.js using isolated home and prefix paths.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(root: &Path, args: &[&str]) -> Output {
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(project)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("DEMO_SECRET", "sensitive-value")
        .arg("config")
        .args(args)
        .output()
        .unwrap()
}
fn ok(root: &Path, args: &[&str]) -> String {
    let out = invoke(root, args);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn set_and_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let user = d.join(".npmrc");
    fs::write(
        &user,
        "; comment\r\naudit=false\r\n//example.invalid/:_authToken=${DEMO_SECRET}\r\n",
    )
    .unwrap();
    ok(d, &["set", "access", "restricted", "all=false", "audit"]);
    assert_eq!(
        ok(d, &["get", "access", "all"]),
        "access=restricted\nall=false\n"
    );
    let contents = fs::read_to_string(&user).unwrap();
    assert!(contents.starts_with("; comment\r\n//example.invalid/:_authToken=${DEMO_SECRET}\r\n"));
    assert!(!contents.contains("audit="));
    ok(
        d,
        &[
            "set",
            "@example:registry=https://registry.example/",
            "save-prefix=~",
        ],
    );
    assert_eq!(
        ok(d, &["get", "@example:registry"]),
        "https://registry.example/\n"
    );
    ok(d, &["delete", "access", "all"]);
    ok(d, &["rm", "save-prefix"]);
    assert_eq!(ok(d, &["get", "save-prefix"]), "undefined\n");
    let before = fs::read(&user).unwrap();
    for args in [
        &["delete"][..],
        &["set"],
        &["set", "tag=abc", "bad-option=true"],
        &["set", "tag=one\ntwo"],
        &["set", "production=true"],
        &["set", "_authToken=bad"],
    ] {
        assert!(!invoke(d, args).status.success());
        assert_eq!(fs::read(&user).unwrap(), before);
    }
}
#[test]
fn protected_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    ok(
        d,
        &["set", "//example.invalid/:_authToken", "sensitive-value"],
    );
    let user = d.join(".npmrc");
    assert!(
        fs::read_to_string(&user)
            .unwrap()
            .contains("//example.invalid/:_authToken=sensitive-value")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&user).unwrap().permissions().mode() & 0o077, 0);
    }
    fs::write(d.join("project/.npmrc"),"offline=true\nproxy=https://user:sensitive-value@proxy.example/\nemail=sensitive-value\ntag=${DEMO_SECRET}\n").unwrap();
    for args in [
        &["list"][..],
        &["ls", "--long"],
        &["get"],
        &["list", "--json"],
    ] {
        let out = ok(d, args);
        assert!(!out.contains("sensitive-value"));
    }
    for key in ["//example.invalid/:_authToken", "email", "proxy", "tag"] {
        let out = invoke(d, &["get", "offline", key]);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("sensitive-value"));
    }
    let public: Value = serde_json::from_str(&ok(d, &["list", "--json"])).unwrap();
    assert_eq!(public["offline"], true);
    assert!(public.get("proxy").is_none());
    ok(d, &["delete", "//example.invalid/:_authToken"]);
    assert!(
        !fs::read_to_string(&user)
            .unwrap()
            .contains("sensitive-value")
    );
}
#[test]
fn save_location_and_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    ok(d, &["set", "tag=global", "--global"]);
    ok(d, &["set", "tag=user"]);
    ok(d, &["set", "tag=project", "--location=project"]);
    assert_eq!(ok(d, &["get", "tag"]), "project\n");
    ok(d, &["del", "tag", "--location=project"]);
    assert_eq!(ok(d, &["get", "tag"]), "user\n");
    ok(d, &["delete", "tag"]);
    assert_eq!(ok(d, &["get", "tag"]), "global\n");
    ok(d, &["delete", "tag", "--location=global"]);
    assert!(
        !fs::read_to_string(d.join("etc/npmrc"))
            .unwrap()
            .contains("tag=")
    );
}
#[test]
fn project_cannot_redirect_user_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::create_dir(d.join("project")).unwrap();
    fs::write(
        d.join("project/.npmrc"),
        "userconfig=../untouched\nlocation=global\n",
    )
    .unwrap();
    fs::write(d.join("untouched"), "untouched").unwrap();
    ok(d, &["set", "tag=test"]);
    assert_eq!(fs::read_to_string(d.join(".npmrc")).unwrap(), "tag=test\n");
    assert_eq!(
        fs::read_to_string(d.join("untouched")).unwrap(),
        "untouched"
    );
}
