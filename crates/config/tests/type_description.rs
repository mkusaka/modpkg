use modpkg_config::definition::local_addresses;
use modpkg_config::type_description::{for_key, type_description};
use serde_json::{Value, json};

#[test]
fn descriptions() {
    let expected: Value = serde_json::from_str(include_str!("type-description.json")).unwrap();
    let entries = expected.as_object().unwrap();
    assert_eq!(entries.len(), 190);
    for (key, value) in entries {
        assert_eq!(Value::Array(for_key(key).unwrap()), *value, "{key}");
    }
    let addresses = local_addresses(Ok(vec![vec!["127.0.0.1".into(), "::1".into()]]));
    let input = json!(addresses);
    assert_eq!(Value::Array(type_description(&input)), input);
    let unknown = json!({"constructor":"Unknown"});
    assert_eq!(type_description(&unknown), [unknown]);
}
