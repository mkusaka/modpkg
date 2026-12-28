//! Synthetic @npmcli/config test/index.js:842 fixtures. No network requests.
use modpkg_config::{Config, Origin, RegistryCredentials, Source};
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

fn empty(settings: &RegistryCredentials) -> bool {
    settings.token.is_none()
        && settings.username.is_none()
        && settings.password.is_none()
        && settings.certfile.is_none()
        && settings.keyfile.is_none()
        && settings.email.is_none()
}

#[test]
fn scoped_user_settings_round_trip() {
    let token = "_authToken=0bad1de4";
    let auth = "_auth=aGVsbG86d29ybGQ=";
    let pair = "username=hello\n_password=d29ybGQ=\nemail=i@izs.me";
    let tls = "certfile=/path/to/cert\nkeyfile=/path/to/key";
    for (case, account, client) in [
        ("nerfed_authToken", token, false),
        ("nerfed_userpass", pair, false),
        ("nerfed_auth", auth, false),
        ("nerfed_mtls", "", true),
        ("nerfed_mtlsAuthToken", token, true),
        ("nerfed_mtlsUserPass", pair, true),
    ] {
        let ini = account
            .lines()
            .chain(tls.lines().filter(|_| client))
            .map(|line| format!("//registry.example/:{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (dir, mut config) = load(Some(&ini));
        config.validate_auth().unwrap();
        let check = |d: &RegistryCredentials, initial: bool| {
            let basic = account == pair || account == auth;
            assert!(d.username.as_deref() == basic.then_some("hello"), "{case}");
            assert!(d.password.as_deref() == basic.then_some("world"), "{case}");
            assert!(d.token.as_deref() == (account == token).then_some("0bad1de4"));
            assert!(d.certfile.as_deref() == client.then_some("/path/to/cert"));
            assert!(d.keyfile.as_deref() == client.then_some("/path/to/key"));
            assert!(d.email.as_deref() == (initial && account == pair).then_some("i@izs.me"));
        };
        let d = config.user_credentials(DEFAULT).unwrap();
        let o = config.user_credentials(OTHER).unwrap();
        check(&d, true);
        assert!(empty(&o));
        for registry in [DEFAULT, OTHER] {
            config.clear_user_credentials(registry).unwrap();
            assert!(empty(&config.user_credentials(registry).unwrap()));
        }
        config.set_user_credentials(DEFAULT, &d).unwrap();
        assert!(config.set_user_credentials(OTHER, &o).is_err());
        check(&config.user_credentials(DEFAULT).unwrap(), false);
        assert!(empty(&config.user_credentials(OTHER).unwrap()));
        assert!(fs::read_to_string(dir.path().join("home/.npmrc")).unwrap() == ini);
    }
}

#[test]
fn no_registry_settings() {
    for ini in [None, Some("")] {
        let (dir, mut config) = load(ini);
        if ini.is_none() {
            let scope = "https://x.example/";
            let mut proposal = RegistryCredentials {
                username: Some("foo".into()),
                email: Some("foo@example.invalid".into()),
                ..Default::default()
            };
            let err = config.set_user_credentials(scope, &proposal).unwrap_err();
            assert_eq!(err.to_string(), "must include password");
            proposal.username = None;
            proposal.password = Some("bar".into());
            let err = config.set_user_credentials(scope, &proposal).unwrap_err();
            assert_eq!(err.to_string(), "must include username");
            proposal.username = Some("foo".into());
            config.set_user_credentials(scope, &proposal).unwrap();
            assert!(config.user_credentials(scope).unwrap().username.is_some());
        }
        config.validate_auth().unwrap();
        for registry in [DEFAULT, OTHER] {
            let settings = config.user_credentials(registry).unwrap();
            assert!(empty(&settings));
            config.clear_user_credentials(registry).unwrap();
            assert!(empty(&config.user_credentials(registry).unwrap()));
            assert!(config.set_user_credentials(registry, &settings).is_err());
        }
        assert_eq!(dir.path().join("home/.npmrc").exists(), ini.is_some());
    }
}

// workspaces/config/test/index.js:842, def_authEnv. The loader receives
// an isolated environment with no PATH. No process values are consulted.
#[test]
fn unresolved_user_auth_preview() {
    let ini = "_auth = ${PATH}";
    let (dir, config) = load(Some(ini));
    let err = config.validate_auth().unwrap_err();
    assert!(err.to_string().starts_with("ERR_INVALID_AUTH:"));
    let session = config.session();
    // A successful preview validates every remaining unscoped key.
    let mut repaired = config.preview_unresolved_auth(DEFAULT).unwrap();
    assert!(repaired.literal(DEFAULT).as_deref() == Some("${PATH}"));
    let user = repaired.credentials(DEFAULT).unwrap();
    assert!(user.username.as_deref() == Some("<\u{4}\u{fffd}"));
    assert!(user.password.as_deref() == Some(""));
    assert!(user.token.is_none() && user.email.is_none());
    assert!(user.certfile.is_none() && user.keyfile.is_none());
    let other = repaired.credentials(OTHER).unwrap();
    assert!(repaired.literal(OTHER).is_none());
    assert!(empty(&other));
    for registry in [DEFAULT, OTHER] {
        repaired.clear(registry).unwrap();
        assert!(repaired.literal(registry).is_none());
        assert!(empty(&repaired.credentials(registry).unwrap()));
    }
    assert!(repaired.set(DEFAULT, &user).is_err());
    assert!(repaired.set(OTHER, &other).is_err());
    assert!(config.repair_auth(DEFAULT).is_err());
    assert!(session.ptr_eq(&config.session()));
    assert!(config.get("_auth") == Some("${PATH}"));
    assert!(config.get("//registry.example/:_auth").is_none());
    assert!(fs::read_to_string(dir.path().join("home/.npmrc")).unwrap() == ini);
}

#[test]
fn preview_only_accepts_unresolved_user_variables() {
    for ini in [
        "_auth = ${HOME}",
        "_auth = ${PREFIX}",
        "_auth = text${MISSING}",
        "_auth = ${MISSING}\nusername = example",
        "_auth = ${MISSING}\n//registry.example/:_authToken = synthetic",
        "_auth = ${MISSING}\n_auth = text",
    ] {
        let (_dir, config) = load(Some(ini));
        assert!(config.preview_unresolved_auth(DEFAULT).is_err());
    }
    let (_dir, config) = load(Some("_auth = ${FIXTURE_MISSING}"));
    assert!(config.preview_unresolved_auth(OTHER).is_err());
    let insecure = "http://registry.example/";
    assert!(config.preview_unresolved_auth(insecure).is_err());
    let mut repaired = config.preview_unresolved_auth(DEFAULT).unwrap();
    repaired.clear(OTHER).unwrap();
    assert!(repaired.literal(DEFAULT).as_deref() == Some("${FIXTURE_MISSING}"));
}
