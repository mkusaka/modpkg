//! npm/cli workspaces/config/test/index.js checkUnknown and repair carve-outs.
//! Every value is synthetic. The migration under test is in-memory only.
use modpkg_config::{Config, Source};
use std::{collections::BTreeMap, fs};
const REGISTRY: &str = "https://registry.npmjs.org/";
fn fixture(user: &str, project: &str) -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let home = root.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join(".npmrc"), user).unwrap();
    fs::write(root.join(".npmrc"), project).unwrap();
    let env = BTreeMap::from([
        ("HOME".into(), home.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    let config = Config::load_from(root, &env, &BTreeMap::new(), None).unwrap();
    (dir, config)
}
#[test]
fn invalid_auth() {
    let text = "_authtoken=synthetic-fixture";
    let (dir, cfg) = fixture(text, "");
    let err = cfg.validate_auth().unwrap_err().to_string();
    assert!(err.contains("ERR_INVALID_AUTH"));
    assert!(!err.contains("synthetic-fixture"));
    let fixed = cfg.repair_auth(REGISTRY).unwrap();
    fixed.validate_auth().unwrap();
    assert_eq!(fixed.get("_authtoken"), None);
    assert_eq!(fixed.get("//registry.npmjs.org/:_authToken"), None);
    assert_eq!(
        fs::read_to_string(dir.path().join("home/.npmrc")).unwrap(),
        text
    );
    assert!(cfg.validate_auth().is_err());
}
#[test]
fn move_email() {
    let (_dir, cfg) = fixture("email=me@example.invalid", "");
    assert!(cfg.validate_auth().is_err());
    let fixed = cfg.repair_auth(REGISTRY).unwrap();
    assert_eq!(fixed.get("email"), None);
    assert_eq!(
        fixed.get("//registry.npmjs.org/:email"),
        Some("me@example.invalid")
    );
    assert_eq!(
        fixed.source("//registry.npmjs.org/:email"),
        Some(Source::User)
    );
    fixed.validate_auth().unwrap();
}
#[test]
fn preserve_scoped_email() {
    let key = "//registry.npmjs.org/:email";
    let (dir, cfg) = fixture("//registry.npmjs.org/:email=me@example.invalid\n", "");
    let fixed = cfg.repair_auth(REGISTRY).unwrap();
    fixed.validate_auth().unwrap();
    fixed.save(Source::User, &BTreeMap::new()).unwrap();
    assert_eq!(fixed.get(key), Some("me@example.invalid"));
    assert_eq!(
        fs::read_to_string(dir.path().join("home/.npmrc")).unwrap(),
        "//registry.npmjs.org/:email=me@example.invalid\n"
    );
}
#[test]
fn move_pair() {
    let (_dir, cfg) = fixture("certfile=/path/to/cert\nkeyfile=/path/to/key", "");
    assert!(
        cfg.validate_auth()
            .unwrap_err()
            .to_string()
            .contains("ERR_INVALID_AUTH")
    );
    let fixed = cfg.repair_auth(REGISTRY).unwrap();
    for (key, path) in [("certfile", "/path/to/cert"), ("keyfile", "/path/to/key")] {
        assert_eq!(fixed.get(key), None);
        assert_eq!(
            fixed.get(&format!("//registry.npmjs.org/:{key}")),
            Some(path)
        );
    }
    fixed.validate_auth().unwrap();
}
#[test]
fn drop_orphan() {
    for key in ["certfile", "keyfile", "username", "_password"] {
        let (_dir, cfg) = fixture(&format!("{key}=fixture"), "");
        let fixed = cfg.repair_auth(REGISTRY).unwrap();
        assert_eq!(fixed.get(key), None);
        assert_eq!(fixed.get(&format!("//registry.npmjs.org/:{key}")), None);
    }
}
#[test]
fn scoped_destination_wins() {
    let (_dir, cfg) = fixture(
        "email=old@example.invalid\n//registry.npmjs.org/:email=new@example.invalid",
        "",
    );
    let fixed = cfg.repair_auth(REGISTRY).unwrap();
    assert_eq!(fixed.get("email"), None);
    assert_eq!(
        fixed.get("//registry.npmjs.org/:email"),
        Some("new@example.invalid")
    );
}
#[test]
fn reject_registry_changes_and_untrusted_scopes() {
    let (_dir, cfg) = fixture(
        "email=test@example.invalid",
        "registry=https://example.invalid/",
    );
    assert!(cfg.repair_auth(REGISTRY).is_err());
    assert!(cfg.repair_auth("https://example.invalid/").is_err());
    let (_dir, cfg) = fixture("", "email=untrusted@example.invalid");
    assert!(cfg.repair_auth(REGISTRY).is_err());
    let (_dir, cfg) = fixture(
        "registry=https://example.invalid/private/\nemail=test@example.invalid",
        "",
    );
    assert!(cfg.repair_auth("https://example.invalid/").is_err());
    let fixed = cfg.repair_auth("https://example.invalid/private/").unwrap();
    assert_eq!(
        fixed.get("//example.invalid/private/:email"),
        Some("test@example.invalid")
    );
}

#[test]
fn repaired_session_and_interpolation() {
    let (_dir, cfg) = fixture("_authToken=synthetic-fixture", "");
    let fixed = cfg.repair_auth(REGISTRY).unwrap();
    assert!(!fixed.session().ptr_eq(&cfg.session()));
    assert_eq!(
        fixed.get("//registry.npmjs.org/:_authToken"),
        Some("synthetic-fixture")
    );
    let (_dir, cfg) = fixture("_authToken=${PRIVATE_FIXTURE}", "");
    assert!(cfg.repair_auth(REGISTRY).is_err());
}

// npm/cli workspaces/config/test/index.js:1169 supplies only a registry
// definition. Even _auth is unknown with that restricted definition set.
#[test]
fn legacy_auth_matrix() {
    use modpkg_config::Origin;
    for ini in [
        "_auth=YWRtaW46YWRtaW4=",
        "_auth=YWRtaW46YWRtaW4=\nemail=i@izs.me",
        "_authToken=deadbeefblahblah",
        "_authToken=deadbeefblahblah\nemail=i@izs.me",
        "username=admin\n_password=YWRtaW4=",
        "username=admin\n_password=YWRtaW4=\nemail=i@izs.me",
        "username=admin",
        "_password=YWRtaW4=",
        "_authtoken=deadbeefblahblah",
        "-authtoken=deadbeefblahblah",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let file = path.join(".npmrc");
        fs::write(&file, ini).unwrap();
        fs::write(path.join("package.json"), "{}").unwrap();
        let cli = BTreeMap::from([
            ("prefix".into(), path.display().to_string()),
            ("userconfig".into(), file.display().to_string()),
            (
                "globalconfig".into(),
                path.join("etc/npmrc").display().to_string(),
            ),
        ]);
        let cfg = Config::load_from(path, &BTreeMap::new(), &cli, None).unwrap();
        let report = cfg.diagnostics_with(|key| key == "registry");
        let user = Origin::Config(Source::User);
        let first = ini.split_once('=').unwrap().0;
        assert!(report.unknown(Some(user)).any(|u| u.key == first));
        let reason = cfg.validate_auth().unwrap_err().to_string();
        assert!(reason.starts_with("ERR_INVALID_AUTH"));
        for line in ini.lines() {
            assert!(!reason.contains(line.split_once('=').unwrap().1));
        }
        assert!(fs::read_to_string(&file).unwrap() == ini);
    }
}
