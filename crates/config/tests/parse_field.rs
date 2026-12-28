//! Port of @npmcli/config test/parse-field.js.
use modpkg_config::typed_field::{Field, Parser};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn typed_fields() {
    let cwd = std::env::current_dir().unwrap();
    let home = cwd.join("home/user");
    // Node path.resolve normalizes mixed separators on Windows.
    let expected_home = cwd.join("home").join("user");
    let env = BTreeMap::from([("foo".to_owned(), "bar".to_owned())]);
    let parser = Parser {
        env: &env,
        home: &home,
        cwd: &cwd,
        windows: false,
    };
    for (key, raw, expected) in [
        ("a", json!({"a":1}), json!({"a":1})),
        ("global", json!(""), json!(true)),
        ("global", json!("true"), json!(true)),
        ("global", json!("false"), json!(false)),
        ("access", json!("null"), json!(null)),
        ("access", json!("blerg"), json!("blerg")),
        ("message", json!("blerg"), json!("blerg")),
        ("global", json!([]), json!([])),
        ("omit", json!([" dev "]), json!(["dev"])),
        ("omit", json!("dev\n\noptional"), json!(["dev", "optional"])),
        (
            "userconfig",
            json!("~/foo"),
            json!(expected_home.join("foo")),
        ),
        ("userconfig", json!("foo"), json!(cwd.join("foo"))),
        ("maxsockets", json!("1234"), json!(1234)),
        ("umask", json!("0888"), json!("0888")),
        ("umask", json!("0777"), json!(0o777)),
        ("umask", json!("777"), json!(777)),
    ] {
        assert_eq!(parser.parse(key, raw), Field::Value(expected), "{key}");
    }
    assert_eq!(parser.parse("access", json!("undefined")), Field::Undefined);
    assert_eq!(
        parser.parse("before", json!("2020")),
        Field::Date(Some(1_577_836_800_000))
    );
    let windows = Parser {
        windows: true,
        ..parser
    };
    assert_eq!(
        windows.parse("userconfig", json!(r"~\foo")),
        Field::Value(json!(expected_home.join("foo")))
    );
}
