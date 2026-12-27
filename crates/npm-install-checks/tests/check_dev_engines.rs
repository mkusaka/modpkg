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

// Upstream uses explicit undefined in addition to null. None models that
// input before serialization. At the JSON boundary both become null, which
// preserves each invalid type check and keeps the property present.
fn core_values() -> [(&'static str, Option<serde_json::Value>); 5] {
    [
        ("1", Some(json!(1))),
        ("true", Some(json!(true))),
        ("false", Some(json!(false))),
        ("null", Some(json!(null))),
        ("undefined", None),
    ]
}

// test/check-dev-engines.js:47 and :59.
#[test]
fn invalid_objects() {
    let current = json!({"runtime":{"name":"nondescript","version":"14"}});
    let core = core_values();
    let values = core
        .iter()
        .map(|(name, value)| (name.to_string(), json!(value)))
        .chain([("[[]]".into(), json!([[]]))])
        .chain(
            core.iter()
                .map(|(name, value)| (format!("[{name}]"), json!([value]))),
        );
    for (name, value) in values {
        assert_eq!(
            check_dev_engines(&value, &current, Default::default()).unwrap_err(),
            "Invalid non-object value for \"devEngines\"",
            "{name}"
        );
        assert_eq!(
            check_dev_engines(&json!({"runtime":value}), &current, Default::default()).unwrap_err(),
            "Invalid non-object value for \"runtime\"",
            "{name}"
        );
    }
}

// test/check-dev-engines.js:77, :93 and :109.
#[test]
fn invalid_strings() {
    let current = json!({"runtime":{"name":"nondescript","version":"14"}});
    let values = core_values()
        .into_iter()
        .chain([("{}", Some(json!({}))), ("[]", Some(json!([])))]);
    for (name, value) in values {
        for key in ["name", "version", "onFail"] {
            let mut wanted = current.clone();
            wanted["runtime"][key] = json!(value);
            assert_eq!(
                check_dev_engines(&wanted, &current, Default::default()).unwrap_err(),
                format!("Invalid non-string value for \"{key}\" within \"runtime\""),
                "{key} = {name}"
            );
        }
    }
}

#[test]
fn omitted_properties_are_not_explicit_invalid_values() {
    let current = json!({"runtime":{"name":"nondescript","version":"14"}});
    let missing_name = json!({"runtime":{"version":"14"}});
    assert_eq!(
        check_dev_engines(&missing_name, &current, Default::default()).unwrap_err(),
        "Missing \"name\" property for \"runtime\""
    );
    // Both version and onFail are optional.
    let name_only = json!({"runtime":{"name":"nondescript"}});
    assert!(
        check_dev_engines(&name_only, &current, Default::default())
            .unwrap()
            .is_empty()
    );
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

fn example_environment() -> serde_json::Value {
    json!({"os":{"name":"darwin","version":"23.0.0"},"cpu":{"name":"arm"},"libc":{"name":"glibc"},
        "runtime":{"name":"node","version":"20.0.0"},"packageManager":{"name":"yarn","version":"3.2.3"}})
}

fn only_error(
    required: &serde_json::Value,
    current: &serde_json::Value,
    engine: &str,
    expected: &[&str],
) {
    let issues = check_dev_engines(required, current, Default::default()).unwrap();
    assert_eq!(issues.len(), 1);
    let issue = &issues[0];
    assert_eq!(issue.engine, engine);
    assert_eq!(issue.to_string(), format!("Invalid devEngines.{engine}"));
    assert!(issue.is_error && !issue.is_warn);
    assert_eq!(issue.required, required[engine]);
    assert_eq!(issue.current, current[engine]);
    assert_eq!(issue.errors, expected);
}

#[test]
fn spec_one() {
    let example = json!({"runtime":{"name":"node","version":">= 20.0.0","onFail":"error"},
        "packageManager":{"name":"yarn","version":"3.2.3","onFail":"download"}});
    assert!(
        check_dev_engines(&example, &example_environment(), Default::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn spec_two() {
    let example = json!({"os":{"name":"darwin","version":">= 23.0.0"},"cpu":[{"name":"arm"},{"name":"x86"}],
        "libc":{"name":"glibc"},
        "runtime":[{"name":"bun","version":">= 1.0.0","onFail":"ignore"},{"name":"node","version":">= 20.0.0","onFail":"error"}],
        "packageManager":[{"name":"bun","version":">= 1.0.0","onFail":"ignore"},{"name":"yarn","version":"3.2.3","onFail":"download"}]});
    let mut current = example_environment();
    assert!(
        check_dev_engines(&example, &current, Default::default())
            .unwrap()
            .is_empty()
    );
    current["os"]["version"] = json!("10.0.0");
    only_error(
        &example,
        &current,
        "os",
        &[r#"Invalid semver version ">= 23.0.0" does not match "10.0.0" for "os""#],
    );
    let mut current = example_environment();
    current["runtime"]["name"] = json!("nondescript");
    only_error(
        &example,
        &current,
        "runtime",
        &[
            r#"Invalid name "bun" does not match "nondescript" for "runtime""#,
            r#"Invalid name "node" does not match "nondescript" for "runtime""#,
        ],
    );
}

#[test]
fn empty_array_alongside_error() {
    only_error(
        &json!({"cpu":[],"runtime":{"name":"bun","onFail":"error"}}),
        &example_environment(),
        "runtime",
        &[r#"Invalid name "bun" does not match "node" for "runtime""#],
    );
}

// The upstream data-driven field tests exercise all five engine types.
#[test]
fn engine_fields() {
    for field in ["os", "cpu", "libc", "runtime", "packageManager"] {
        for (wanted, installed, expected) in [
            (
                json!({field:{
                    "name":format!("test-{field}-wanted"),"extra":format!("test-{field}-extra")
                }}),
                json!({field:{"name":format!("test-{field}-current")}}),
                format!(r#"Invalid property "extra" for "{field}""#),
            ),
            (
                json!({field:{"name":format!("test-{field}-wanted")}}),
                json!({}),
                format!(r#"Unable to determine "name" for "{field}""#),
            ),
            (
                json!({field:{"name":"test-name","version":"^1.0.0","onFail":"unrecognized"}}),
                json!({field:{"name":"test-name","version":"1.0.0"}}),
                format!(r#"Invalid onFail value "unrecognized" for "{field}""#),
            ),
            (
                json!({field:{"name":"alpha","version":"1"}}),
                json!({field:{"name":"alpha"}}),
                format!(r#"Unable to determine "version" for "{field}" "alpha""#),
            ),
        ] {
            assert_eq!(
                check_dev_engines(&wanted, &installed, Default::default()).unwrap_err(),
                expected
            );
        }
        let name_only = json!({field:{"name":"test-name"}});
        assert!(
            check_dev_engines(&name_only, &name_only, Default::default())
                .unwrap()
                .is_empty()
        );
        only_error(
            &json!({field:{"name":"test-name","version":"test-version-wanted"}}),
            &json!({field:{"name":"test-name","version":"test-version-current"}}),
            field,
            &[&format!(
                r#"Invalid version "test-version-wanted" does not match "test-version-current" for "{field}""#
            )],
        );
        let current = json!({field:{"name":"test-name","version":"1.0.0"}});
        for (rule, error) in [
            (
                json!({"name":"test-name","extra":true}),
                format!(r#"Invalid property "extra" for "{field}""#),
            ),
            (
                json!({"name":"test-name","onFail":"unrecognized"}),
                format!(r#"Invalid onFail value "unrecognized" for "{field}""#),
            ),
            (
                json!({"version":"^1.0.0"}),
                format!(r#"Missing "name" property for "{field}""#),
            ),
        ] {
            assert_eq!(
                check_dev_engines(&json!({field:rule}), &current, Default::default()).unwrap_err(),
                error
            );
        }
        only_error(
            &json!({field:{"name":"alpha"}}),
            &json!({field:{"name":"beta"}}),
            field,
            &[&format!(
                r#"Invalid name "alpha" does not match "beta" for "{field}""#
            )],
        );
        let rule = json!({field:{"name":"test-name","version":"^1.0.0"}});
        for (installed, error) in [
            (
                json!({}),
                format!(r#"Unable to determine "name" for "{field}""#),
            ),
            (
                json!({field:{"name":""}}),
                format!(r#"Unable to determine "name" for "{field}""#),
            ),
            (
                json!({field:{"name":"test-name"}}),
                format!(r#"Unable to determine "version" for "{field}" "test-name""#),
            ),
        ] {
            assert_eq!(
                check_dev_engines(&rule, &installed, Default::default()).unwrap_err(),
                error
            );
        }
        for (wanted, version) in [
            (json!({"name":"test-name"}), "test-version"),
            (
                json!({"name":"test-name","version":"test-version"}),
                "test-version",
            ),
            (json!({"name":"test-name","version":"^1.0.0"}), "1.0.0"),
        ] {
            assert!(
                check_dev_engines(
                    &json!({field:wanted}),
                    &json!({field:{"name":"test-name","version":version}}),
                    Default::default()
                )
                .unwrap()
                .is_empty()
            );
        }
        only_error(
            &rule,
            &json!({field:{"name":"test-name","version":"2.0.0"}}),
            field,
            &[&format!(
                r#"Invalid semver version "^1.0.0" does not match "2.0.0" for "{field}""#
            )],
        );
        let current = json!({field:{"name":"test-name","version":"test-version-three"}});
        let first = json!({"name":"test-name","version":"test-version-one"});
        let second = json!({"name":"test-name","version":"test-version-two"});
        let mismatch = |version: &str| {
            format!(
                r#"Invalid version "test-version-{version}" does not match "test-version-three" for "{field}""#
            )
        };
        only_error(&json!({field:first}), &current, field, &[&mismatch("one")]);
        only_error(
            &json!({field:[first,second]}),
            &current,
            field,
            &[&mismatch("one"), &mismatch("two")],
        );
    }
}
