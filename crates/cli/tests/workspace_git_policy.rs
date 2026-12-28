//! npm Arborist build-ideal-tree.js looks up anonymous Git names before
//! placing workspace links. Named specs skip that early manifest request.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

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

fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Anonymous,
    Named,
    VirtualLink,
    ActualLink,
    LinkedStrategy,
}

fn check_request(request: Request) {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let repo = home.join("fixture");
    let project = home.join("project");
    let member = project.join("packages/member");
    fs::create_dir(&repo).unwrap();
    fs::create_dir_all(&member).unwrap();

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
    git(&["add", "."]);
    git(&["commit", "-qm", "initial"]);
    let sha = git(&["rev-parse", "HEAD"]);
    let url = url::Url::from_file_path(&repo).unwrap();
    let spec = format!("git+{url}#{sha}");
    let manifest = project.join("package.json");
    let member_manifest = member.join("package.json");
    let lock = project.join("package-lock.json");
    let modules = project.join("node_modules");
    fs::write(
        &manifest,
        r#"{"name":"app","version":"1.0.0","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(&member_manifest, r#"{"name":"member","version":"1.0.0"}"#).unwrap();
    fs::write(project.join(".npmrc"),
        "registry=http://127.0.0.1:1/\nfetch-retries=0\nignore-scripts=true\naudit=false\nfund=false\n",
    ).unwrap();

    let run = |args: &[&str], success: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        isolated(&mut cmd, &project, home);
        let out = cmd.args(args).output().unwrap();
        assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
        if !success {
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("EALLOWGIT") && stderr.contains("non-root"),
                "{out:?}"
            );
        }
    };

    match request {
        Request::VirtualLink => {
            run(&["install", "--package-lock-only"], true);
            assert!(!modules.join("member").exists());
            assert_eq!(read(&lock)["packages"]["node_modules/member"]["link"], true);
        }
        Request::ActualLink => {
            run(&["install"], true);
            assert_eq!(read(modules.join("member/package.json"))["name"], "member");
            fs::remove_file(&lock).unwrap();
            fs::remove_file(modules.join(".package-lock.json")).unwrap();
        }
        _ => {}
    }
    let original = fs::read(&member_manifest).unwrap();
    let mut args = vec!["install", "-w", "member", "--allow-git=root"];
    if request == Request::LinkedStrategy {
        args.push("--install-strategy=linked");
    }
    let named = format!("demo@{spec}");
    args.push(if request == Request::Named {
        &named
    } else {
        &spec
    });
    run(&args, request != Request::Anonymous);
    assert!(read(&manifest).get("dependencies").is_none());
    if request == Request::Anonymous {
        assert_eq!(fs::read(member_manifest).unwrap(), original);
        assert!(!lock.exists());
        assert!(!modules.join("demo").exists());
        assert!(!member.join("node_modules/demo").exists());
        return;
    }

    let packages = &read(lock)["packages"];
    assert_eq!(read(member_manifest)["dependencies"]["demo"], spec);
    assert_eq!(packages["packages/member"]["dependencies"]["demo"], spec);
    assert_eq!(packages["node_modules/demo"]["resolved"], spec);
    let dep = if request == Request::LinkedStrategy {
        member.join("node_modules/demo")
    } else {
        modules.join("demo")
    };
    assert_eq!(
        fs::read_to_string(dep.join("index.js")).unwrap(),
        "module.exports = 1;"
    );
}

#[test]
fn anonymous_git_lookup_precedes_workspace_link_placement() {
    check_request(Request::Anonymous);
}

#[test]
fn named_git_request_resolves_after_member_link_placement() {
    check_request(Request::Named);
}

#[test]
fn anonymous_git_request_can_use_a_virtual_member_link() {
    check_request(Request::VirtualLink);
}

#[test]
fn anonymous_git_request_can_use_an_actual_member_link_without_locks() {
    check_request(Request::ActualLink);
}

#[test]
fn linked_strategy_synthesizes_member_link_before_anonymous_git_lookup() {
    check_request(Request::LinkedStrategy);
}
