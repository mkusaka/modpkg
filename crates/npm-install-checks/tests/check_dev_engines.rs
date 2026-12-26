// Translations from test/check-dev-engines.js.
use modpkg_npm_install_checks::check_dev_engines;
use serde_json::json;

#[test]
fn empty_requirements() {
    for wanted in [json!({"runtime":[]}), json!({})] {
        assert_eq!(
            check_dev_engines(
                &wanted,
                &json!({"os":{"name":"darwin"}}),
                Default::default()
            )
            .unwrap(),
            vec![]
        );
    }
}

#[test]
fn unrecognized_property() {
    assert_eq!(
        check_dev_engines(
            &json!({"unrecognized":{"name":"alpha","version":"1"}}),
            &json!({"os":{"name":"alpha"}}),
            Default::default()
        )
        .unwrap_err(),
        "Invalid property \"devEngines.unrecognized\""
    );
}

#[test]
fn invalid_name() {
    let wanted = json!({"name":"alpha","onFail":"download"});
    let current = json!({"name":"beta"});
    let issues = check_dev_engines(
        &json!({"os":wanted}),
        &json!({"os":current}),
        Default::default(),
    )
    .unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].to_string(), "Invalid devEngines.os");
    assert_eq!(issues[0].engine, "os");
    assert!(issues[0].is_error);
    assert!(!issues[0].is_warn);
    assert_eq!(issues[0].current, current);
    assert_eq!(issues[0].required, wanted);
    assert_eq!(
        issues[0].errors,
        ["Invalid name \"alpha\" does not match \"beta\" for \"os\""]
    );
}

#[test]
fn invalid_objects() {
    let current = json!({"runtime":{"name":"nondescript","version":"14"}});
    for value in [
        json!(1),
        json!(true),
        json!(false),
        json!(null),
        json!([[]]),
        json!([1]),
        json!([true]),
        json!([false]),
        json!([null]),
    ] {
        assert_eq!(
            check_dev_engines(&value, &current, Default::default()).unwrap_err(),
            "Invalid non-object value for \"devEngines\""
        );
        assert_eq!(
            check_dev_engines(&json!({"runtime":value}), &current, Default::default()).unwrap_err(),
            "Invalid non-object value for \"runtime\""
        );
    }
}

#[test]
fn invalid_strings() {
    let current = json!({"runtime":{"name":"nondescript","version":"14"}});
    for value in [
        json!(1),
        json!(true),
        json!(false),
        json!(null),
        json!({}),
        json!([]),
    ] {
        for key in ["name", "version", "onFail"] {
            let mut wanted = current.clone();
            wanted["runtime"][key] = value.clone();
            assert_eq!(
                check_dev_engines(&wanted, &current, Default::default()).unwrap_err(),
                format!("Invalid non-string value for \"{key}\" within \"runtime\"")
            );
        }
    }
}

#[test]
fn alternatives_use_last_policy_only_if_all_fail() {
    let wanted =
        json!({"runtime":[{"name":"node","version":"^22"},{"name":"other","onFail":"warn"}]});
    let current = json!({"runtime":{"name":"node","version":"22.1.0"}});
    assert!(
        check_dev_engines(&wanted, &current, Default::default())
            .unwrap()
            .is_empty()
    );
    let issues = check_dev_engines(
        &wanted,
        &json!({"runtime":{"name":"node","version":"20.0.0"}}),
        Default::default(),
    )
    .unwrap();
    assert_eq!(issues[0].errors.len(), 2);
    assert!(issues[0].is_warn);
    assert!(!issues[0].is_error);
}
