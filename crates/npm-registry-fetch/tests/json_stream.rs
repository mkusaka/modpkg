//! Port of npm-registry-fetch/test/json-stream.js.
use modpkg_npm_registry_fetch::json_stream::{
    Chunk, ChunkTypeError, JsonStreamError, Selector, select_chunks, selectors_from_json,
};
use serde_json::json;

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js constructor and check().
// Exercise the untyped path input used by test/stream.js with recursive keys.
#[test]
fn json_paths_distinguish_literal_array_keys_from_dotted_wildcards() {
    let input = br#"{"a":{"*":2,"1":3}}"#;
    let keyed = json!([{"key":"*","value":2},{"key":"1","value":3}]);
    for (path, expected) in [
        (json!("a.*"), json!([2, 3])),
        (json!(["a", "*"]), json!([2])),
        (json!(["a", true]), json!([2, 3])),
        (json!(["a", {"emitKey":true}]), keyed),
        (json!(["a", 1]), json!([])),
        (json!(["a", "1"]), json!([3])),
        (json!([false, "1"]), json!([3])),
        (json!([0, "1"]), json!([3])),
        (json!([{}, null, "1"]), json!([3])),
        (json!([{"recurse":true}, "1"]), json!([3])),
    ] {
        let selectors = selectors_from_json(&path);
        let mut items = Vec::new();
        select_chunks([Chunk::Buffer(input)], &selectors, |_, v| items.push(v)).unwrap();
        assert_eq!(json!(items), expected, "{path}");
    }
}

// npm/npm-registry-fetch v20.0.1 test/json-stream.js "JSONStream.end".
// End flushes no selection until a token has been read. JSON whitespace
// may be split across writes, but invalid tokens still fail.
#[test]
fn zero_item_streams_accept_empty_chunks_and_json_whitespace() {
    for input in ["", " ", "\r\n\t ", " [ ", " {\t"] {
        let chunks = input.as_bytes().chunks(1).map(Chunk::Buffer);
        select_chunks(chunks, &[Selector::Any], |_, _| panic!()).unwrap();
    }
    for input in ["\u{a0}", " [1,", " {\"k\":", " not json"] {
        let chunks = input.as_bytes().chunks(1).map(Chunk::Buffer);
        let error = select_chunks(chunks, &[Selector::Any], |_, _| {}).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
    let empty = [Chunk::Buffer(b""), Chunk::Buffer(b" \n")];
    select_chunks(empty, &[Selector::Any], |_, _| panic!()).unwrap();
    // The single-document reader must still reject a missing document.
    let document = [Chunk::Buffer(b"\t")];
    assert!(select_chunks(document, &[], |_, _| panic!()).is_err());
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js check(x, y) calls
// function selectors with the parser key, coercing only for string matches.
#[test]
fn function_selectors_distinguish_indices_from_string_keys() {
    use serde_json::Value;

    for (selector, expected) in [
        (Selector::TestKey(Value::is_number), json!([1, 2])),
        (Selector::TestKey(Value::is_string), json!([3, 4])),
        (Selector::Key("0"), json!([1, 3])),
    ] {
        let chunks = [Chunk::Buffer(br#"[1,2]{"0":3,"1":4}"#)];
        let mut items = Vec::new();
        select_chunks(chunks, &[selector], |_, v| items.push(v)).unwrap();
        assert_eq!(json!(items), expected);
    }
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js #onValue inserts
// value before key and keeps the mapped subtree as supplied by the caller.
#[test]
fn emit_key_moves_the_mapped_result_without_reserializing_it() {
    use modpkg_npm_registry_fetch::json_stream::map_json_reader;

    let mapped = json!({"nested":["package description"]});
    let buffer = mapped["nested"][0].as_str().unwrap().as_ptr();
    let mut pending = Some(mapped);
    let mut results = Vec::new();
    map_json_reader(
        &b"[null,1]"[..],
        &[Selector::EmitKey],
        |_, _| pending.take().unwrap(),
        |v| results.push(v),
    )
    .unwrap();
    assert_eq!(results.len(), 1);
    let item = &results[0];
    let actual = item["value"]["nested"][0].as_str().unwrap();
    assert_eq!(actual.as_ptr(), buffer);
    assert_eq!(
        item.to_string(),
        r#"{"value":{"nested":["package description"]},"key":1}"#
    );
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js #onValue:
// array keys advance across skipped nulls and restart for each array.
#[test]
fn nested_array_positions_survive_decimal_boundaries_and_stream_chunks() {
    let input = b"[[0,1,2,3,4,null,6,7,8,9,10,11],[],[12]]";
    let chunks = input.chunks(3).map(Chunk::Buffer);
    let mut selected = Vec::new();
    let path = [Selector::Any, Selector::EmitKey];
    select_chunks(chunks, &path, |keys, item| {
        selected.push((keys.join("."), item));
    })
    .unwrap();
    assert_eq!(selected.len(), 12);
    assert_eq!(selected[5], ("0.6".to_owned(), json!({"value":6,"key":6})));
    assert_eq!(
        selected[9],
        ("0.10".to_owned(), json!({"value":10,"key":10}))
    );
    assert_eq!(
        selected[11],
        ("2.0".to_owned(), json!({"value":12,"key":0}))
    );
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js #onValue constructs
// actualPath from the parser stack before mapJSON and emitKey.
#[test]
fn mapped_paths_keep_array_indices_distinct_from_numeric_object_keys() {
    use modpkg_npm_registry_fetch::json_stream::map_json_reader;

    let input = br#"{"0":[{"1":"a"},[null,"b","skip"]]}"#;
    let path = [Selector::Any, Selector::Any, Selector::EmitKey];
    let mut items = Vec::new();
    map_json_reader(
        input.as_slice(),
        &path,
        |value, keys| {
            assert!(!value.is_null());
            if value == "skip" {
                return serde_json::Value::Null;
            }
            json!([value, keys])
        },
        |item| items.push(item),
    )
    .unwrap();
    assert_eq!(
        json!(items),
        json!([
            {"value":["a",["0",0,"1"]],"key":"1"},
            {"value":["b",["0",1,1]],"key":1}
        ])
    );
}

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

// npm/npm-registry-fetch v20.0.1 test/stream.js "fetch.json.stream
// encounters not json string data" and jsonparse charError escaping.
#[test]
fn malformed_literals_keep_offsets_and_json_quoting_out_of_display() {
    for (raw, pos, quoted) in [
        ("x", 0, r#""x""#),
        ("+2", 0, r#""+""#),
        (" /x", 1, r#""/""#),
        ("\\", 0, r#""\\""#),
        ("\u{0}", 0, r#""\u0000""#),
        // jsonparse reports String.fromCharCode on the first UTF-8 byte.
        ("\u{feff}{}", 0, r#""ï""#),
        ("  not json", 3, r#""o""#),
        ("  \n  nul!", 8, r#""!""#),
        ("falSe", 3, r#""S""#),
        ("n\u{1}", 1, r#""\u0001""#),
        ("tru\n", 3, r#""\n""#),
    ] {
        for (size, offset) in [(raw.len(), pos), (1, 0)] {
            let chunks = raw.as_bytes().chunks(size).map(Chunk::Buffer);
            let err = select_chunks(chunks, &[Selector::Any], |_, _| panic!()).unwrap_err();
            let cause = err
                .get_ref()
                .unwrap()
                .downcast_ref::<JsonStreamError>()
                .unwrap();
            let expected = format!("Unexpected {quoted} at position {offset} in state STOP");
            assert_eq!(cause.message(), expected);
            assert!(!cause.to_string().contains(quoted));
        }
    }
}

// npm/npm-registry-fetch v20.0.1 test/stream.js "fetch.json.stream
// encounters not json string data", extending jsonparse's NUMBER3 errors.
#[test]
fn html_responses_quote_the_number_delimiter_only_in_the_parser_message() {
    for (raw, pos, ch) in [
        ("<!DOCTYPE html>", 1, '!'),
        (" <html>", 2, 'h'),
        ("1e?", 2, '?'),
        ("-]", 1, ']'),
    ] {
        let chunks = [Chunk::Buffer(raw.as_bytes())];
        let err = select_chunks(chunks, &[Selector::Any], |_, _| panic!()).unwrap_err();
        let cause = err
            .get_ref()
            .unwrap()
            .downcast_ref::<JsonStreamError>()
            .unwrap();
        let expected = format!(r#"Unexpected "{ch}" at position {pos} in state STOP"#);
        assert_eq!(cause.message(), expected);
        assert!(!cause.to_string().contains("Unexpected"));
    }
}

// npm/cli 7acc3775 jsonparse.js charError uses the index within write(),
// independent of how many bytes earlier chunks supplied.
#[test]
fn malformed_literals_report_the_offset_in_the_current_chunk() {
    let check = |parts: &[&str], pos: usize| {
        let chunks = parts.iter().map(|part| Chunk::Buffer(part.as_bytes()));
        let err = select_chunks(chunks, &[Selector::Any], |_, _| panic!()).unwrap_err();
        let cause = err
            .get_ref()
            .unwrap()
            .downcast_ref::<JsonStreamError>()
            .unwrap();
        let expected = format!(r#"Unexpected "S" at position {pos} in state STOP"#);
        assert_eq!(cause.message(), expected);
    };
    check(&[" ", " fa", "lSe"], 1);
    check(&["f", "a", "l", "S", "e"], 0);
    check(&["  fa", "", "l", "Se"], 0);
    let long = format!("{}falSe", " ".repeat(16384));
    check(&[" ", &long], 16387);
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

// npm/npm-registry-fetch v20.0.1 test/stream.js, "fetch.json.stream() with
// undefined path", "fetch.json.stream() emitKey in path" and recursive paths.
#[test]
fn roots_and_selected_values_use_different_truthiness_rules() {
    for input in ["null", "false", "0 ", "-0.0 ", r#""""#] {
        select_chunks([Chunk::Buffer(input.as_bytes())], &[], |_, _| {
            panic!("unexpected root for {input}")
        })
        .unwrap();
    }
    for input in ["true", "[]", "{}"] {
        let mut roots = Vec::new();
        let chunks = [Chunk::Buffer(input.as_bytes())];
        select_chunks(chunks, &[], |_, v| roots.push(v)).unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].to_string(), input);
    }
    let mut items = Vec::new();
    let input = [Chunk::Buffer(br#"[false,0,"",null]"#)];
    select_chunks(input, &[Selector::EmitKey], |_, v| items.push(v)).unwrap();
    assert_eq!(
        json!(items).to_string(),
        r#"[{"value":false,"key":0},{"value":0,"key":1},{"value":"","key":2}]"#
    );
}

// npm/npm-registry-fetch v20.0.1 test/stream.js "fetch.json.stream()
// with path array with recursive and undefined value". The position of
// the falsy element determines whether it starts or ends recursion.
#[test]
fn falsy_array_selectors_distinguish_markers_from_search_keys() {
    use Selector::{EmitKey, Key, Recursive, Undefined};

    let input = br#"{"rows":{"inner":{"x":false},"x":3},"s":{"x":0},"x":4}"#;
    let collect = |path: &[Selector<'_>]| {
        let mut values = Vec::new();
        let chunks = [Chunk::Buffer(input)];
        select_chunks(chunks, path, |_, value| values.push(value)).unwrap();
        json!(values)
    };
    for marker in [Undefined, Key("")] {
        assert_eq!(collect(&[marker, Key("x")]), json!([false, 3, 0, 4]));
        let nested = [Key("rows"), marker, Key("x")];
        assert_eq!(collect(&nested), json!([false, 3]));
        assert_eq!(collect(&[marker]), json!([]));
        assert_eq!(collect(&[Key("rows"), Recursive, marker]), json!([]));
        let keyed = collect(&[EmitKey, marker, Key("x")]);
        assert_eq!(
            keyed,
            json!([
                {"value":false,"key":"x"},
                {"value":3,"key":"x"},
                {"value":0,"key":"x"}
            ])
        );
    }
}

#[test]
fn recursive_matches_preserve_the_previous_direct_key_flag() {
    use Selector::{EmitKey, Key, Recursive};

    let input = br#"{"a":{"x":4},"b":{"inner":{"x":5}},"x":2}"#;
    let check = |path: &[Selector<'_>], expected: serde_json::Value| {
        let mut items = Vec::new();
        select_chunks([Chunk::Buffer(input)], path, |_, v| items.push(v)).unwrap();
        assert_eq!(json!(items), expected);
    };
    check(
        &[EmitKey, Recursive, Key("x")],
        json!([{"value":4,"key":"x"},{"value":5,"key":"x"}]),
    );
    check(&[Recursive, Recursive, Key("x")], json!([4]));
    check(&[Recursive, EmitKey], json!([{"x":4},{"inner":{"x":5}},2]));
}

// npm/npm-registry-fetch v20.0.1 test/stream.js "fetch.json.stream() with
// undefined path", jsonparse.js NUMBER3 and JSONStream.end.
#[test]
fn numeric_roots_need_a_delimiter_even_when_chunked() {
    for raw in ["1", "-3", "3.2", "2e3", "9007199254740993"] {
        let parts = raw.as_bytes().chunks(1).map(Chunk::Buffer);
        select_chunks(parts, &[], |_, _| panic!("unexpected root: {raw}")).unwrap();
    }
    for delimiter in [b" ", b"\t", b"\r", b"\n"] {
        let parts = [Chunk::Buffer(b"42"), Chunk::Buffer(delimiter)];
        let mut values = Vec::new();
        select_chunks(parts, &[], |_, v| values.push(v)).unwrap();
        assert_eq!(values, [json!(42)]);
    }
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js #onToken resets
// the root and counter after each document, even within the same write.
#[test]
fn successive_documents_restart_the_selector_path() {
    let raw = b"{\"items\":[1,2]}\n{\"items\":[3]}{\"items\":{\"x\":4}}";
    for size in [1, 7, raw.len()] {
        let chunks = || raw.chunks(size).map(Chunk::Buffer);
        let mut roots = Vec::new();
        select_chunks(chunks(), &[], |_, v| roots.push(v)).unwrap();
        let expected = json!([{"items":[1,2]}, {"items":[3]}, {"items":{"x":4}}]);
        assert_eq!(json!(roots), expected);

        let path = [Selector::Key("items"), Selector::EmitKey];
        let mut items = Vec::new();
        select_chunks(chunks(), &path, |_, v| items.push(v)).unwrap();
        assert_eq!(
            json!(items),
            json!([
                {"key":0,"value":1},
                {"key":1,"value":2},
                {"key":0,"value":3},
                {"key":"x","value":4}
            ])
        );
    }
}

#[test]
fn malformed_later_document_fails_without_replaying_values() {
    let chunks = [Chunk::Buffer(b"[1]\n[2]\n[3,")];
    let mut items = Vec::new();
    let err = select_chunks(chunks, &[Selector::Any], |_, v| items.push(v)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(items, [json!(1), json!(2), json!(3)]);
}

// npm/cli 7acc3775 jsonparse.js NUMBER3 only protects unsigned digit strings.
#[test]
fn signed_integers_round_as_numbers_even_across_chunks() {
    let chunks = [
        Chunk::Buffer(b"[-9007199254740991,-90071992547409"),
        Chunk::Buffer(b"93,{\"n\":-9007199254740995},9007199254740993]"),
    ];
    let mut items = Vec::new();
    select_chunks(chunks, &[Selector::Any], |_, v| items.push(v)).unwrap();
    let expected = json!([
        -9_007_199_254_740_991_i64,
        -9_007_199_254_740_992_i64,
        {"n": -9_007_199_254_740_996_i64},
        "9007199254740993"
    ]);
    assert_eq!(json!(items), expected);
}

// npm/cli 7acc3775 jsonparse.js NUMBER3, via npm-registry-fetch/lib/json-stream.js.
#[test]
fn integer_ids_keep_their_digits_in_roots_and_keyed_items() {
    let chunks = || {
        [
            Chunk::Buffer(br#"[90071992547409"#),
            Chunk::Buffer(br#"93,9007199254740994,{"ids":[18446744073709551615]}]"#),
        ]
    };
    let mut roots = Vec::new();
    select_chunks(chunks(), &[], |_, value| roots.push(value)).unwrap();
    let nested = json!({"ids":["18446744073709551615"]});
    let even = 9_007_199_254_740_994_u64;
    assert_eq!(roots, [json!(["9007199254740993", even, nested])]);

    let mut items = Vec::new();
    select_chunks(chunks(), &[Selector::EmitKey], |_, value| items.push(value)).unwrap();
    assert_eq!(
        json!(items),
        json!([
            {"value":"9007199254740993","key":0},
            {"value":even,"key":1},
            {"value":nested,"key":2}
        ])
    );
}
