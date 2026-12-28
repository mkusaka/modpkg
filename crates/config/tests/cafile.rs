//! @npmcli/config test/index.js and test/definitions/definitions.js.
//! Only synthetic data is used. No certificates are installed or trusted.
use modpkg_config::{Config, Source};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

fn load(root: &Path, settings: &str, ca: Option<&str>) -> Config {
    let home = root.join("user");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(".npmrc"), settings).unwrap();
    let mut env = BTreeMap::from([
        ("HOME".into(), home.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    if let Some(ca) = ca {
        env.insert("npm_config_ca".into(), ca.into());
    }
    Config::load_from(root, &env, &BTreeMap::new(), None).unwrap()
}

#[test]
fn certificate_bundle() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("user").join(".npmrc");
    let first = "-----BEGIN CERTIFICATE-----\nXXXX\nXXXX\n-----END CERTIFICATE-----";
    let second = "-----BEGIN CERTIFICATE-----\nYYYY\nYYYY\n-----END CERTIFICATE-----";
    let cfg = load(
        root,
        "cafile=~/certs.pem\n//registry.example/:_authToken=synthetic\n",
        None,
    );
    fs::write(
        root.join("user").join("certs.pem"),
        format!("\n{first}\n\n{second}\n").replace('\n', "\r\n"),
    )
    .unwrap();
    assert_eq!(cfg.get("ca"), None);
    let flat = cfg.flat_with_ca_at(0).unwrap();
    assert_eq!(flat["ca"], json!([first, second]));
    assert!(!flat.contains_key("cafile"));
    assert_eq!(cfg.flat_with_ca_at(0).unwrap(), flat);
    assert_eq!(cfg.get("ca"), None);
    cfg.save(Source::User, &BTreeMap::new()).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "cafile=~/certs.pem\n//registry.example/:_authToken=synthetic\n"
    );
    let deletions = BTreeMap::from([
        ("cafile".into(), String::new()),
        ("//registry.example/:_authToken".into(), String::new()),
    ]);
    for _ in 0..2 {
        cfg.save(Source::User, &deletions).unwrap();
        assert_eq!(
            fs::read(&file).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }
}

#[test]
fn explicit_ca_wins() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let ca = "\n-----BEGIN CERTIFICATE-----\nfake\n-----END CERTIFICATE-----\n";
    let cfg = load(root, "cafile=~/certs.pem\n", Some(ca));
    fs::create_dir(root.join("user").join("certs.pem")).unwrap();
    assert_eq!(cfg.get_all("ca"), [ca.trim()]);
    assert_eq!(cfg.flat_with_ca_at(0).unwrap()["ca"], json!([ca.trim()]));
    cfg.save(Source::User, &BTreeMap::new()).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("user").join(".npmrc")).unwrap(),
        "cafile=~/certs.pem\n"
    );
}

#[test]
fn missing_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for settings in ["", "cafile=\n", "cafile=~/missing.pem\n"] {
        let cfg = load(root, settings, None);
        assert_eq!(cfg.get("ca"), None);
        assert!(cfg.flat_with_ca_at(0).unwrap()["ca"].is_null());
        cfg.save(Source::User, &BTreeMap::new()).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("user").join(".npmrc")).unwrap(),
            settings
        );
    }
}

#[test]
fn read_failure() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = load(temp.path(), "cafile=~/WEIRD-ERROR\n", None);
    let file = temp.path().join("user").join("WEIRD-ERROR");
    fs::create_dir(&file).unwrap();
    let expected = fs::read_to_string(&file).unwrap_err();
    let error = cfg.flat_with_ca_at(0).unwrap_err();
    assert_eq!(error.kind(), expected.kind());
    assert_eq!(error.raw_os_error(), expected.raw_os_error());
}

#[test]
fn untrusted_cafile_is_never_followed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "cafile=~/certs.pem").unwrap();
    fs::write(root.join("certs.pem"), "synthetic private data").unwrap();
    let cfg = load(root, "", None);
    assert_eq!(cfg.source("cafile"), Some(Source::Project));
    assert_eq!(
        cfg.flat_with_ca_at(0).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
}

#[test]
fn missing_user_supplied_bundle_cannot_fall_back_to_project_ca() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join(".npmrc"), "ca=synthetic").unwrap();
    let cfg = Config::load_from(
        root,
        &BTreeMap::from([
            ("HOME".into(), root.join("home").display().to_string()),
            ("PREFIX".into(), root.display().to_string()),
        ]),
        &BTreeMap::from([("cafile".into(), "missing".into())]),
        None,
    )
    .unwrap();
    assert_eq!(
        cfg.flat_with_ca_at(0).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
}

// npm/cli workspaces/config/test/definitions/definitions.js:765.
// Compare the CA options independently of unrelated configuration defaults.
#[test]
fn cafile_flattening() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let ca_options = |settings| {
        let mut flat = load(root, settings, None).flat_with_ca_at(0).unwrap();
        flat.retain(|key, value| matches!(key.as_str(), "ca" | "cafile") && !value.is_null());
        serde_json::Value::Object(flat)
    };
    assert_eq!(ca_options(""), json!({}));
    let setting = "cafile=~/bundle.pem\n";
    assert_eq!(ca_options(setting), json!({}));
    let first = "-----BEGIN CERTIFICATE-----\nXXXX\nXXXX\n-----END CERTIFICATE-----";
    let second = "-----BEGIN CERTIFICATE-----\nYYYY\nYYYY\n-----END CERTIFICATE-----";
    fs::write(
        root.join("user").join("bundle.pem"),
        format!("{first}\n{}\n", second.replace("YYYY\n", "YYYY\r\n")),
    )
    .unwrap();
    assert_eq!(ca_options(setting), json!({"ca": [first, second]}));
}
