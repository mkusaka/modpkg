//! Programmatic npm/cli test/lib/npm.js lifecycle with isolated project data.
use modpkg_cli::npm::{Npm, USAGE};
use modpkg_config::ConfigLoader;
use std::{collections::BTreeMap, fs, path::Path, process::Command, time::Instant};

fn session(root: &Path) -> Npm {
    let mut loader = ConfigLoader::from_process().unwrap();
    loader.cwd = root.join("project");
    fs::create_dir_all(loader.cwd.join("node_modules")).unwrap();
    loader.env = BTreeMap::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.join("global").display().to_string()),
        (
            "npm_config_cache".into(),
            root.join("cache").display().to_string(),
        ),
    ]);
    Npm::new(loader)
}

#[test]
fn not_yet_loaded() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut npm = session(tmp.path());
    assert!(npm.started >= start);
    assert!(npm.command.is_none());
    assert!(!npm.loaded());
    assert!(!npm.config.loaded());
    assert!(!npm.version.is_empty());
    assert!(npm.config.set("foo", "bar").is_err());
    assert!(npm.config.get("foo").is_err());
    assert!(npm.config.config().is_err());
    assert!(!tmp.path().join("cache").exists());
}

#[test]
fn basic_loading() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut npm = session(root);
    let mut logs = Vec::new();
    let opts = BTreeMap::from([("timing".into(), "true".into())]);
    npm.load(&opts, |level, message| {
        logs.push((level.to_owned(), message.to_owned()));
    })
    .unwrap();
    assert!(npm.loaded());
    assert!(npm.config.loaded());
    assert!(!npm.force().unwrap());
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].0, "timing");
    let elapsed = logs[0].1.strip_prefix("npm:load Completed in ").unwrap();
    assert!(elapsed.strip_suffix("ms").unwrap().parse::<u64>().is_ok());
    assert_eq!(npm.cache().unwrap(), root.join("cache"));
    let flat = npm.flat_options(0).unwrap();
    assert_eq!(
        flat["cache"],
        serde_json::json!(root.join("cache").join("_cacache"))
    );
    assert_eq!(Npm::LOCKFILE_VERSION, 2);
    let help = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&npm.config.cwd)
        .args(["help", "--viewer=man"])
        .output()
        .unwrap();
    assert!(help.status.success(), "{help:?}");
    assert!(String::from_utf8_lossy(&help.stdout).contains(USAGE));

    npm.config.platform = "posix";
    let local = npm.paths().unwrap();
    assert_eq!(local.prefix, root.join("project"));
    assert_eq!(local.dir, root.join("project/node_modules"));
    assert_eq!(local.bin, local.dir.join(".bin"));

    npm.config.set("global", "true").unwrap();
    let global = npm.paths().unwrap();
    assert_eq!(global.prefix, root.join("global"));
    assert_eq!(global.bin, global.prefix.join("bin"));
    assert_eq!(global.dir, global.prefix.join("lib/node_modules"));
    assert_ne!(global.prefix, local.prefix);
    assert_ne!(global.dir, local.dir);
    assert_ne!(global.bin, local.bin);

    npm.config.platform = "win32";
    let windows = npm.paths().unwrap();
    assert_eq!(windows.bin, global.prefix);
    assert_eq!(windows.dir, global.prefix.join("node_modules"));
    assert_ne!(windows.bin, local.bin);
    assert_ne!(windows.dir, local.dir);
}

#[test]
fn inspection_is_not_a_command_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let mut npm = session(tmp.path());
    npm.config
        .inspect(&BTreeMap::new(), None, |_| {
            Err(std::io::ErrorKind::NotFound.into())
        })
        .unwrap();
    assert!(npm.config.config().is_err());
    assert!(npm.exec("run", None, |_, _| ()).is_err());
    assert!(npm.command.is_none());
}

#[test]
fn default_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let mut npm = session(tmp.path());
    let root = npm.config.cwd.clone();
    fs::write(
        root.join("package.json"),
        r#"{"name":"example","scripts":{"test":"node test.cjs"}}"#,
    )
    .unwrap();
    fs::write(root.join("test.cjs"), "console.log('ran test script')").unwrap();
    npm.load(&BTreeMap::new(), |_, _| {}).unwrap();
    npm.argv = vec!["test".into()];
    let output = npm
        .exec("run", None, |command, args| {
            assert_eq!(args, ["test"]);
            Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(&root)
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .env("npm_config_offline", "true")
                .arg(command)
                .args(args)
                .output()
                .unwrap()
        })
        .unwrap();
    assert_eq!(npm.command.as_deref(), Some("run"));
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("ran test script"));
}

// npm/cli test/lib/npm.js:354. Timing visibility is independent of the
// regular diagnostics threshold, except that silent suppresses both.
#[test]
fn timing_display() {
    for (level, timing, display, timed) in [
        ("silly", false, true, false),
        ("silly", true, true, true),
        ("silent", true, false, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut npm = session(tmp.path());
        let mut config = BTreeMap::from([("loglevel".into(), level.into())]);
        if timing {
            config.insert("timing".into(), "true".into());
        }
        let mut messages = Vec::new();
        npm.load(&config, |level, text| {
            messages.push((level.to_owned(), text.to_owned()));
        })
        .unwrap();
        assert_eq!(!messages.is_empty(), display);
        assert_eq!(messages.iter().any(|(key, _)| key == "timing"), timed);
    }
}
