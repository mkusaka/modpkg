//! PackageUrlCommand sets pacote's where to localPrefix, even for explicit dots.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn invoke(mut cmd: Command, args: &[&str], permitted: bool) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    for (dir, name) in [("", "app"), ("packages/a", "alpha"), ("packages/b", "beta")] {
        let dir = root.join(dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let mut pkg = json!({
            "name":name, "version":"1.0.0",
            "homepage":format!("https://example.invalid/{name}/docs"),
            "bugs":format!("https://example.invalid/{name}/issues"),
            "repository":format!("git+https://github.com/example/{name}.git")
        });
        if name == "app" {
            pkg["workspaces"] = json!(["packages/*"]);
        }
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    cmd.current_dir(root.join("packages/a/src")).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let out = cmd
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env("npm_config_userconfig", tmp.path().join("user.npmrc"))
        .env("npm_config_globalconfig", tmp.path().join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .arg(args[0])
        .args(["--offline", "--browser=false", "--json"])
        .args(&args[1..])
        .output()
        .unwrap();
    assert_eq!(out.status.success(), permitted, "{args:?} {out:?}");
    if !permitted {
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("EALLOWDIRECTORY"),
            "{out:?}"
        );
        return String::new();
    }
    String::from_utf8(out.stdout).unwrap()
}

fn compare(args: &[&str], url: Option<&str>) {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args, url.is_some());
    if let Some(url) = url {
        assert_eq!(serde_json::from_str::<Value>(&actual).unwrap()["url"], url);
    }
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args, url.is_some()), "{args:?}");
    }
}

#[test]
fn docs_distinguishes_an_implicit_member_from_an_explicit_dot() {
    compare(&["docs"], Some("https://example.invalid/alpha/docs"));
    compare(&["docs", "."], Some("https://example.invalid/app/docs"));
    compare(
        &["docs", "--no-workspaces", "."],
        Some("https://example.invalid/alpha/docs"),
    );
}

#[test]
fn explicit_url_packages_use_project_paths_and_skip_member_filters() {
    compare(
        &["bugs", "--workspace=missing", "./packages/b"],
        Some("https://example.invalid/beta/issues"),
    );
    compare(
        &["repo", "--workspace=beta"],
        Some("https://github.com/example/beta"),
    );
}

#[test]
fn directory_refusal_applies_to_expanded_members_and_explicit_paths() {
    compare(&["docs", "--allow-directory=none"], None);
    compare(&["docs", "--allow-directory=none", "."], None);
}
