//! Synthetic @npmcli/config test/index.js:842 fixtures. No network requests.
use modpkg_config::{Config, Origin, Source};
use std::{collections::BTreeMap, fs};

const DEFAULT: &str = "https://registry.example/";
const OTHER: &str = "https://other.registry/";

fn load(ini: Option<&str>) -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    if let Some(text) = ini {
        fs::write(home.join(".npmrc"), text).unwrap();
    }
    let env = BTreeMap::from([
        ("HOME".into(), home.display().to_string()),
        ("PREFIX".into(), dir.path().display().to_string()),
    ]);
    let cli = BTreeMap::from([("registry".into(), DEFAULT.into())]);
    let cfg = Config::load_from(dir.path(), &env, &cli, None).unwrap();
    (dir, cfg)
}

#[test]
fn legacy_user_keys_are_collected() {
    for (case, ini) in [
        (
            "def_userpass",
            "username=hello\n_password=d29ybGQ=\nemail=i@izs.me\n//registry.example/:always-auth=true",
        ),
        (
            "def_userNoPass",
            "username=hello\nemail=i@izs.me\n//registry.example/:always-auth=true",
        ),
        (
            "def_passNoUser",
            "_password=d29ybGQ=\nemail=i@izs.me\n//registry.example/:always-auth=true",
        ),
        ("def_auth", "_auth=aGVsbG86d29ybGQ=\nalways-auth=true"),
        ("none_authToken", "_authToken=0bad1de4"),
        ("none_lcAuthToken", "_authtoken=0bad1de4"),
    ] {
        let (_dir, config) = load(Some(ini));
        let report = config.diagnostics();
        let user = Origin::Config(Source::User);
        assert!(report.unknown(Some(user)).next().is_some(), "{case}");
    }
}

#[test]
fn clear_user_scope_in_memory() {
    let token = "//registry.example/:_authToken=0bad1de4";
    let auth = "//registry.example/:_auth=aGVsbG86d29ybGQ=";
    let pair = "//registry.example/:username=hello\n//registry.example/:_password=d29ybGQ=\n\
                //registry.example/:email=i@izs.me";
    let tls =
        "//registry.example/:certfile=/path/to/cert\n//registry.example/:keyfile=/path/to/key";
    for (case, fields) in [
        ("nerfed_authToken", vec![token]),
        ("nerfed_userpass", vec![pair]),
        ("nerfed_auth", vec![auth]),
        ("nerfed_mtls", vec![tls]),
        ("nerfed_mtlsAuthToken", vec![token, tls]),
        ("nerfed_mtlsUserPass", vec![pair, tls]),
    ] {
        let ini = fields.join("\n");
        let (dir, mut config) = load(Some(&ini));
        config.validate_auth().unwrap();
        let before = config.session();
        config.clear_user_credentials(OTHER).unwrap();
        assert!(before.ptr_eq(&config.session()), "{case}");
        for line in ini.lines() {
            let (key, value) = line.split_once('=').unwrap();
            assert!(config.get(key) == Some(value), "{case}");
            let other = key.replace("registry.example", "other.registry");
            assert!(config.get(&other).is_none(), "{case}");
        }
        if fields.contains(&pair) {
            let basic = config.basic_credentials(DEFAULT).unwrap().unwrap();
            assert!(basic.username == "hello" && basic.password == "world");
            assert!(basic.auth() == "aGVsbG86d29ybGQ=");
            assert!(basic.email.as_deref() == Some("i@izs.me"));
        }
        config.clear_user_credentials(DEFAULT).unwrap();
        assert!(!before.ptr_eq(&config.session()), "{case}");
        for line in ini.lines() {
            let key = line.split_once('=').unwrap().0;
            assert!(config.get(key).is_none(), "{case}");
        }
        assert!(fs::read_to_string(dir.path().join("home/.npmrc")).unwrap() == ini);
    }
}

#[test]
fn clear_default_and_empty_configs() {
    for ini in [Some(""), None] {
        let (_dir, mut config) = load(ini);
        let session = config.session();
        for registry in [DEFAULT, OTHER] {
            config.clear_user_credentials(registry).unwrap();
            assert!(config.basic_credentials(registry).unwrap().is_none());
        }
        assert!(session.ptr_eq(&config.session()));
    }

    // Native repair deliberately refuses placeholder migration. Removing
    // these settings from a session must not resolve or persist their values.
    let (_dir, mut config) = load(Some("_auth=${PATH}\n//other.registry/:_authToken=other"));
    assert!(config.validate_auth().is_err());
    assert!(config.repair_auth(DEFAULT).is_err());
    assert!(
        config
            .clear_user_credentials("http://registry.example/")
            .is_err()
    );
    assert!(config.get("_auth").is_some());
    config.clear_user_credentials(DEFAULT).unwrap();
    config.validate_auth().unwrap();
    assert!(config.get("//other.registry/:_authToken") == Some("other"));
    config.clear_user_credentials(OTHER).unwrap();
    assert!(config.get("//other.registry/:_authToken").is_none());
}
