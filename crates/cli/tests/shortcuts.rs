//! npm/cli test/lib/commands/{ll,root,get,set,version}.js
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], ok: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for key in std::env::vars_os().map(|(key, _)| key) {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .args(args);
    if args[0] == "completion" {
        cmd.env("COMP_CWORD", (args.len() - 3).to_string());
    }
    let result = cmd.output().unwrap();
    assert_eq!(result.status.success(), ok, "{args:?}: {result:?}");
    String::from_utf8(if ok { result.stdout } else { result.stderr })
        .unwrap()
        .trim_end()
        .into()
}

#[test]
fn config_shortcuts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("user.npmrc");
    fs::write(&file, "tag=beta\n").unwrap();
    assert_eq!(run(root, &["get", "tag"], true), "beta");
    assert!(run(root, &["set"], false).contains("Usage:"));
    assert_eq!(run(root, &["set", "fund=true"], true), "");
    assert_eq!(run(root, &["get", "fund"], true), "true");
    assert_eq!(
        fs::read_to_string(&file).unwrap().replace("\r\n", "\n"),
        "tag=beta\nfund=true\n"
    );
    fs::write(&file, "editor=vigor\n").unwrap();
    assert_eq!(run(root, &["get", "editor"], true), "vigor");
}

#[test]
fn config_completions() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["get", "set"] {
        assert_eq!(
            run(
                tmp.path(),
                &["completion", "--", "mod", name, "edito"],
                true
            ),
            "editor"
        );
    }
}

#[test]
fn versions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    assert_eq!(
        run(root, &["completion", "--", "mod", "version", ""], true),
        "major\nminor\npatch\npremajor\npreminor\nprepatch\nprerelease\nfrom-git"
    );
    assert_eq!(
        run(
            root,
            &["completion", "--", "mod", "version", "major", ""],
            true
        ),
        ""
    );
    assert!(run(root, &["version", "major", "minor"], false).contains("EUSAGE"));
}

#[test]
fn module_root_and_long_list() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("node_modules/pkg");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        root.join("package.json"),
        json!({"name":"top","version":"1.0.0","dependencies":{"pkg":"*"}}).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("package.json"),
        json!({"name":"pkg","version":"1.0.0","description":"hello"}).to_string(),
    )
    .unwrap();
    assert_eq!(
        Path::new(&run(root, &["root"], true))
            .canonicalize()
            .unwrap(),
        root.join("node_modules").canonicalize().unwrap()
    );
    let expected = run(root, &["ls", "--long", "pkg", "--json"], true);
    assert_eq!(run(root, &["ll", "pkg", "--json"], true), expected);
    assert_ne!(run(root, &["ls", "pkg", "--json"], true), expected);
}
