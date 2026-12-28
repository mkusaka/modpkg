//! CLI outdated uses npm.prefix for its actual tree, registry and default tag.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};

fn project(root: &Path) {
    fs::create_dir_all(root.join("node_modules")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    for member in ["alpha", "beta"] {
        let dir = root.join("packages").join(member);
        let name = format!("dep-{member}");
        let dep = dir.join("node_modules").join(&name);
        fs::create_dir_all(&dep).unwrap();
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({
                "name":member,"version":"1.0.0","dependencies":{(name.clone()):"^1.0.0"}
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            dep.join("package.json"),
            json!({
                "name":name,"version":"1.0.0"
            })
            .to_string(),
        )
        .unwrap();
        let link = root.join("node_modules").join(member);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&dir, link).unwrap();
    }
}

fn invoke(mut cmd: Command, root: &Path, args: &[&str], owner: &str, scope: &str) -> String {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let member = root.join("packages/alpha");
    let user = home.path().join("user.npmrc");
    fs::write(&user, format!("registry={origin}/fallback/\n")).unwrap();
    fs::write(
        root.join(".npmrc"),
        format!("registry={origin}/project/\ntag=next\n"),
    )
    .unwrap();
    fs::write(
        member.join(".npmrc"),
        format!("registry={origin}/member/\ntag=latest\n"),
    )
    .unwrap();
    let name = format!("dep-{owner}");
    let reply = json!({
        "name":name, "dist-tags":{"latest":"1.1.0","next":"1.2.0"},
        "versions":{
            "1.1.0":{"name":name,"version":"1.1.0"},
            "1.2.0":{"name":name,"version":"1.2.0"}
        }
    });
    let disabled = args.contains(&"--no-workspaces");
    let worker = (!disabled)
        .then(|| registry::serve(listener.try_clone().unwrap(), vec![("200 OK", reply)]));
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
    let result = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", &user)
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .args(["outdated", "--json"])
        .args(args)
        .output()
        .unwrap();
    let Some(worker) = worker else {
        assert_eq!(result.status.code(), Some(0), "{args:?} {result:?}");
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(result.stdout, b"{}\n");
        return String::from_utf8(result.stdout).unwrap();
    };
    assert_eq!(result.status.code(), Some(1), "{args:?} {result:?}");
    assert_eq!(
        worker.join().unwrap()[0].0,
        format!("GET /{scope}/{name}"),
        "{args:?}"
    );
    String::from_utf8(result.stdout).unwrap()
}

fn compare(args: &[&str], owner: &str, scope: &str, version: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    project(&root);
    let actual = invoke(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        &root,
        args,
        owner,
        scope,
    );
    let doc: Value = serde_json::from_str(&actual).unwrap();
    assert_eq!(doc.as_object().unwrap().len(), 1, "{doc}");
    let row = &doc[format!("dep-{owner}")];
    assert_eq!(row["current"], "1.0.0");
    assert_eq!(row["wanted"], version);
    assert_eq!(row["latest"], version);
    assert_eq!(row["dependent"], owner);
    assert!(
        Path::new(row["location"].as_str().unwrap())
            .join("package.json")
            .is_file()
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, invoke(npm, &root, args, owner, scope), "{args:?}");
    }
}

#[test]
fn implicit_outdated_uses_project_tag_from_member_descendant() {
    compare(&[], "alpha", "project", "1.2.0");
}

#[test]
fn explicit_member_and_tag_replace_implicit_choices() {
    compare(
        &["--workspace=beta", "--tag=latest"],
        "beta",
        "project",
        "1.1.0",
    );
    compare(
        &["--prefix=../../..", "--workspace=beta"],
        "beta",
        "project",
        "1.2.0",
    );
}

#[test]
fn local_prefix_uses_member_config() {
    compare(&["--prefix=.."], "alpha", "member", "1.1.0");
}

#[test]
fn disabled_workspaces_skip_member_lookups() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    project(&root);
    let check = |cmd| invoke(cmd, &root, &["--no-workspaces"], "alpha", "member");
    let actual = check(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, check(npm));
    }
}
