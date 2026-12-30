//! Port of @npmcli/config test/parse-field.js.
use modpkg_config::typed_field::{Field, Parser};
use serde_json::json;
use std::collections::BTreeMap;

// npm/cli 7acc3775 workspaces/config/test/parse-field.js "path supports
// ~/" with the home guard in workspaces/config/lib/parse-field.js.
#[test]
fn tilde_resolution_uses_cwd_for_empty_or_relative_home() {
    use std::path::Path;

    let cwd = std::env::current_dir().unwrap();
    let env = BTreeMap::new();
    for (home, expected) in [("", "~"), ("relative-home", "relative-home")] {
        let parser = Parser {
            env: &env,
            home: Path::new(home),
            cwd: &cwd,
            windows: false,
        };
        let expected = cwd.join(expected).join("foo");
        for raw in ["~/foo", "~/dir/../foo"] {
            let parsed = parser.parse("cache", json!(raw));
            assert_eq!(parsed, Field::Value(json!(expected)));
        }
        let literal = Field::Value(json!(cwd.join("~")));
        assert_eq!(parser.parse("cache", json!("~")), literal);
    }
}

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
        ("global", json!("\u{feff}false"), json!(false)),
        ("message", json!("\u{feff}x\u{feff}"), json!("x")),
        ("message", json!("\u{85}x\u{85}"), json!("\u{85}x\u{85}")),
        (
            "workspace",
            json!("\u{feff}a\n\n\u{feff}b\n\n\u{85}c\u{85}"),
            json!(["a", "b", "\u{85}c\u{85}"]),
        ),
        ("global", json!("false"), json!(false)),
        ("access", json!("null"), json!(null)),
        ("access", json!("blerg"), json!("blerg")),
        ("message", json!("blerg"), json!("blerg")),
        ("global", json!([]), json!([])),
        ("omit", json!([" dev "]), json!(["dev"])),
        (
            "workspace",
            json!(["\u{feff}a", "\u{85}b\u{85}", [" c "]]),
            json!(["a", "\u{85}b\u{85}", [" c "]]),
        ),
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
    // npm/cli 7acc3775 workspaces/config/lib/parse-field.js uses
    // new Date for before, including minute precision and basic offsets.
    for raw in [
        "2026-03-01T00:00Z",
        "2026-03T00:00Z",
        "2026-02-28T24:00Z",
        "2026-02-28T24:00:00.0000+0000",
        "2026-03-01T05:30+05:30",
        "2026-02-28T19:00-0500",
    ] {
        let parsed = parser.parse("before", json!(raw));
        assert_eq!(parsed, Field::Date(Some(1_772_323_200_000)), "{raw}");
    }
    assert_eq!(
        parser.parse("before", json!("2026-03-01T00:00:00.456+0000")),
        Field::Date(Some(1_772_323_200_456))
    );
    for (raw, expected) in [
        ("2024T12:19:30+0530", 1_704_091_770_000),
        ("2024-02T24:00Z", 1_706_832_000_000),
        ("2024-02-29T24:00+0900", 1_709_218_800_000),
        ("2024-02-29T24:00:00.0-04:00", 1_709_265_600_000),
    ] {
        let parsed = parser.parse("before", json!(raw));
        assert_eq!(parsed, Field::Date(Some(expected)), "{raw}");
    }
    for raw in [
        "2016-12-31T23:59:60Z",
        "2026-03-01T05:30+05",
        "2024-02-29T24:00:00.0001Z",
        "2024-02-29T24:00:00.Z",
        "2024-02-29T24:01Z",
        "2024-02-29T24:00:60Z",
    ] {
        assert_eq!(parser.parse("before", json!(raw)), Field::Date(None));
    }
    let windows = Parser {
        windows: true,
        ..parser
    };
    assert_eq!(
        windows.parse("userconfig", json!(r"~\foo")),
        Field::Value(json!(expected_home.join("foo")))
    );
}
