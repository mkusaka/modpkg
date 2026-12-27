//! npm/cli test/lib/utils/key-values.js (ISC).
#[path = "../src/utils/key_values.rs"]
mod key_values;
use key_values::{default_predicate, object, stage_item};
use serde_json::{Value, json};

#[test]
fn defaults() {
    let values = json!({"a":"yes","b":null,"c":"also"});
    assert_eq!(default_predicate("b", &values["b"]), None);
    assert_eq!(default_predicate("d", &values["d"]), None);
    assert_eq!(default_predicate("a", &values["a"]).as_deref(), Some("yes"));
    assert_eq!(
        object(&values, false, false, default_predicate),
        "a: yes\nc: also"
    );
    assert_eq!(
        object(&json!({"a":null}), false, false, default_predicate),
        ""
    );
}

#[test]
fn json_mode() {
    let values = json!({"a":1,"b":2});
    let out = object(&values, true, true, |_, _| {
        panic!("JSON bypasses formatting")
    });
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), values);
}

#[test]
fn custom() {
    let values = json!({"a":"one","b":"two"});
    assert_eq!(
        object(&values, false, false, |_, v| Some(format!(
            "[{}]",
            v.as_str().unwrap()
        ))),
        "a: [one]\nb: [two]"
    );
}

#[test]
fn stage() {
    let mut item = json!({"id":"abc","packageName":"pkg","version":"1.0.0","tag":"latest","createdAt":"2026-01-01","actor":"user","shasum":"sha1"});
    let out = stage_item(&item, false, false);
    assert_eq!(
        out,
        "id: abc\npackage name: pkg\nversion: 1.0.0\ntag: latest\ndate staged: 2026-01-01\nstaged by: user\nshasum: sha1"
    );
    item["actorType"] = json!("human");
    item["extra"] = json!("bonus");
    item["status"] = json!("awaiting_approval");
    let out = stage_item(&item, false, false);
    assert_eq!(
        out,
        "id: abc\npackage name: pkg\nversion: 1.0.0\nstatus: awaiting_approval\ntag: latest\ndate staged: 2026-01-01\nstaged by: user (human)\nshasum: sha1\nextra: bonus"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&stage_item(&item, true, false)).unwrap(),
        item
    );
}

#[test]
fn control_characters() {
    let item = json!({"actor":"u\nser","extra\u{1b}":"v\ralue"});
    assert_eq!(
        stage_item(&item, false, false),
        "staged by: user\nextra: value"
    );
    assert_eq!(
        stage_item(&json!({"id":"abc"}), false, true),
        "\x1b[36mid\x1b[39m: \x1b[32mabc\x1b[39m"
    );
}
