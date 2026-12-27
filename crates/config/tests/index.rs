//! Configuration precedence and key normalization cases from workspaces/config/test/index.js.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, fs};
use tempfile::tempdir;

#[test]
fn precedence() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let root = dir.join("project");
    fs::create_dir(&root).unwrap();
    fs::create_dir(dir.join("etc")).unwrap();
    fs::write(dir.join("builtin"), "builtin=1\nvalue=builtin").unwrap();
    fs::write(
        dir.join("etc/npmrc"),
        "value=global\nregistry=https://global/\ncache=~/cache\n",
    )
    .unwrap();
    fs::write(dir.join(".npmrc"), "value=user\nregistry=https://user/\n").unwrap();
    fs::write(
        root.join(".npmrc"),
        r#"; a comment
value=project
registry=http://localhost:8080/
@local:registry=http://localhost:9000/
@other:registry=${CUSTOM}
omit[]=dev
omit[]=optional
offline
color="always"
escaped=hash\#value ; comment
"#,
    )
    .unwrap();
    let mut env = BTreeMap::from([
        ("HOME".into(), dir.display().to_string()),
        ("PREFIX".into(), dir.display().to_string()),
        ("CUSTOM".into(), "https://other/".into()),
    ]);
    let load = |env: &BTreeMap<_, _>, cli| {
        Config::load_from(&root, env, &cli, Some(&dir.join("builtin"))).unwrap()
    };
    let c = load(&env, BTreeMap::new());
    assert_eq!(c.source("builtin"), Some(Source::Builtin));
    assert_eq!(c.source("value"), Some(Source::Project));
    assert_eq!(c.get("value"), Some("project"));
    assert_eq!(c.get("color"), Some("always"));
    assert_eq!(c.get("escaped"), Some("hash#value"));
    assert_eq!(c.registry_for("package"), "http://localhost:8080/");
    assert_eq!(c.registry_for("@local/package"), "http://localhost:9000/");
    assert_eq!(c.registry_for("@other/pkg"), "https://other/");
    assert_eq!(c.get_all("omit"), ["dev", "optional"]);
    assert!(c.offline());
    assert_eq!(c.cache(), dir.join("cache/_cacache"));
    env.insert("npm_config_value".into(), "env".into());
    let c = load(&env, BTreeMap::new());
    assert_eq!(c.get("value"), Some("env"));
    let c = load(&env, BTreeMap::from([("value".into(), "cli".into())]));
    assert_eq!(c.get("value"), Some("cli"));
    for (key, value) in [("global", "true"), ("location", "global")] {
        let c = load(&env, BTreeMap::from([(key.into(), value.into())]));
        assert_eq!(c.get("registry"), Some("https://user/"));
        assert!(!c.offline());
    }
    let c = load(
        &env,
        BTreeMap::from([(
            "userconfig".into(),
            root.join(".npmrc").display().to_string(),
        )]),
    );
    assert_eq!(c.source("registry"), Some(Source::User));
}

#[test]
fn normalized_env() {
    let temp = tempdir().unwrap();
    let mut env = BTreeMap::from([
        ("HOME".into(), temp.path().display().to_string()),
        ("PREFIX".into(), temp.path().display().to_string()),
    ]);
    let cases = [
        ("npm_config_bAr", "bar", "bAr env"),
        ("NPM_CONFIG_FOO", "foo", "FOO env"),
        (
            "npm_config_//reg.example/UP_CASE/:username",
            "//reg.example/UP_CASE/:username",
            "ME",
        ),
        (
            "npm_config_//reg.example/UP_CASE/:_password",
            "//reg.example/UP_CASE/:_password",
            "Shhhh!",
        ),
        (
            "NPM_CONFIG_//reg.example/UP_CASE/:_authToken",
            "//reg.example/UP_CASE/:_authToken",
            "sEcReT",
        ),
        ("npm_config_prefer_offline", "prefer-offline", "true"),
    ];
    for (k, _, v) in cases {
        env.insert(k.into(), v.into());
    }
    env.insert("npm_config_registry".into(), String::new());
    let c = Config::load_from(temp.path(), &env, &BTreeMap::new(), None).unwrap();
    for (_, k, v) in cases {
        assert_eq!(c.get(k), Some(v));
    }
    assert_eq!(c.registry_for("x"), "https://registry.npmjs.org/");
    assert!(!format!("{c:?}").contains("sEcReT"));
}

#[test]
fn find_requires_loaded_config() {
    assert_eq!(
        Config::default().find("registry").unwrap_err().to_string(),
        "call config.load() before reading values"
    );
    let tmp = tempdir().unwrap();
    let path = tmp.path().display().to_string();
    let env = BTreeMap::from([("HOME".into(), path.clone()), ("PREFIX".into(), path)]);
    let c = Config::load_from(tmp.path(), &env, &BTreeMap::new(), None).unwrap();
    assert_eq!(c.find("registry").unwrap(), Some(Source::Default));
    assert_eq!(c.find("no config value here").unwrap(), None);
}
