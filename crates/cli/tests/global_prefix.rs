//! npm/cli test/lib/cli/global-prefix.js.
#[path = "../src/commands/prefix/global_prefix.rs"]
mod global_prefix;

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

type Env = BTreeMap<OsString, OsString>;

fn isolate(user_config: &str) -> (tempfile::TempDir, PathBuf, Env) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["project", "user", "global"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    let project = root.join("project");
    fs::write(project.join("package.json"), "{}").unwrap();
    let user = root.join("user/npmrc");
    let global = root.join("global/npmrc");
    fs::write(&user, user_config).unwrap();
    fs::write(&global, "").unwrap();
    let env = Env::from([
        ("HOME".into(), root.join("user").into_os_string()),
        ("npm_config_userconfig".into(), user.into_os_string()),
        ("npm_config_globalconfig".into(), global.into_os_string()),
    ]);
    (dir, project, env)
}

#[test]
fn from_config() {
    let (_dir, cwd, env) = isolate("prefix=global/prefix\n");
    let (config, prefix) = global_prefix::load(&cwd, env, &BTreeMap::new()).unwrap();
    assert_eq!(config.prefix(), Some(cwd.as_path()));
    assert_eq!(prefix, cwd.join("global/prefix"));
    assert!(!prefix.exists());
}

#[test]
fn rejects_bad_config() {
    let (_dir, cwd, mut env) = isolate("");
    let bad = cwd.join("bad config");
    fs::write(&bad, "").unwrap();
    for key in ["npm_config_globalconfig", "npm_config_userconfig"] {
        env.insert(key.into(), bad.as_os_str().to_owned());
    }
    let error = global_prefix::load(&cwd, env, &BTreeMap::new()).unwrap_err();
    assert!(error.contains("double-loading config"), "{error}");
    assert!(error.contains("bad config"), "{error}");
}

#[test]
fn preserves_environment_changes() {
    let (_dir, cwd, mut env) = isolate("fund=false\n");
    let mut expected = env.clone();
    let key = OsString::from("npm_test_global_prefix_added");
    expected.insert(key.clone(), "added".into());
    // Inject an update during iteration without mutating a shared process environment.
    let snapshot = env.clone().into_iter().chain(std::iter::from_fn(|| {
        env.insert(key.clone(), "added".into());
        None
    }));
    let (config, _) = global_prefix::load(&cwd, snapshot, &BTreeMap::new()).unwrap();
    assert_eq!(config.get("fund"), Some("false"));
    assert_eq!(env, expected);
}

#[test]
fn honors_prefix() {
    let (dir, cwd, mut env) = isolate("prefix=from-user\n");
    let prefix = dir.path().join("prefix");
    env.insert("npm_config_prefix".into(), prefix.as_os_str().to_owned());
    let (_, actual) = global_prefix::load(&cwd, env.clone(), &BTreeMap::new()).unwrap();
    assert_eq!(actual, prefix);
    let output = prefix_output(&cwd, env);
    assert!(output.status.success(), "{output:?}");
    let printed = String::from_utf8(output.stdout).unwrap();
    assert_eq!(Path::new(printed.trim_end()), prefix);
}

#[test]
fn variable_case_follows_platform() {
    let (dir, cwd, mut env) = isolate("prefix=${Npm_Test_Global_Prefix}\n");
    let prefix = dir.path().join("prefix");
    let key = OsString::from("NPM_TEST_GLOBAL_PREFIX");
    env.insert(key, prefix.as_os_str().to_owned());
    let (_, actual) = global_prefix::load(&cwd, env, &BTreeMap::new()).unwrap();
    if cfg!(windows) {
        assert_eq!(actual, prefix);
    } else {
        assert_eq!(actual, cwd.join("${Npm_Test_Global_Prefix}"));
    }
}

// npm/cli test/bin/npm-prefix.js. Exercise the native global-prefix entry
// through the shipped executable, without inheriting developer configuration.
fn prefix_output(cwd: &Path, env: Env) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .args(["prefix", "--global"])
        .output()
        .unwrap()
}

#[test]
fn prints_global_prefix() {
    let (dir, cwd, mut env) = isolate("");
    let prefix = dir.path().join("global prefix");
    env.insert("npm_config_prefix".into(), prefix.clone().into_os_string());
    let out = prefix_output(&cwd, env);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
    assert_eq!(text, format!("{}\n", prefix.display()));
    assert!(!prefix.exists());
}

#[test]
fn prefix_lookup_error_exits_one() {
    let (_dir, cwd, mut env) = isolate("");
    let path = cwd.join("bad config");
    fs::write(&path, "").unwrap();
    for key in ["npm_config_globalconfig", "npm_config_userconfig"] {
        env.insert(key.into(), path.as_os_str().to_owned());
    }
    let out = prefix_output(&cwd, env);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("double-loading config"), "{error}");
    assert!(error.contains("bad config"), "{error}");
    assert_eq!(error.lines().count(), 1, "{error}");
}

#[test]
fn root_and_prefix_resolve_location_and_global_shorthands() {
    let (_dir, cwd, env) = isolate("prefix=global/prefix\n");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&cwd)
            .env_clear()
            .envs(&env)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        out.stdout
    };
    for cmd in ["root", "prefix"] {
        let global = run(&[cmd, "--global"]);
        let local = run(&[cmd]);
        assert_ne!(global, local);
        assert_eq!(run(&["-L", "global", cmd]), global);
        assert_eq!(run(&[cmd, "-L=global"]), global);
        assert_eq!(run(&["-g", "true", cmd, "--silent"]), global);
        assert_eq!(run(&["--local", "false", cmd]), global);
        assert_eq!(run(&["-g", "false", cmd]), local);
        assert_eq!(run(&["-g", cmd, "--local"]), local);
        assert_eq!(run(&["--ws", "false", cmd]), local);
        assert_eq!(run(&[cmd, "-g=false"]), local);
    }
}
