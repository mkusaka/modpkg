//! Synthetic fixtures for @npmcli/config test/index.js. No network requests.
use modpkg_config::{BasicCredentials, Config};
use std::{collections::BTreeMap, fs, path::Path};
const REGISTRY: &str = "https://registry.example.invalid/";
fn load(root: &Path) -> Config {
    let env = BTreeMap::from([
        ("PREFIX".into(), root.display().to_string()),
        ("HOME".into(), root.join("home").display().to_string()),
    ]);
    Config::load_from(root, &env, &BTreeMap::new(), None).unwrap()
}
fn sample() -> BasicCredentials {
    BasicCredentials {
        username: "admin".into(),
        password: "admin".into(),
        email: Some("name@example.invalid".into()),
    }
}
fn check(cfg: &Config) {
    let credentials = cfg.basic_credentials(REGISTRY).unwrap().unwrap();
    assert_eq!(credentials.username, "admin");
    assert_eq!(credentials.password, "admin");
    assert_eq!(credentials.email.as_deref(), Some("name@example.invalid"));
    assert_eq!(credentials.auth(), "YWRtaW46YWRtaW4=");
    assert_eq!(cfg.get("_auth"), None);
    assert!(
        cfg.basic_credentials("https://other.example.invalid/")
            .unwrap()
            .is_none()
    );
}
#[test]
fn basic_auth_and_email() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = load(dir.path());
    let old = cfg.session();
    cfg.save_basic_credentials(REGISTRY, &sample()).unwrap();
    assert!(!old.ptr_eq(&cfg.session()));
    check(&cfg);
    check(&load(dir.path()));
}
#[test]
fn scoped_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = load(dir.path());
    cfg.save_basic_credentials(REGISTRY, &sample()).unwrap();
    assert_eq!(
        cfg.get("//registry.example.invalid/:username"),
        Some("admin")
    );
    assert_eq!(
        cfg.get("//registry.example.invalid/:email"),
        Some("name@example.invalid")
    );
    assert_eq!(
        cfg.get("//registry.example.invalid/:_password"),
        Some("YWRtaW4=")
    );
    assert_eq!(cfg.get("_auth"), None);
    check(&load(dir.path()));
}
#[test]
fn replaces_token_in_one_scope_and_preserves_email() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join(".npmrc"),"//registry.example.invalid/:_authToken=test\n//registry.example.invalid/:email=name@example.invalid\n//registry.example.invalid/team/:_authToken=other\n").unwrap();
    let mut cfg = load(dir.path());
    cfg.save_basic_credentials(
        REGISTRY,
        &BasicCredentials {
            email: None,
            ..sample()
        },
    )
    .unwrap();
    let saved = load(dir.path());
    check(&saved);
    assert_eq!(saved.get("//registry.example.invalid/:_authToken"), None);
    assert_eq!(
        saved.get("//registry.example.invalid/team/:_authToken"),
        Some("other")
    );
}
#[test]
fn rejects_untrusted_inputs_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = load(dir.path());
    for registry in [
        "http://host.invalid/",
        "https://host.invalid/path",
        "https://synthetic@host.invalid/",
        "https://host.invalid/?synthetic",
    ] {
        let error = cfg.save_basic_credentials(registry, &sample()).unwrap_err();
        assert!(!error.to_string().contains("synthetic"));
    }
    for name in ["", ":", "bad\nconfig", "${SYNTHETIC}"] {
        assert!(
            cfg.save_basic_credentials(
                REGISTRY,
                &BasicCredentials {
                    username: name.into(),
                    ..sample()
                }
            )
            .is_err()
        );
    }
    assert!(!dir.path().join("home").join(".npmrc").exists());
    assert!(cfg.basic_credentials(REGISTRY).unwrap().is_none());
}
