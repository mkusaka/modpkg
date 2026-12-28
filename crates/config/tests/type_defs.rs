//! Port of @npmcli/config test/type-defs.js.
use modpkg_config::type_defs::{validate_path, validate_semver};
use serde_json::json;

#[test]
fn semver_and_path() {
    let mut data = json!({"semver":"foobar","somePath":true});
    assert!(!validate_semver(&mut data["semver"]));
    assert_eq!(data["semver"], "foobar");
    data["semver"] = json!("v1.2.3");
    assert!(validate_semver(&mut data["semver"]));
    assert_eq!(data["semver"], "1.2.3");

    let cwd = std::env::current_dir().unwrap();
    let home = cwd.join("home");
    for value in [json!(true), json!(false), json!(null), json!(1234)] {
        data["somePath"] = value.clone();
        assert!(!validate_path(&mut data["somePath"], &home, &cwd));
        assert_eq!(data["somePath"], value);
    }
    data["somePath"] = json!("false");
    assert!(validate_path(&mut data["somePath"], &home, &cwd));
    assert_eq!(data["somePath"], json!(cwd.join("false")));
}

#[test]
fn exposes_type_definitions() {
    let defs = modpkg_config::Config::TYPE_DEFS;
    assert!(std::ptr::eq(defs, &modpkg_config::type_defs::TYPE_DEFS));
    let mut version = json!("v1.2.3");
    assert!((defs.semver)(&mut version));
    assert_eq!(version, "1.2.3");
}
