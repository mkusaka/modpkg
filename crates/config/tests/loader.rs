//! Ported from @npmcli/config test/index.js.
use modpkg_config::{Config, ConfigLoader, Source};
use std::{collections::BTreeMap, env, fs, io, path::Path};

#[test]
fn defaults_from_process() {
    let loader = ConfigLoader::from_process().unwrap();
    let expected: BTreeMap<_, _> = env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    assert!(loader.env == expected);
    assert_eq!(loader.exec_path, env::current_exe().unwrap());
    assert_eq!(loader.cwd, env::current_dir().unwrap());
    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        env::consts::OS
    };
    assert_eq!(loader.platform, platform);
}

fn isolated(base: &Path) -> ConfigLoader {
    let mut loader = ConfigLoader::from_process().unwrap();
    loader.cwd = base.join("project");
    loader.env = BTreeMap::from([
        ("HOME".into(), base.join("user").display().to_string()),
        ("PREFIX".into(), base.join("global").display().to_string()),
    ]);
    loader
}

#[test]
fn not_loaded_yet() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = isolated(tmp.path());
    let cli = BTreeMap::new();
    assert!(!config.loaded());
    let reading = "call config.load() before reading values";
    assert_eq!(config.get("foo").unwrap_err().to_string(), reading);
    assert_eq!(config.find("foo").unwrap_err().to_string(), reading);
    assert_eq!(
        config.set("foo", "bar").unwrap_err().to_string(),
        "call config.load() before setting values"
    );
    assert_eq!(
        config.delete("foo").unwrap_err().to_string(),
        "call config.load() before deleting values"
    );
    let error = config.save(Source::User, &cli).unwrap_err();
    assert_eq!(error.to_string(), "call config.load() before saving");
    config.load(&cli, None).unwrap();
    assert!(config.loaded());
    assert_eq!(config.find("foo").unwrap(), None);
    config.set("foo", "bar").unwrap();
    assert_eq!(config.find("foo").unwrap(), Some(Source::Cli));
    assert_eq!(config.get("foo").unwrap(), Some("bar"));
    config.delete("foo").unwrap();
    assert_eq!(config.get("foo").unwrap(), None);
    assert_eq!(
        config.load(&cli, None).unwrap_err().to_string(),
        "attempting to load npm config multiple times"
    );
}

#[test]
fn verbose_user_read_error() {
    let tmp = tempfile::tempdir().unwrap();
    let mut loader = isolated(tmp.path());
    let user = tmp.path().join("WEIRD-ERROR");
    let cli = BTreeMap::from([
        ("userconfig".into(), user.display().to_string()),
        ("workspaces".into(), "false".into()),
    ]);
    let logs = loader
        .inspect(&cli, None, |path| {
            if path == user {
                Err(io::Error::other("weird error"))
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        })
        .unwrap();
    assert_eq!(logs.len(), 1);
    let log = &logs[0];
    assert_eq!(log.level, "verbose");
    assert_eq!(log.category, "config");
    assert_eq!(log.message, "error loading user config");
    assert_eq!(log.error.to_string(), "weird error");
    assert_eq!(loader.get("workspaces").unwrap(), Some("false"));
    assert!(loader.save(Source::User, &BTreeMap::new()).is_err());
    assert!(!user.exists());
    fs::write(&user, [0xff]).unwrap();
    let mut strict = isolated(tmp.path());
    let error = strict.load(&cli, None).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(!strict.loaded());
}

// File precedence portions of test/index.js:316 and :581. The upstream
// custom definition and CLI warning assertions are separate concerns.
#[test]
fn with_and_without_builtin_and_project_files() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    for dir in ["npm", "project", "project-no-config", "user", "global/etc"] {
        fs::create_dir_all(base.join(dir)).unwrap();
    }
    let builtin = base.join("npm/npmrc");
    let global = base.join("global/etc/npmrc");
    let home = base.join("user/.npmrc");
    let custom = base.join("user/.npmrc-from-builtin");
    let project = base.join("project/.npmrc");
    fs::write(
        &builtin,
        "builtin-config=true\nfoo=from-builtin\nuserconfig=~/.npmrc-from-builtin",
    )
    .unwrap();
    fs::write(&project, "project-config=true\nfoo=from-project-config").unwrap();
    fs::write(&global, "global-config=true\nfoo=from-global").unwrap();
    fs::write(
        &home,
        "default-user-config-in-home=true\nfoo=from-default-userconfig",
    )
    .unwrap();
    fs::write(
        &custom,
        "user-config-from-builtin=true\nfoo=from-custom-userconfig",
    )
    .unwrap();
    let cli = BTreeMap::from([
        ("version".into(), "true".into()),
        ("audit".into(), "false".into()),
    ]);
    for full in [true, false] {
        let mut input = isolated(base);
        input.env.insert("npm_config_foo".into(), "from-env".into());
        input.env.insert("npm_config_global".into(), String::new());
        if !full {
            input.cwd = base.join("project-no-config");
        }
        let path = full.then_some(builtin.as_path());
        let cfg = Config::load_from(&input.cwd, &input.env, &cli, path).unwrap();
        assert_eq!(cfg.path(Source::Builtin), path);
        let user = if full { &custom } else { &home };
        assert_eq!(cfg.path(Source::User), Some(user.as_path()));
        assert_eq!(cfg.path(Source::Global), Some(global.as_path()));
        assert_eq!(cfg.get("global-config"), Some("true"));
        let home_config = cfg.get("default-user-config-in-home");
        assert_eq!(home_config, (!full).then_some("true"));
        for key in [
            "project-config",
            "builtin-config",
            "user-config-from-builtin",
        ] {
            assert_eq!(cfg.get(key), full.then_some("true"));
        }
        assert!(cfg.get_all_at(Source::Environment, "global").is_empty());
        assert_eq!(cfg.get("foo"), Some("from-env"));
        assert_eq!(cfg.source("foo"), Some(Source::Environment));
        assert_eq!(cfg.get("version"), Some("true"));
        assert_eq!(cfg.get("audit"), Some("false"));
        assert_eq!(cfg.source("audit"), Some(Source::Cli));
    }
}
