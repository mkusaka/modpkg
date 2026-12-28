//! npm Arborist reify.js checks the incoming declaration before allowing a
//! remote source. A hoisted location or a cache hit does not grant permission.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn isolated(cmd: &mut Command, cwd: &Path, home: &Path) {
    cmd.current_dir(cwd).env_clear();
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
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("npm_config_userconfig", home.join("user.npmrc"))
        .env("npm_config_cache", home.join("cache"));
}

fn run(root: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    isolated(&mut cmd, root, root);
    cmd.args(args).output().unwrap()
}

fn project(root: &Path, name: &str, spec: &str) -> Value {
    let app = json!({"name":"app","version":"1.0.0","workspaces":["packages/*"]});
    let member = json!({"name":"member","version":"1.0.0","dependencies":{(name):spec}});
    fs::create_dir_all(root.join("packages/member")).unwrap();
    fs::write(root.join("package.json"), app.to_string()).unwrap();
    fs::write(
        root.join("packages/member/package.json"),
        member.to_string(),
    )
    .unwrap();
    fs::write(root.join(".npmrc"),
        "registry=http://127.0.0.1:1/\nreplace-registry-host=never\nignore-scripts=true\naudit=false\nfund=false\n",
    ).unwrap();
    json!({"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{
            "":app,
            "packages/member":member,
            "node_modules/member":{"resolved":"packages/member","link":true}
        }
    })
}

fn cached(root: &Path, name: &str, url: &str, mut package: Value) -> Value {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    package["version"] = json!("1.0.0");
    let mut manifest = package.clone();
    manifest["name"] = json!(name);
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    let out = run(root, &["pack", "--offline", &format!("./{name}")]);
    assert!(out.status.success(), "{out:?}");
    let bytes = fs::read(root.join(format!("{name}-1.0.0.tgz"))).unwrap();
    let digest = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    let sri = modpkg_ssri::Integrity::parse(&digest).unwrap();
    modpkg_cacache::write(&root.join("cache/_cacache"), &sri, &bytes).unwrap();
    package["integrity"] = json!(digest);
    package["resolved"] = json!(url);
    package
}

fn rejected(root: &Path, doc: Value, allow: &str, policy_errors: &[&str]) {
    let lock = root.join("package-lock.json");
    let bytes = serde_json::to_vec(&doc).unwrap();
    fs::write(&lock, &bytes).unwrap();
    let out = run(root, &["ci", "--offline", allow]);
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        policy_errors
            .iter()
            .chain(["EUSAGE", "EINVALIDLOCK", "EINVALIDLOCATION"].iter())
            .any(|code| stderr.contains(*code)),
        "{out:?}"
    );
    assert!(!root.join("node_modules/demo").exists());
    assert!(!root.join("packages/member/node_modules/demo").exists());
    assert!(!root.join("node_modules/wrapper/node_modules/demo").exists());
    assert!(!root.join("node_modules/.package-lock.json").exists());
    assert_eq!(fs::read(lock).unwrap(), bytes);
}

const REMOTE: &str = "http://127.0.0.1:2/demo.tgz";

#[test]
fn registry_range_does_not_authorize_lock_only_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut doc = project(root, "demo", "^1.0.0");
    doc["packages"]["node_modules/demo"] = cached(root, "demo", REMOTE, json!({}));
    rejected(root, doc, "--allow-remote=root", &["EALLOWREMOTE"]);
}

#[test]
fn hoisted_transitive_remote_is_not_a_direct_workspace_request() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut doc = project(root, "wrapper", "1.0.0");
    doc["packages"]["node_modules/demo"] = cached(root, "demo", REMOTE, json!({}));
    doc["packages"]["node_modules/wrapper"] = cached(
        root,
        "wrapper",
        "http://127.0.0.1:1/wrapper/-/wrapper-1.0.0.tgz",
        json!({"dependencies":{"demo":REMOTE}}),
    );
    rejected(root, doc, "--allow-remote=root", &["EALLOWREMOTE"]);
}

#[test]
fn workspace_url_does_not_authorize_a_different_locked_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut doc = project(root, "demo", "http://127.0.0.1:2/requested.tgz");
    doc["packages"]["node_modules/demo"] = cached(root, "demo", REMOTE, json!({}));
    rejected(root, doc, "--allow-remote=root", &["EALLOWREMOTE"]);
}

// Enforce the full local Git pin, even for two commits of the same repository.
#[test]
fn workspace_git_pin_must_match_the_locked_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let repo = home.join("fixture");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        isolated(&mut cmd, &repo, home);
        let result = cmd
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet", "--template="]);
    fs::write(
        repo.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","files":["index.js"]}"#,
    )
    .unwrap();
    fs::write(repo.join("index.js"), "module.exports = 1;").unwrap();
    fs::write(repo.join("excluded.txt"), "not part of the package").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "initial"]);
    let sha = git(&["rev-parse", "HEAD"]);
    let url = url::Url::from_file_path(&repo).unwrap();
    let spec = format!("git+{url}#{sha}");
    fs::write(repo.join("index.js"), "module.exports = 2;").unwrap();
    git(&["commit", "-qam", "different checkout"]);
    let other = git(&["rev-parse", "HEAD"]);
    assert_ne!(other, sha);
    let mut doc = project(home, "demo", &spec);
    doc["packages"]["node_modules/demo"] = json!({
        "version":"1.0.0", "resolved":format!("git+{url}#{other}")
    });
    rejected(home, doc, "--allow-git=root", &["EALLOWGIT", "EINVALIDGIT"]);
}

#[test]
fn direct_workspace_peer_respects_the_remote_policy_on_cache_hits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut doc = project(root, "demo", REMOTE);
    let member = &mut doc["packages"]["packages/member"];
    let peers = member
        .as_object_mut()
        .unwrap()
        .shift_remove("dependencies")
        .unwrap();
    member["peerDependencies"] = peers;
    fs::write(
        root.join("packages/member/package.json"),
        member.to_string(),
    )
    .unwrap();
    doc["packages"]["node_modules/demo"] = cached(root, "demo", REMOTE, json!({}));
    rejected(root, doc.clone(), "--allow-remote=none", &["EALLOWREMOTE"]);
    let out = run(root, &["ci", "--offline", "--allow-remote=root"]);
    assert!(out.status.success(), "{out:?}");
    assert!(root.join("node_modules/demo/package.json").is_file());
    let hidden: Value =
        serde_json::from_slice(&fs::read(root.join("node_modules/.package-lock.json")).unwrap())
            .unwrap();
    assert_eq!(hidden["packages"]["node_modules/demo"]["resolved"], REMOTE);
    assert_eq!(
        fs::read(root.join("package-lock.json")).unwrap(),
        serde_json::to_vec(&doc).unwrap()
    );
}
