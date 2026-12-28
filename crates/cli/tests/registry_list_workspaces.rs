//! Read-only dist-tag and owner operations from a workspace subdirectory.
#[path = "support/registry.rs"]
mod registry;
use serde_json::json;
use std::{fs, net::TcpListener, process::Command};

fn invoke(mut cmd: Command, args: &[&str], target: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let member = root.join("packages/member");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let user = tmp.path().join("user.npmrc");
    for (path, scope) in [
        (user.clone(), "fallback"),
        (root.join(".npmrc"), "project"),
        (member.join(".npmrc"), "member"),
    ] {
        fs::write(path, format!("registry={origin}/{scope}/\n")).unwrap();
    }
    let payload = if args[0] == "dist-tag" {
        json!({"latest":"1.0.0"})
    } else {
        json!({"name":"member", "maintainers":[{"name":"owner","email":"test@example.invalid"}]})
    };
    let worker = registry::serve(listener, vec![("200 OK", payload)]);
    cmd.current_dir(member.join("src")).env_clear();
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
        .env("npm_config_userconfig", &user)
        .env("npm_config_globalconfig", tmp.path().join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    assert_eq!(
        worker.join().unwrap()[0].0,
        format!("GET {target}"),
        "{args:?}"
    );
    String::from_utf8(out.stdout).unwrap()
}

fn compare(args: &[&str], path: &str, expected: &str) {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), args, path);
    assert_eq!(actual, expected, "{args:?}");
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, args, path), "{args:?}");
    }
}

#[test]
fn dist_tag_list_uses_project_registry_and_labels_the_implicit_member() {
    compare(
        &["dist-tag", "ls"],
        "/project/-/package/member/dist-tags",
        "member:\nlatest: 1.0.0\n",
    );
    compare(
        &["dist-tag", "ls", "--no-workspaces"],
        "/member/-/package/member/dist-tags",
        "latest: 1.0.0\n",
    );
}

#[test]
fn explicit_dist_tag_package_skips_workspace_filter_lookup() {
    compare(
        &["dist-tag", "ls", "demo", "--workspace=missing"],
        "/project/-/package/demo/dist-tags",
        "latest: 1.0.0\n",
    );
}

#[test]
fn owner_list_uses_project_registry_unless_workspaces_are_disabled() {
    let output = "owner <test@example.invalid>\n";
    compare(&["owner", "ls"], "/project/member", output);
    compare(
        &["owner", "ls", "--no-workspaces"],
        "/member/member",
        output,
    );
}
