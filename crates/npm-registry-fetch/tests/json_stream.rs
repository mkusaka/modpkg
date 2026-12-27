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
