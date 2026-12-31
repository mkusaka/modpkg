//! Port of npm-registry-fetch/test/json-stream.js.
use modpkg_npm_registry_fetch::json_stream::{
    Chunk, ChunkTypeError, JsonStreamError, Selector, select_chunks,
};
use serde_json::json;

#[test]
fn numerical_write_is_a_type_error() {
    let number = json!(5);
    let err = select_chunks([Chunk::Value(&number)], &[Selector::Any], |_, _| {
        panic!("a non-string write must not produce a JSON item")
    })
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    let cause = err
        .get_ref()
        .unwrap()
        .downcast_ref::<ChunkTypeError>()
        .unwrap();
    assert_eq!(cause.name(), "TypeError");
    assert_eq!(
        cause.to_string(),
        "Can only parse JSON from string or buffer input"
    );
}

#[test]
fn mixed_chunks_preserve_utf8_and_parser_errors() {
    let first = json!("[5,");
    let mut items = Vec::new();
    let input = [
        Chunk::Buffer(b""),
        Chunk::Value(&first),
        Chunk::Buffer(b"\"\xc3"),
        Chunk::Buffer(b"\xa9\"]"),
    ];
    select_chunks(input, &[Selector::Any], |_, item| items.push(item)).unwrap();
    assert_eq!(items, [json!(5), json!("\u{e9}")]);

    let invalid = json!("not a valid chunk");
    let err = select_chunks([Chunk::Value(&invalid)], &[Selector::Any], |_, _| {}).unwrap_err();
    let cause = err
        .get_ref()
        .unwrap()
        .downcast_ref::<JsonStreamError>()
        .unwrap();
    assert_eq!(cause.name(), "JSONStreamError");
    assert_eq!(
        cause.message(),
        "Unexpected \"o\" at position 1 in state STOP"
    );
}

// npm-registry-fetch@20.0.1's stream parser resets at each completed root.
// The registry's single-document JSON helper is a separate API.
#[test]
fn selectorless_stream_delivers_each_complete_root_once() {
    let chunks = [
        Chunk::Buffer(b"{\"name\":\"a\"}\n{\"na"),
        Chunk::Buffer(b"me\":\"b\"}\n0\nfalse\nnull\n\"\"\n"),
        Chunk::Buffer(b"[]\n{}\n\"ok\"\ntrue\n7\n"),
    ];
    let mut got = Vec::new();
    select_chunks(chunks, &[], |keys, v| {
        assert!(keys.is_empty());
        got.push(v);
    })
    .unwrap();
    assert_eq!(
        json!(got),
        json!([{"name":"a"},{"name":"b"},[],{},"ok",true,7])
    );
    for (body, expected) in [
        (" \n\t ", json!([])),
        ("{}[]", json!([{}, []])),
        ("7", json!([])),
        ("7\n", json!([7])),
    ] {
        let mut emitted = Vec::new();
        select_chunks([Chunk::Buffer(body.as_bytes())], &[], |_, v| {
            emitted.push(v)
        })
        .unwrap();
        assert_eq!(json!(emitted), expected, "{body:?}");
    }
    for (body, expected) in [
        ("not valid\n", json!([])),
        (
            "{\"name\":\"complete\"}\nnot valid\n",
            json!([{"name":"complete"}]),
        ),
    ] {
        let mut delivered = Vec::new();
        let err = select_chunks([Chunk::Buffer(body.as_bytes())], &[], |_, v| {
            delivered.push(v)
        })
        .unwrap_err();
        assert_eq!(json!(delivered), expected);
        assert!(err.get_ref().unwrap().is::<JsonStreamError>());
    }
}

// In npm's JSONStream a recursive selector consumes its following match
// without changing the emitKey setting from the preceding ordinary selector.
#[test]
fn recursive_matches_retain_the_preceding_keyed_output_mode() {
    use Selector::{Any, EmitKey, Key, Recursive};
    let input = br#"{"outer":{"direct":1,"nested":{"direct":2,"other":3}}}"#;
    let doc = json!({"direct":1,"nested":{"direct":2,"other":3}});
    let nested = json!({"direct":2,"other":3});
    let direct = json!([{"value":1,"key":"direct"},{"value":2,"key":"direct"}]);
    let keyed = json!([{"value":1,"key":"direct"},{"value":nested,"key":"nested"}]);
    let cases: &[(&[Selector], serde_json::Value)] = &[
        (&[Key("outer"), Recursive, EmitKey], json!([1, nested])),
        (&[EmitKey, Recursive, Key("direct")], direct),
        (&[Any, Recursive, Key("direct")], json!([1, 2])),
        (&[Recursive, EmitKey], json!([doc])),
        (
            &[EmitKey, Any, EmitKey],
            json!([{"value":2,"key":"direct"},{"value":3,"key":"other"}]),
        ),
        (&[EmitKey, Recursive, EmitKey], keyed.clone()),
        (&[Key("outer"), EmitKey], keyed),
    ];
    for (i, (path, want)) in cases.iter().enumerate() {
        let mut got = Vec::new();
        select_chunks([Chunk::Buffer(input)], path, |_, item| got.push(item)).unwrap();
        // Keep property insertion order as well as keyed-vs-raw shape.
        assert_eq!(
            serde_json::to_string(&got).unwrap(),
            serde_json::to_string(want).unwrap(),
            "selector {i}"
        );
    }
}
