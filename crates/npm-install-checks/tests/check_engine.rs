// npm-install-checks v9.0.0 test/check-engine.js.
use modpkg_npm_install_checks::{check_engine, engine_compatible};
use serde_json::json;

#[test]
fn check_engine_cases() {
    check_engine(&json!({}), Some("1.3.2"), Some("0.2.1"), false).unwrap();
    check_engine(&json!({"engines":{}}), Some("1.1.2"), Some("0.2.1"), false).unwrap();
    for (req, npm, node) in [
        (json!({"node":"0.10.24"}), "1.1.2", "0.10.18"),
        (json!({"npm":"^1.4.6"}), "1.3.2", "0.2.1"),
    ] {
        let error =
            check_engine(&json!({"engines":req}), Some(npm), Some(node), false).unwrap_err();
        assert_eq!(error.code, "EBADENGINE");
        assert_eq!(*error.required, req);
    }
    check_engine(
        &json!({"engines":{"node":"0.1.0"}}),
        Some("1.3.2"),
        Some("0.2.1"),
        true,
    )
    .unwrap();
    assert_eq!(
        check_engine(
            &json!({"engines":{"npm":"^1.4.6"}}),
            Some("1.3.2"),
            Some("0.2.1"),
            true
        )
        .unwrap_err()
        .code,
        "EBADENGINE"
    );
    let pkg = json!({"engines":{"npm":">=1.2.3","node":">=0.8"}});
    for (npm, node) in [
        (Some("69.420.0-yolo"), Some("69.420.0-yolo")),
        (Some("1.2.3"), Some("69.420.0-yolo")),
        (Some("1.2.3"), None),
        (None, Some("1.2.3")),
        (Some("1.2.3"), Some("")),
        (Some(""), Some("1.2.3")),
    ] {
        check_engine(&pkg, npm, node, false).unwrap();
    }
}

// npm/npm-install-checks 510a6fff test/check-engine.js "node prerelease"
// and "npm prerelease", with disjunctions and invalid trailing groups.
#[test]
fn engine_ranges_validate_every_group_and_include_prereleases() {
    let node = Some("1.2.3-beta.0");
    let npm = Some("2.0.0-rc.1");
    for (range, node_ok, npm_ok) in [
        ("1.x || 2.x", true, true),
        ("1.x || bad", false, false),
        ("1.x || >=3", true, false),
        (">1.2.3 <2.0.0 || 2.x", false, true),
    ] {
        let pkg = json!({"engines":{"node":range,"npm":range}});
        assert_eq!(check_engine(&pkg, None, node, false).is_ok(), node_ok);
        assert_eq!(check_engine(&pkg, npm, None, false).is_ok(), npm_ok);
        assert_eq!(engine_compatible(&pkg, npm, node, false), node_ok && npm_ok);
        assert_eq!(engine_compatible(&pkg, npm, node, true), npm_ok);
    }
}

#[test]
fn non_string_engine_requirements_follow_javascript_truthiness() {
    let version = Some("1.2.3");
    for value in [json!(false), json!(0), json!(""), json!(null)] {
        let pkg = json!({"engines":{"node":value,"npm":value}});
        check_engine(&pkg, version, version, false).unwrap();
    }
    for value in [json!([]), json!({}), json!(true), json!(1)] {
        let pkg = json!({"engines":{"node":value}});
        let err = check_engine(&pkg, version, version, false).unwrap_err();
        assert_eq!(err.code, "EBADENGINE");
        assert_eq!(*err.required, pkg["engines"]);
        check_engine(&pkg, version, version, true).unwrap();
        let pkg = json!({"engines":{"npm":value}});
        let err = check_engine(&pkg, version, version, true).unwrap_err();
        assert_eq!(err.code, "EBADENGINE");
    }
}
