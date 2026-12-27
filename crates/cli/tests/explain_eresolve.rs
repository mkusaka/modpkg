//! npm/cli test/lib/utils/explain-eresolve.js (ISC). Input from
//! test/fixtures/eresolve-explanations.js and expected strings extracted
//! from tap-snapshots/test/lib/utils/explain-eresolve.js.test.cjs at
//! 7acc37758c66bd6c7fb04d80e21b61c2e886a71a.
use modpkg_cli::error_report::{Context, explain_eresolve};
use serde_json::{Value, json};

#[test]
fn resolution_snapshots() {
    let fixtures: Value =
        serde_json::from_str(include_str!("fixtures/explain-eresolve.json")).unwrap();
    let cases = fixtures.as_object().unwrap();
    assert_eq!(cases.len(), 7);
    for (name, case) in cases {
        let input = &case["input"];
        for (color, key) in [(true, "report with color"), (false, "report with no color")] {
            let context = Context {
                command: Some("install"),
                node: "",
                npm: "",
                color,
            };
            let rendered = context.report(input, explain_eresolve::report);
            assert_eq!(rendered["detail"][1][1], case[key], "{name} {key}");
            assert_eq!(
                rendered["files"],
                json!([["eresolve-report.txt", case["report from color"]]]),
                "{name} {key}"
            );
        }
        for (color, depth, key) in [
            (true, 2, "explain with color, depth of 2"),
            (false, 6, "explain with no color, depth of 6"),
        ] {
            assert_eq!(
                explain_eresolve::explain(input, color, depth),
                case[key].as_str().unwrap(),
                "{name} {key}"
            );
        }
    }
}

#[test]
fn registry_password_is_not_exposed_by_conflict_reports() {
    let input = json!({
        "code":"ERESOLVE",
        "edge":{"type":"prod","name":"dep","spec":"https://user:private@registry.invalid/","from":{}}
    });
    let (summary, file) = explain_eresolve::report(&input, true, false);
    for text in [summary, file] {
        assert!(!text.contains("private"));
        assert!(text.contains("user:***@registry.invalid"));
    }
}
