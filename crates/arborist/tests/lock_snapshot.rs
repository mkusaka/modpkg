//! Compare install's one-read path against the independent shrinkwrap reader.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::fs;

fn parsed(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).unwrap()
}

#[test]
fn same_snapshot_keeps_exact_bytes_and_changed_header_is_not_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    for bytes in [
        b"\xef\xbb\xbf{\r\n\t\"packages\": {\"\": {}},\r\n\t\"lockfileVersion\": 3,\r\n\t\"requires\": false\r\n}\r\n".as_slice(),
        br#"{"packages":{"":{}},"future":{"keys":[null,42]},"lockfileVersion":3}"#,
        br#"{"requires":true,"lockfileVersion":2,"packages":{"":{}},"dependencies":{"a":{"version":"1.0.0"}}}"#,
        br#"{"name":"project","lockfileVersion":1,"requires":true,"dependencies":{}}"#,
        br#"{"lockfileVersion":3,"name":"old","name":"last","packages":{"":{}}}"#,
    ]{
        let (_,source)=arb.load_install_snapshot(bytes).unwrap();
        let data=parsed(bytes);
        assert_eq!(source.render_if_changed(data.clone()).unwrap(),None);
        for key in ["name","requires","dependencies","future","packages"] {
            let mut changed=data.clone();
            changed[key]=json!({"changed":true});
            assert_eq!(source.render_if_changed(changed.clone()).unwrap().unwrap(),
                       Shrinkwrap::render(&changed,bytes).unwrap());
        }
        let mut reduced=data.clone();
        reduced.as_object_mut().unwrap().shift_remove("lockfileVersion");
        assert!(source.render_if_changed(reduced).unwrap().is_some());
    }
}

#[test]
fn changed_data_preserves_bom_indentation_and_crlf() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = b"\xef\xbb\xbf{\r\n\t\"lockfileVersion\": 3,\r\n\t\"packages\": {}\r\n}\r\n";
    let (_, snapshot) = Arborist::new(dir.path())
        .load_install_snapshot(bytes)
        .unwrap();
    let output = snapshot
        .render_if_changed(json!({"packages":{"":{}},"requires":true,"lockfileVersion":3}))
        .unwrap()
        .unwrap();
    assert_eq!(output, "\u{feff}{\r\n\t\"lockfileVersion\": 3,\r\n\t\"requires\": true,\r\n\t\"packages\": {\r\n\t\t\"\": {}\r\n\t}\r\n}\r\n");
}

#[test]
fn snapshots_are_per_call_and_do_not_read_a_second_lock() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let old = br#"{"lockfileVersion":3,"packages":{"":{},"node_modules/a":{"version":"1.0.0"}}}"#;
    let new = br#"{"lockfileVersion":3,"packages":{"":{},"node_modules/a":{"version":"2.0.0"}}}"#;
    fs::write(dir.path().join("package-lock.json"), b"malformed").unwrap();
    let (first, first_input) = arb.load_install_snapshot(old).unwrap();
    let (second, second_input) = arb.load_install_snapshot(new).unwrap();
    assert_eq!(
        first
            .inventory
            .get("node_modules/a")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        second
            .inventory
            .get("node_modules/a")
            .unwrap()
            .version
            .as_deref(),
        Some("2.0.0")
    );
    assert!(first_input
        .render_if_changed(parsed(new))
        .unwrap()
        .is_some());
    assert!(second_input
        .render_if_changed(parsed(new))
        .unwrap()
        .is_none());
    assert!(first_input
        .render_if_changed(parsed(old))
        .unwrap()
        .is_none());
}

#[test]
fn malformed_or_invalid_entries_are_not_hidden_by_the_save_optimization() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    for bytes in [
        b"{".as_slice(),
        b"\xff",
        br#"{"lockfileVersion":5,"packages":{}}"#,
        br#"{"lockfileVersion":3,"packages":{"node_modules/a":{"version":4}}}"#,
        br#"{"lockfileVersion":3,"packages":{"node_modules/../bad":{"version":"1.0.0"}}}"#,
        br#"{"lockfileVersion":3,"packages":{"node_modules/a":{"version":"1.0.0","optional":"yes"}}}"#,
        br#"{"lockfileVersion":3,"packages":[]}"#,
    ]{
        fs::write(dir.path().join("package-lock.json"),bytes).unwrap();
        let error=arb.load_virtual_for_install().unwrap_err();
        assert_eq!(arb.load_install_snapshot(bytes).err().unwrap(), error);
    }
}

#[test]
fn singleton_maps_still_order_nested_keys_in_arrays() {
    let data = json!({"nested":[{"record":{"z":0,"name":"sample","a":1}}]});
    assert_eq!(
        Shrinkwrap::render(&data, b"{}").unwrap(),
        "{\n  \"nested\": [\n    {\n      \"record\": {\n        \"name\": \"sample\",\n        \"a\": 1,\n        \"z\": 0\n      }\n    }\n  ]\n}\n"
    );
}

#[test]
fn saved_plain_install_formats_an_equal_table_but_frozen_bytes_stay_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let indented = b"{\n  \"lockfileVersion\": 3,\n  \"requires\": true,\n  \"packages\": {\n    \"\": {}\n  }\n}\n";
    let compact = b"{\"lockfileVersion\":3,\"requires\":true,\"packages\":{\"\":{}}}";
    let tab_crlf = String::from_utf8(indented.to_vec())
        .unwrap()
        .replace("  ", "\t")
        .replace('\n', "\r\n");
    let table = parsed(indented);
    let unusual = b"\xef\xbb\xbf{\"packages\":{\"\":{}},\"requires\":true,\"lockfileVersion\":3}";
    for input in [indented.as_slice(), compact, unusual] {
        let (_, source) = arb.load_install_snapshot(input).unwrap();
        for (manifest, formatted, expected) in [
            ("{\"name\":\"app\"}", true, indented.as_slice()),
            ("{\r\n\t\"name\": \"app\"\r\n}", true, tab_crlf.as_bytes()),
            ("{\n  \"name\": \"app\"\n}", false, compact.as_slice()),
        ] {
            let result = source
                .render_plain_install(table.clone(), manifest, formatted)
                .unwrap();
            assert_eq!(result.is_none(), expected == input);
            assert_eq!(result.as_ref().map_or(input, |s| s.as_bytes()), expected);
        }
        assert!(source.render_if_changed(table.clone()).unwrap().is_none());
    }
    let (_, source) = arb.load_install_snapshot(tab_crlf.as_bytes()).unwrap();
    assert!(source
        .render_plain_install(table, "{\r\n\t\"name\": \"app\"\r\n}", true)
        .unwrap()
        .is_none());
}
