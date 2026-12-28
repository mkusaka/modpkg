//! Local and global prefix cases compared with npm CLI 12.2.3.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(cwd: &Path, args: &[&str], options: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(cwd)
        .env("HOME", cwd.join("home"))
        .env("PREFIX", cwd.join("global"))
        .envs(options.iter().copied())
        .args(args)
        .output()
        .unwrap()
}

fn assert_path(cwd: &Path, args: &[&str], options: &[(&str, &str)], expected: &Path) {
    let output = run(cwd, args, options);
    assert!(output.status.success(), "{args:?} {output:?}");
    let path = String::from_utf8(output.stdout).unwrap();
    let path = path.trim_end();
    assert_eq!(Path::new(path), expected);
    assert!(!path.ends_with(std::path::MAIN_SEPARATOR));
    assert!(
        !Path::new(path)
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    );
}

#[test]
fn linked_member_and_prefix_override() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let root = dir.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let root = dir.path().to_path_buf();
    let one = root.join("packages").join("one");
    let two = root.join("packages").join("two");
    fs::create_dir_all(&one).unwrap();
    fs::create_dir_all(&two).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::write(one.join("package.json"), r#"{"name":"one"}"#).unwrap();
    fs::write(two.join("package.json"), r#"{"name":"two"}"#).unwrap();
    let global = one.join("global");
    for cmd in ["prefix", "root"] {
        let expected = |prefix: &Path, global: bool| {
            if cmd == "prefix" {
                prefix.to_path_buf()
            } else if global && !cfg!(windows) {
                prefix.join("lib/node_modules")
            } else {
                prefix.join("node_modules")
            }
        };
        assert_path(&one, &[cmd], &[], &expected(&root, false));
        for args in [
            &["--long", "false", cmd][..],
            &["--no-progress", cmd],
            &[cmd, "-p", "--no-update-notifier"],
            &[cmd, "--unicode=false", "-l"],
        ] {
            assert_path(&one, args, &[], &expected(&root, false));
        }
        assert_path(&one, &[cmd, "--prefix", "./"], &[], &expected(&one, false));
        assert_path(
            &one,
            &[cmd, "--prefix", "../two"],
            &[],
            &expected(&two, false),
        );
        assert_path(&one, &[cmd, "--no-workspaces"], &[], &expected(&one, false));
        assert_path(
            &one,
            &[cmd],
            &[("npm_config_location", "global")],
            &expected(&global, true),
        );
        let conflict = run(&one, &[cmd], &[("npm_config_workspaces", "false")]);
        assert!(!conflict.status.success());
        assert!(
            String::from_utf8_lossy(&conflict.stderr)
                .contains("Cannot use --no-workspaces and --workspace")
        );
    }
}
