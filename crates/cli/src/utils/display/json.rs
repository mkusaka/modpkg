//! Preserve serde_json's two-space layout while rendering JS Number values.
use serde_core::Serialize;

/// Format a JSON projection for display. Stored manifests and lockfiles
/// retain their original numeric representation.
pub fn pretty_json<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    modpkg_package_json::render_js_json(value, "  ")
}

#[test]
fn numbers_follow_ecmascript_without_rewriting_strings_or_whitespace() {
    for (input, expected) in [
        (serde_json::json!(-0.0), "0"),
        (serde_json::json!(f64::from_bits(1)), "5e-324"),
        (serde_json::json!(f64::MAX), "1.7976931348623157e+308"),
        (serde_json::json!(1e-7), "1e-7"),
        (serde_json::json!(1e-6), "0.000001"),
        (serde_json::json!(1e20), "100000000000000000000"),
        (serde_json::json!(1e21), "1e+21"),
        (serde_json::json!(i64::MIN), "-9223372036854776000"),
        (serde_json::json!(u64::MAX), "18446744073709552000"),
    ] {
        assert_eq!(pretty_json(&input).unwrap(), expected);
    }
    let sample = serde_json::json!({"number":"1e-6","nested":[{},[],1,{"name":"quoted\n\"π\""}]});
    assert_eq!(
        pretty_json(&sample).unwrap(),
        serde_json::to_string_pretty(&sample).unwrap()
    );
}
