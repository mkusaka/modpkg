//! Offline dry-run scenarios from npm/cli test/lib/commands/publish.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn write(dir: &Path, pkg: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}
fn invoke(dir: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env_remove("npm_config_registry")
        .env_remove("NPM_CONFIG_REGISTRY")
        .arg("publish")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}

// npm/cli test/lib/commands/{publish,stage/index}.js. Run without any user config.
fn implicit_destination(args: &[&str], name: &str, npmrc: &str) -> String {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(
        dir,
        json!({"name":name,"description":"npm test package","version":"1.0.0"}),
    );
    fs::write(dir.join(".npmrc"), npmrc).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.env_clear();
    #[cfg(windows)]
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_globalconfig", dir.join("global.npmrc"))
        .args(args)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn stage_publish_requires_login() {
    let err = implicit_destination(&["stage", "publish"], "@npmcli/test-package", "");
    assert!(err.contains("ENEEDAUTH"), "{err}");
}

#[test]
fn publish_requires_login_to_default_registry() {
    let err = implicit_destination(&["publish"], "@npmcli/test-package", "");
    assert!(err.contains("ENEEDAUTH"), "{err}");
    assert!(
        err.contains("This command requires you to be logged in to https://registry.npmjs.org/"),
        "{err}"
    );
}

fn configured_registry(name: &str, scope: &str) {
    let npmrc = format!(
        "{scope}registry=https://other.registry.npmjs.org\n//registry.npmjs.org/:_authToken=test-auth-token\n"
    );
    let err = implicit_destination(&["publish"], name, &npmrc);
    assert!(err.contains("ENEEDAUTH"), "{err}");
    let expected = "This command requires you to be logged in to https://other.registry.npmjs.org";
    assert!(err.contains(expected), "{err}");
    assert!(!err.contains("test-auth-token"));
}

#[test]
fn publish_requires_login_to_configured_registry() {
    configured_registry("@npmcli/test-package", "");
}

#[test]
fn publish_requires_login_to_scope_configured_registry() {
    configured_registry("@npm/test-package", "scope=@npm\n");
}

#[test]
fn preview_without_credentials_or_registry_requests() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let registry = format!("http://{}/", listener.local_addr().unwrap());
    write(
        dir,
        json!({"name":"@test/pkg","version":"1.0.0","publishConfig":{"registry":registry}}),
    );
    let text = invoke(dir, &["--dry-run", "--registry", &registry], true);
    assert_eq!(text.trim(), "+ @test/pkg@1.0.0");
    let data: Value =
        serde_json::from_str(&invoke(dir, &["--dry-run", "--json", "--offline"], true)).unwrap();
    assert_eq!(data["@test/pkg"]["entryCount"], 1);
    assert_eq!(data["@test/pkg"]["filename"], "test-pkg-1.0.0.tgz");
    assert!(!dir.join("test-pkg-1.0.0.tgz").exists());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn hooks_and_mandatory_dry_run() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let events = [
        "prepublishOnly",
        "prepack",
        "prepare",
        "postpack",
        "publish",
        "postpublish",
    ];
    let mut pkg = json!({"name":"sample","version":"1.0.0","scripts":{}});
    for event in events {
        pkg["scripts"][event] = format!("echo {event}>>trace").into();
    }
    write(dir, pkg);
    fs::write(
        dir.join(".npmrc"),
        "registry=http://127.0.0.1:1/\n//127.0.0.1:1/:_authToken=test-auth-token\n",
    )
    .unwrap();
    assert!(invoke(dir, &[], false).contains("ENOTSUP"));
    fs::remove_file(dir.join(".npmrc")).unwrap();
    invoke(dir, &["--dry-run", "--ignore-scripts"], true);
    assert!(!dir.join("trace").exists());
    invoke(dir, &["--dry-run"], true);
    assert_eq!(
        fs::read_to_string(dir.join("trace"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        events
    );
}

#[test]
fn invalid_tag_access_and_project_policy() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(dir, json!({"name":"sample","version":"1.0.0"}));
    for tag in ["1.2.3", "^2", "bad tag"] {
        invoke(dir, &["--dry-run", "--tag", tag], false);
    }
    assert!(invoke(dir, &["--dry-run", "--access=restricted"], false).contains("EUNSCOPED"));
    write(dir, json!({"name":"sample","version":"1.0.0-beta.0"}));
    assert!(invoke(dir, &["--dry-run"], false).contains("prerelease"));
    invoke(dir, &["--dry-run", "--tag=beta"], true);
    write(
        dir,
        json!({"name":"sample","version":"1.0.0-beta.0","publishConfig":{"tag":"next"}}),
    );
    invoke(dir, &["--dry-run"], true);
    write(
        dir,
        json!({"name":"sample","version":"1.0.0","packageExtensions":{}}),
    );
    assert!(invoke(dir, &["--dry-run"], false).contains("EPACKAGEEXTENSIONS"));
    write(
        dir,
        json!({"name":"sample","version":"1.0.0","scripts":{"prepublishOnly":"node inject.js"}}),
    );
    fs::write(dir.join("inject.js"),"const fs = require('fs'); const p = require('./package.json'); p.packageExtensions = {}; fs.writeFileSync('package.json', JSON.stringify(p))").unwrap();
    assert!(invoke(dir, &["--dry-run"], false).contains("EPACKAGEEXTENSIONS"));
}

#[test]
fn skip_private_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(
        dir,
        json!({"name":"root","private":true,"workspaces":["packages/*"]}),
    );
    write(
        &dir.join("packages/a"),
        json!({"name":"a","version":"1.0.0","private":true}),
    );
    write(
        &dir.join("packages/b"),
        json!({"name":"b","version":"1.0.0"}),
    );
    let out = invoke(dir, &["--workspaces", "--dry-run"], true);
    assert_eq!(out.trim(), "+ b@1.0.0");
    assert!(invoke(dir, &["--dry-run"], false).contains("EPRIVATE"));
}

#[test]
fn configured_tags_respect_manifest_and_cli_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "tag=beta\naccess=restricted\ndry-run=true\n",
    )
    .unwrap();
    let mut pkg = json!({"name":"@sample/project","version":"1.0.0-beta.0"});
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .arg("publish")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    write(root, pkg.clone());
    assert!(run(&[]).contains("tag beta and restricted"));
    pkg["publishConfig"] = json!({"tag":"canary","access":"public"});
    write(root, pkg);
    assert!(run(&[]).contains("tag canary and public"));
    assert!(run(&["--tag=next", "--access=restricted"]).contains("tag next and restricted"));
}

// npm/cli test/lib/commands/publish.js:761
#[test]
fn bare_basic_auth_does_not_grant_scope_access() {
    let err = implicit_destination(
        &["publish"],
        "@npm/test-package",
        "scope=@npm\nregistry=https://other.registry.npmjs.org\n_auth=dXNlcjpwYXNz\n",
    );
    assert!(err.contains("ENEEDAUTH"), "{err}");
    let expected = "This command requires you to be logged in to https://other.registry.npmjs.org";
    assert!(err.contains(expected), "{err}");
    assert!(!err.contains("dXNlcjpwYXNz"));
}
