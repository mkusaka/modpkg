//! Translated from workspaces/config/test/definitions/definition.js.
//! definition.json contains the original Walden excerpt and TAP snapshots.
use modpkg_config::{
    definition::{Definition, global_ignore_file, local_addresses},
    flatten, valid_option,
};
use serde_json::{Value, json};
fn snapshots() -> Value {
    serde_json::from_str(include_str!("definition.json")).unwrap()
}

#[test]
fn basic_definition() {
    let snaps = snapshots();
    let d=Definition::new(Some("key"),json!({"type":["Number","String"],"default":"some default value","description":"just a test thingie"})).unwrap();
    assert_eq!(d.key, "key");
    assert_eq!(d.default, "some default value");
    assert_eq!(d.types, json!(["Number", "String"]));
    assert_eq!(d.hint, "<key>");
    assert_eq!(d.usage, "--key <key>");
    assert_eq!(d.default_description, "\"some default value\"");
    assert_eq!(d.type_description, "Number or String");
    assert!(d.env_export);
    assert_eq!(d.describe(None), snaps["human-readable description 1"]);
    let deprecated=Definition::new(Some("deprecated"),json!({"type":"Number","default":1234,"description":"  it should not be used\n  ever\n\n  not even once.\n\n","deprecated":"do not use this","defaultDescription":"A number bigger than 1","typeDescription":"An expression of a numeric quantity using numerals"})).unwrap();
    assert_eq!(
        deprecated.describe(None),
        snaps["description of deprecated thing 1"]
    );
    let exclusive = Definition::new(
        Some("exclusive"),
        json!({"type":"Number","default":1234,"description":"a number","exclusive":["x"]}),
    )
    .unwrap();
    assert_eq!(
        exclusive.describe(None),
        snaps["description of deprecated thing 2"]
    );
    for (types, expected) in [
        (
            json!([null, "Umask"]),
            "null or Octal numeric string in range 0000..0777 (0..511)",
        ),
        (json!([null, "Date", "Boolean"]), "null, Date, or Boolean"),
        (json!(["Path", "Array"]), "Path (can be set multiple times)"),
        (json!(["Path", "URL"]), "Path or URL"),
        (json!([1, 2, "Array"]), "1 or 2 (can be set multiple times)"),
        (
            json!([1, 2, 3, "Array"]),
            "1, 2, or 3 (can be set multiple times)",
        ),
        (
            json!([1, 2, 3, "Array", "SemVer"]),
            "1, 2, 3, or SemVer string (can be set multiple times)",
        ),
    ] {
        assert_eq!(
            Definition::new(
                Some("key"),
                json!({"type":types,"default":null,"description":"asdf"})
            )
            .unwrap()
            .type_description,
            expected
        )
    }
    for (mut fields, expected) in [
        (json!({"type":"String","usage":"test usage"}), "test usage"),
        (json!({"type":"String","short":"t"}), "-t|--key <key>"),
        (
            json!({"type":[null,"String"],"short":"t"}),
            "-t|--key <key>",
        ),
        (
            json!({"type":["string1","string2"]}),
            "--key <string1|string2>",
        ),
        (
            json!({"type":[null,"string1","string2"]}),
            "--key <string1|string2>",
        ),
        (
            json!({"type":"String","hint":"<testparam>"}),
            "--key <testparam>",
        ),
        (json!({"type":[null,"Boolean"]}), "--key"),
    ] {
        fields["description"] = json!("test description");
        fields["default"] = Value::Null;
        assert_eq!(
            Definition::new(Some("key"), fields).unwrap().usage,
            expected
        )
    }
    let methane=Definition::new(Some("methane"),json!({"type":"String","typeDescription":"Greenhouse Gas","default":"CH4","envExport":false,"description":"This is bad for the environment, for our children, do not put it there."})).unwrap();
    assert!(!methane.env_export);
    assert_eq!(
        methane.describe(None),
        "#### `methane`\n\n* Default: \"CH4\"\n* Type: Greenhouse Gas\n\nThis is bad for the environment, for our children, do not put it there.\n\nThis value is not exported to the environment for child processes."
    );
}

#[test]
fn missing_fields() {
    for (key, fields, err) in [
        (
            Some("lacks-default"),
            json!({"type":"String","description":"no default"}),
            "config lacks default: lacks-default",
        ),
        (
            Some("lacks-type"),
            json!({"description":"no type","default":1234}),
            "config lacks type: lacks-type",
        ),
        (
            None,
            json!({"description":"falsey key","default":1234,"type":"Number"}),
            "config lacks key: null",
        ),
        (
            Some("extra-field"),
            json!({"type":"String","default":"extra","extra":"more than is wanted","description":"this is not ok"}),
            "config defines unknown field extra: extra-field",
        ),
    ] {
        assert_eq!(Definition::new(key, fields).unwrap_err(), err)
    }
}

#[test]
fn long_description() {
    let snaps = snapshots();
    let d = Definition::new(
        Some("walden"),
        json!({"description":snaps["description"],"default":true,"type":"Boolean"}),
    )
    .unwrap();
    for width in [Some(40), Some(9000), Some(0), Some(-1), None] {
        let key = format!(
            "cols={} 1",
            width.map_or("NaN".into(), |x: i32| x.to_string())
        );
        assert_eq!(d.describe(width), snaps[key]);
    }
}

#[test]
fn network_interfaces() {
    assert_eq!(
        local_addresses(Ok(vec![
            vec!["127.0.0.1".into()],
            vec!["no place like home".into()]
        ])),
        vec![
            None,
            Some("127.0.0.1".into()),
            Some("no place like home".into())
        ]
    );
    assert_eq!(
        local_addresses(Err(std::io::Error::other(
            "no network interfaces for some reason"
        ))),
        vec![None]
    );
}

#[test]
fn ignore_file() {
    let def = global_ignore_file();
    assert!(valid_option(&def.key));
    assert_eq!(def.types, "Path");
    assert_eq!(def.default, "");
    assert!(def.description.contains("ignore"));
    let mut options = json!({"global-ignore-file":"/path/to/npmignore"});
    let mut flat = json!({});
    flatten(
        options.as_object_mut().unwrap(),
        flat.as_object_mut().unwrap(),
    );
    assert_eq!(flat, json!({"globalIgnoreFile":"/path/to/npmignore"}));
}
