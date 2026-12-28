//! npm/cli Arborist treats a workspace's declared Git dependency as a root request.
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

#[test]
fn explicit_workspace_git_pin_survives_new_head_and_ci() {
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
    fs::write(repo.join("excluded.txt"), "not part of the package").unwrap();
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
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("EALLOWGIT"),
                "{out:?}"
            );
        }
    };
    let check = || {
        let dep = modules.join("demo");
        assert_eq!(read(dep.join("package.json"))["version"], "1.0.0");
        assert_eq!(
            fs::read_to_string(dep.join("index.js")).unwrap(),
            "module.exports = 1;"
        );
        assert!(!dep.join("excluded.txt").exists());
        assert!(!dep.join(".git").exists());
        let hidden = read(modules.join(".package-lock.json"));
        assert_eq!(hidden["packages"]["node_modules/demo"]["resolved"], spec);
        assert_eq!(
            read(modules.join("member/package.json"))["dependencies"]["demo"],
            spec
        );
    };
    run(&["install", "-w", "member", &spec], false);
    assert!(read(&member_manifest).get("dependencies").is_none());
    assert!(!lock.exists());
    run(&["install", "-w", "member", "--allow-git=all", &spec], true);
    assert!(read(&manifest).get("dependencies").is_none());
    assert_eq!(read(&member_manifest)["dependencies"]["demo"], spec);
    let bytes = fs::read(&lock).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    let packages = &doc["packages"];
    assert!(packages[""].get("dependencies").is_none());
    assert_eq!(packages["packages/member"]["dependencies"]["demo"], spec);
    assert_eq!(packages["node_modules/demo"]["resolved"], spec);
    check();

    fs::write(repo.join("index.js"), "module.exports = 2;").unwrap();
    git(&["commit", "-qam", "advance HEAD"]);
    assert_ne!(git(&["rev-parse", "HEAD"]), sha);
    fs::remove_dir_all(&modules).unwrap();
    run(&["ci"], false);
    assert!(!modules.join("demo").exists());
    run(&["ci", "--allow-git=root"], true);
    check();
    assert_eq!(fs::read(lock).unwrap(), bytes);
}
