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
        .arg("publish")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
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
    assert!(invoke(dir, &[], false).contains("ENOTSUP"));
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
