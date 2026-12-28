//! Translated from npm/cli workspaces/config/test/index.js.
use modpkg_config::{Config, Origin, Source};
use std::{collections::BTreeMap, fs, path::Path};

type Options = BTreeMap<String, String>;
fn env(root: &Path) -> Options {
    Options::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.join("global").display().to_string()),
    ])
}
fn load(root: &Path, keys: &[(&str, &str)]) -> Config {
    let cli = keys.iter().map(|&(k, v)| (k.into(), v.into())).collect();
    Config::load_from(root, &env(root), &cli, None).unwrap()
}

#[test]
fn unknown_source_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("home")).unwrap();
    fs::write(
        root.join("home/.npmrc"),
        "bogus-user-key=yes\n//registry.npmjs.org/:email=test@example.invalid\n",
    )
    .unwrap();
    let mut env = env(root);
    env.insert("npm_config_bogus_env_key".into(), "private-fixture".into());
    env.insert(
        "npm_config_@scope:bogus-scoped-env".into(),
        "private-fixture".into(),
    );
    env.insert("npm_config_local_prefix".into(), "ignored".into());
    let config = Config::load_from(root, &env, &Options::new(), None).unwrap();
    let mut diagnostics = config.diagnostics();
    let all = diagnostics.unknown(None).collect::<Vec<_>>();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].key, "bogus-user-key");
    assert_eq!(all[0].origin, Origin::Config(Source::User));
    let entries = diagnostics
        .unknown(Some(Origin::Config(Source::Environment)))
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|e| e.base_key.is_none()));
    assert!(
        entries
            .iter()
            .any(|e| e.base_key.as_deref() == Some("bogus-scoped-env"))
    );
    diagnostics.check_unknown(Origin::PublishConfig, "bogus-pub-key");
    diagnostics.check_unknown(Origin::PublishConfig, "@scope:bogus-scoped-pub");
    assert_eq!(diagnostics.unknown(Some(Origin::PublishConfig)).count(), 2);
    assert_eq!(diagnostics.unknown(None).count(), 1);
    let warnings = diagnostics.take_warnings();
    assert!(warnings.iter().any(|s| s.contains("bogus-pub-key")));
    assert!(warnings.iter().all(|s| !s.contains("private-fixture")));
}

#[test]
fn warnings_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut env = env(root);
    env.insert("npm_config_invalid_flag".into(), "value".into());
    let cfg = Config::load_from(root, &env, &Options::new(), None).unwrap();
    let mut diagnostics = cfg.diagnostics();
    let warnings = diagnostics.take_warnings();
    assert!(warnings.iter().any(|m| m.contains("invalid-flag")));
    diagnostics.check_unknown(Origin::Config(Source::Environment), "invalid-flag");
    diagnostics.remove_warning("invalid-flag");
    assert!(diagnostics.take_warnings().is_empty());
    diagnostics.queue_warning("test-type", "test warning 1");
    diagnostics.queue_warning("test-type2", "test warning 2");
    assert_eq!(
        diagnostics.take_warnings(),
        ["test warning 1", "test warning 2"]
    );
    assert!(diagnostics.take_warnings().is_empty());
}

#[test]
fn unknown_cli_positionals() {
    let dir = tempfile::tempdir().unwrap();
    let config = load(dir.path(), &[]);
    let mut diagnostics = config.diagnostics();
    diagnostics.unknown_flag("something", Some("extra"));
    assert!(
        diagnostics
            .unknown(Some(Origin::Config(Source::Cli)))
            .any(|u| u.key == "something")
    );
    assert_eq!(
        diagnostics.take_warnings(),
        ["\"extra\" is being parsed as a normal command line argument."]
    );
    diagnostics.unknown_flag("unknown-flag1", Some("positional1"));
    diagnostics.unknown_flag("unknown-flag2", Some("positional2"));
    assert_eq!(
        diagnostics.unknown_positionals().collect::<Vec<_>>(),
        ["positional1", "positional2"]
    );
    diagnostics.remove_unknown_positional("positional1");
    assert_eq!(
        diagnostics.unknown_positionals().collect::<Vec<_>>(),
        ["positional2"]
    );
    diagnostics.remove_unknown_positional("positional2");
    assert!(diagnostics.take_warnings().is_empty());
}

#[test]
fn umask_values() {
    let dir = tempfile::tempdir().unwrap();
    for (input, expected) in [
        ("777", "777"),
        ("true", "0"),
        ("0777", "511"),
        ("0o077", "63"),
        ("0078", "0"),
    ] {
        let cfg = load(dir.path(), &[("umask", input)]);
        assert_eq!(cfg.get("umask"), Some(expected));
    }
}

#[test]
fn project_prefix_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "prefix=./lib\ntag=from-project\n").unwrap();
    let config = load(root, &[]);
    assert_eq!(config.get("tag"), Some("from-project"));
    assert_eq!(config.source("prefix"), Some(Source::Default));
    assert!(
        config
            .diagnostics()
            .errors()
            .iter()
            .any(|e| e.contains("prefix cannot be changed from project config"))
    );
}

#[test]
fn prefix_selection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let global = root.join("global");
    assert_eq!(load(root, &[]).prefix(), Some(root));
    assert_eq!(
        load(root, &[("global", "true")]).prefix(),
        Some(global.as_path())
    );
    assert_eq!(
        load(root, &[("location", "global")]).prefix(),
        Some(global.as_path())
    );
    for name in ["pkg", "modules"] {
        let project = root.join(name);
        let child = project.join("x/y/z");
        fs::create_dir_all(&child).unwrap();
        if name == "pkg" {
            fs::write(project.join("package.json"), "{}").unwrap();
        } else {
            fs::create_dir(project.join("node_modules")).unwrap();
        }
        assert_eq!(Config::local_prefix(&child, None).unwrap(), project);
        assert_eq!(Config::local_prefix(&child, Some(root)).unwrap(), root);
    }
    let missing = root.join("does-not-exist/x/y/z");
    assert_eq!(Config::local_prefix(&missing, None).unwrap(), missing);
}

#[test]
fn invalid_config() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = load(dir.path(), &[("maxsockets", "not-a-number")]);
    assert!(!cfg.diagnostics().valid());
    assert!(
        load(dir.path(), &[("maxsockets", "42")])
            .diagnostics()
            .valid()
    );
}

#[test]
fn prefix_from_home_without_duplicate_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rc = root.join(".npmrc");
    let builtin = root.join("builtin");
    fs::write(
        &rc,
        "maxsockets=not-a-number\nregistry=https://registry.example.invalid/\n",
    )
    .unwrap();
    fs::write(&builtin, "registry=https://builtin.example.invalid/").unwrap();
    let mut env = env(root);
    env.insert("npm_config_foo".into(), "from-env".into());
    env.insert(
        "npm_config_globalconfig".into(),
        root.join("missing").display().to_string(),
    );
    let cli = Options::from([("userconfig".into(), rc.display().to_string())]);
    let cfg = Config::load_from(root, &env, &cli, Some(&builtin)).unwrap();
    assert_eq!(cfg.get("foo"), Some("from-env"));
    assert_eq!(cfg.source("foo"), Some(Source::Environment));
    assert_eq!(cfg.path(Source::Builtin), Some(builtin.as_path()));
    assert_eq!(cfg.path(Source::User), Some(rc.as_path()));
    assert!(!cfg.path(Source::Global).unwrap().exists());
    assert_eq!(
        cfg.source_label(Source::Project).unwrap(),
        "(same as \"user\" config, ignored)"
    );
    assert_eq!(cfg.source("registry"), Some(Source::User));
    assert!(cfg.save(Source::Environment, &Options::new()).is_err());
    assert!(!cfg.diagnostics().valid());
}

#[test]
fn globalconfig_override_remains_distinct_from_the_prefix_default() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("other"), "ignore-scripts=true\n").unwrap();
    let cfg = load(root, &[("globalconfig", "other")]);
    assert_eq!(cfg.get("ignore-scripts"), Some("true"));
    let prefix = Path::new(cfg.get("prefix").unwrap());
    let default = prefix.join("etc").join("npmrc");
    assert_eq!(
        cfg.get_all_at(Source::Default, "globalconfig"),
        [default.display().to_string()]
    );
    let mut child = Options::new();
    cfg.set_script_config(&mut child);
    assert_eq!(
        child["npm_config_globalconfig"],
        root.join("other").display().to_string()
    );
}
