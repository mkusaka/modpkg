//! npm/cli view.execWorkspaces selects members only for local package specs.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

fn invoke(mut cmd: Command, cwd: &str, args: &[&str], name: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let root = home.join("project");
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
    fs::write(root.join(".npmrc"), "tag=next\n").unwrap();
    fs::write(member.join(".npmrc"), "tag=latest\n").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let reply = json!({
        "_id":name, "name":name,
        "dist-tags":{"latest":"1.0.0", "next":"1.1.0"},
        "versions":{
            "1.0.0":{"name":name,"version":"1.0.0"},
            "1.1.0":{"name":name,"version":"1.1.0"}
        }
    });
    let worker = registry::serve(listener, vec![("200 OK", reply)]);
    cmd.current_dir(root.join(cwd)).env_clear();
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
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("npm_config_userconfig", home.join("user.npmrc"))
        .env("npm_config_globalconfig", home.join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .env("npm_config_registry", format!("http://{address}/"))
        .args(["view", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    assert_eq!(worker.join().unwrap()[0].0, format!("GET /{name}"));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        stderr.contains("ignoring workspace config at"),
        cwd == "packages/member/src" && !args.contains(&"--silent"),
        "{out:?}"
    );
    let warning = stderr.contains("Ignoring workspaces for specified package(s)");
    assert_eq!(warning, name == "demo", "{out:?}");
    if args.contains(&"--color=always") {
        let title = "\x1b[94mIgnoring workspaces for specified package(s)\x1b[39m";
        assert!(stderr.contains(title), "{stderr}");
    }
    String::from_utf8(out.stdout).unwrap()
}

fn compare(cwd: &str, args: &[&str], name: &str, expected: Value) {
    let actual = invoke(Command::new(env!("CARGO_BIN_EXE_mod")), cwd, args, name);
    assert_eq!(serde_json::from_str::<Value>(&actual).unwrap(), expected);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, cwd, args, name), "{args:?}");
    }
}

#[test]
fn explicit_package_skips_invalid_filter_lookup() {
    compare(
        "",
        &["--workspace=missing", "demo", "version"],
        "demo",
        json!(["1.1.0"]),
    );
}

#[test]
fn explicit_package_warning_uses_the_entire_message_as_its_title() {
    let args = ["--workspace=missing", "--color=always", "demo", "version"];
    compare("", &args, "demo", json!(["1.1.0"]));
}

#[test]
fn local_view_from_member_descendant_uses_project_tag_and_workspace_key() {
    compare(
        "packages/member/src",
        &[".", "version"],
        "member",
        json!({"member":["1.1.0"]}),
    );
}

#[test]
fn disabling_workspaces_selects_the_members_own_config() {
    compare(
        "packages/member",
        &["--no-workspaces", ".", "version"],
        "member",
        json!(["1.0.0"]),
    );
}

#[test]
fn silent_view_suppresses_discovery_warning_without_changing_project_config() {
    compare(
        "packages/member/src",
        &["--silent", ".", "version"],
        "member",
        json!({"member":["1.1.0"]}),
    );
}
