//! Streaming JSON selection from npm-registry-fetch/lib/json-stream.js.
//! Decode only the selected subtrees, in source order. Parsing errors after
//! an item has been delivered fail the request without replaying that item.
use super::{Config, request_with};
use serde::de::{
    Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor,
};
use serde_json::Value;
use std::{fmt, io};

/// Parser failures remain distinguishable from transport and HTTP errors.
#[derive(Debug)]
pub struct JsonStreamError {
    summary: String,
    message: Option<String>,
}

impl JsonStreamError {
    pub fn new(error: impl fmt::Display) -> Self {
        Self {
            summary: error.to_string(),
            message: None,
        }
    }
    /// The upstream parser includes a character from the input in errors.
    /// Expose that separately from the safe, location-only Display text.
    pub fn message(&self) -> &str {
        self.message.as_deref().unwrap_or(&self.summary)
    }
    pub fn name(&self) -> &'static str {
        "JSONStreamError"
    }
}

impl fmt::Display for JsonStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary)
    }
}
impl std::error::Error for JsonStreamError {}

#[derive(Clone, Copy)]
pub enum Selector<'a> {
    Key(&'a str),
    Index(usize),
    Any,
    EmitKey,
    Recursive,
    /// An absent property name in a dynamically assembled selector.
    Undefined,
    Test(fn(&str) -> bool),
    /// Like a JS function selector, receive a numeric index or a string key.
    TestKey(fn(&Value) -> bool),
}

// Keep the string path for existing consumers, recording only array
// positions separately. Object keys like "0" must remain strings.
#[derive(Default)]
struct Keys {
    names: Vec<String>,
    indices: Vec<(usize, usize)>,
}

impl Keys {
    fn actual_path(&self) -> Vec<Value> {
        let mut path = Vec::with_capacity(self.names.len());
        let mut start = 0;
        for &(depth, index) in &self.indices {
            path.extend(self.names[start..depth].iter().cloned().map(Value::String));
            path.push(index.into());
            start = depth + 1;
        }
        path.extend(self.names[start..].iter().cloned().map(Value::String));
        path
    }
}

type Callback<'a> = dyn FnMut(&Keys, Value, Option<Value>) + 'a;
struct Selection<'a, 'b> {
    path: &'a [Selector<'a>],
    keys: &'a mut Keys,
    emit: &'a mut Callback<'b>,
    emit_key: bool,
}

impl Selection<'_, '_> {
    fn child(&self, index: Option<usize>) -> Option<(usize, bool)> {
        let name = self.keys.names.last()?;
        // JSONStream treats a falsy array element as recursive descent.
        // A falsy element *after* that marker instead stops the match.
        let recursive = matches!(
            self.path.first(),
            Some(Selector::Recursive | Selector::Undefined | Selector::Key(""))
        );
        let selector = self.path.get(usize::from(recursive))?;
        let matched = match selector {
            Selector::Undefined | Selector::Key("") => return None,
            Selector::Key(key) => key == name,
            Selector::Index(n) => Some(*n) == index,
            Selector::Any | Selector::EmitKey => true,
            Selector::Test(test) => test(name),
            Selector::TestKey(test) => match index {
                Some(i) => test(&Value::from(i)),
                None => test(&Value::String(name.clone())),
            },
            // In a dotted string path the second recursive marker is an object
            // and matches one child when tested by the first marker.
            Selector::Recursive => true,
        };
        if recursive {
            // The recursive branch consumes the next selector without
            // changing the key flag established by the last direct match.
            Some((if matched { 2 } else { 0 }, self.emit_key))
        } else if matched {
            Some((1, matches!(selector, Selector::EmitKey)))
        } else {
            None
        }
    }
}
struct Item<'a, 'b> {
    selection: Selection<'a, 'b>,
    index: Option<usize>,
}
impl<'de> DeserializeSeed<'de> for Item<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        let s = self.selection;
        let Some((skip, emit_key)) = s.child(self.index) else {
            return IgnoredAny::deserialize(d).map(|_| ());
        };
        if skip == s.path.len() {
            let value = Value::deserialize(d)?;
            if !value.is_null() {
                let key = emit_key.then(|| {
                    self.index
                        .map(Value::from)
                        .unwrap_or_else(|| Value::from(s.keys.names.last().unwrap().clone()))
                });
                (s.emit)(s.keys, value, key);
            }
            Ok(())
        } else {
            d.deserialize_any(Selection {
                path: &s.path[skip..],
                emit_key,
                ..s
            })
        }
    }
}
// Keep one buffer per active object. A registry document often has
// thousands of keys that are inspected but never emitted.
struct ObjectKey<'a>(&'a mut String);

impl<'de> DeserializeSeed<'de> for ObjectKey<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for ObjectKey<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object key")
    }

    fn visit_str<E>(self, value: &str) -> Result<(), E> {
        self.0.clear();
        self.0.push_str(value);
        Ok(())
    }
}

impl<'de> Visitor<'de> for Selection<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut key = String::new();
        // Typed numeric selectors never match object properties, even
        // when the property name is the same decimal string.
        if matches!(self.path.first(), Some(Selector::Index(_))) {
            while map.next_key_seed(ObjectKey(&mut key))?.is_some() {
                map.next_value::<IgnoredAny>()?;
            }
            return Ok(());
        }
        while map.next_key_seed(ObjectKey(&mut key))?.is_some() {
            // Skip unrelated object fields without moving the reusable
            // key buffer onto the callback path. Empty keys in selector
            // arrays have recursive semantics, so leave them to child().
            if let Some(Selector::Key(expected)) = self.path.first()
                && !expected.is_empty()
                && *expected != key
            {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            self.keys.names.push(key);
            map.next_value_seed(Item {
                index: None,
                selection: Selection {
                    path: self.path,
                    keys: self.keys,
                    emit: self.emit,
                    emit_key: self.emit_key,
                },
            })?;
            key = self.keys.names.pop().expect("object key just pushed");
        }
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        use std::fmt::Write;

        // Reuse the string key across siblings, even when the selector
        // skips most of a large array. Nested arrays have their own key.
        let target = match self.path.first() {
            Some(Selector::Index(i)) => Some(*i),
            Some(Selector::Key(key)) if !key.is_empty() => {
                // Non-numeric names cannot match an array. Consume the
                // values without formatting a callback path per element.
                let Ok(index) = key.parse::<usize>() else {
                    while seq.next_element::<IgnoredAny>()?.is_some() {}
                    return Ok(());
                };
                Some(index)
            }
            _ => None,
        };
        let mut name = String::new();
        for index in 0.. {
            // A fixed index cannot match other siblings. Keep consuming
            // the entire array so malformed tails still fail. child()
            // checks the original spelling, including keys like "01".
            if target.is_some_and(|i| i != index) {
                if seq.next_element::<IgnoredAny>()?.is_none() {
                    break;
                }
                continue;
            }
            name.clear();
            write!(name, "{index}").expect("writing to String cannot fail");
            self.keys.indices.push((self.keys.names.len(), index));
            self.keys.names.push(name);
            let next = seq.next_element_seed(Item {
                index: Some(index),
                selection: Selection {
                    path: self.path,
                    keys: self.keys,
                    emit: self.emit,
                    emit_key: self.emit_key,
                },
            })?;
            name = self.keys.names.pop().expect("array key just pushed");
            self.keys.indices.pop();
            if next.is_none() {
                break;
            }
        }
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
}

// ECMAScript enumerates canonical array indices before other keys.
// The maximum u32 is not an index, so it serves as the stable last rank.
fn property_order(name: &str) -> u32 {
    if !name.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || name.len() > 1 && name.starts_with('0')
    {
        u32::MAX
    } else {
        name.parse().unwrap_or(u32::MAX)
    }
}

// npm/cli 7acc3775 jsonparse.js NUMBER3 preserves a digit-only token as
// a string when Number(token).toString() changes its spelling. Limit this
// correction to integers whose exact digits serde_json retained.
fn normalize_selected(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(normalize_selected),
        Value::Object(map) => {
            // Reorder only completed subtrees, never the stream of
            // selected properties. Ordinary objects stay in place.
            let mut previous = 0;
            let mut sorted = true;
            for (name, child) in map.iter_mut() {
                let order = property_order(name);
                sorted &= order >= previous;
                previous = order;
                normalize_selected(child);
            }
            if !sorted {
                let mut entries: Vec<_> = std::mem::take(map).into_iter().collect();
                entries.sort_by_key(|(name, _)| property_order(name));
                map.extend(entries);
            }
        }
        Value::Number(number) => {
            if let Some(id) = number.as_u64().filter(|&n| n > (1_u64 << 53)) {
                let digits = id.to_string();
                if (id as f64).to_string() != digits {
                    *value = Value::String(digits);
                }
            } else if let Some(n) = number.as_i64().filter(|&n| n < -(1_i64 << 53)) {
                // A minus sign excludes the token from jsonparse's ID rule.
                // Preserve Number rounding even for exact serde_json integers.
                let rounded = n as f64;
                *value = rounded
                    .to_string()
                    .parse::<i64>()
                    .map_or_else(|_| Value::from(rounded), Value::from);
            }
        }
        _ => {}
    }
}

/// An empty selector slice requests the complete document.
pub fn select(
    raw: &str,
    c: &Config,
    path: &[Selector<'_>],
    emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    map_json(raw, c, path, |value, _| value, emit)
}

/// npm-registry-fetch mapJSON runs on non-null selected values before
/// emitKey wraps the result. A null result discards that match. Whole
/// documents bypass mapping, just as in JSONStream's onToken handler.
pub fn map_json(
    raw: &str,
    c: &Config,
    path: &[Selector<'_>],
    mut map: impl FnMut(Value, &[String]) -> Value,
    mut emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    request_with(raw, c, false, None, &super::GetOptions::default(), |body| {
        let reader = body.with_config().limit(256 * 1024 * 1024).reader();
        let adapt = |value, keys: &Keys| map(value, &keys.names);
        map_reader(reader, path, adapt, &mut emit, |_| 0)?;
        Ok(Some(()))
    })
    .map(|_| ())
}

/// A dynamically typed input must be a string. A byte buffer is a
/// separate input kind, even when it contains a partial UTF-8 character.
pub enum Chunk<'a> {
    Buffer(&'a [u8]),
    Value(&'a Value),
}

#[derive(Debug)]
pub struct ChunkTypeError;

impl ChunkTypeError {
    pub fn name(&self) -> &'static str {
        "TypeError"
    }
}

impl fmt::Display for ChunkTypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Can only parse JSON from string or buffer input")
    }
}

impl std::error::Error for ChunkTypeError {}

/// Pull one chunk at a time without concatenating or stringifying input.
/// Keep invalid input types distinct from malformed JSON documents.
pub fn select_chunks<'a>(
    chunks: impl IntoIterator<Item = Chunk<'a>>,
    path: &[Selector<'_>],
    emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    struct Reader<'a, I> {
        chunks: I,
        pending: &'a [u8],
        start: usize,
        next: usize,
    }

    impl<'a, I: Iterator<Item = Chunk<'a>>> io::Read for Reader<'a, I> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            while self.pending.is_empty() && !buf.is_empty() {
                self.pending = match self.chunks.next() {
                    Some(Chunk::Buffer(bytes)) => bytes,
                    Some(Chunk::Value(Value::String(text))) => text.as_bytes(),
                    Some(Chunk::Value(_)) => {
                        return Err(io::Error::new(io::ErrorKind::InvalidInput, ChunkTypeError));
                    }
                    None => return Ok(0),
                };
                // jsonparse.charError indexes the current write buffer.
                // A short internal read is not a new write.
                self.start = self.next;
                self.next = self.next.saturating_add(self.pending.len());
            }
            io::Read::read(&mut self.pending, buf)
        }
    }

    let reader = Reader {
        chunks: chunks.into_iter(),
        pending: &[],
        start: 0,
        next: 0,
    };
    map_reader(reader, path, |v, _| v, emit, |r| r.start)
}

/// Feed a streaming HTTP body or local reader through identical selection
/// logic. A failed reader remains an I/O failure, even after partial output.
pub fn select_reader(
    input: impl io::Read,
    path: &[Selector<'_>],
    emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    map_reader(input, path, |value, _| value, emit, |_| 0)
}

// npm/cli 7acc3775 npm-registry-fetch/lib/json-stream.js check()
// compares String(index) with a string selector without normalizing it.
#[test]
fn fixed_array_indices_keep_exact_spelling_and_numeric_callback_paths() {
    let input = b"[[0,1,2],[3,4,5]] [[6,7]]";
    for selector in [Selector::Index(1), Selector::Key("1")] {
        let mut rows = Vec::new();
        map_json_reader(
            input.as_slice(),
            &[Selector::Any, selector],
            |value, path| serde_json::json!([path, value]),
            |row| rows.push(row),
        )
        .unwrap();
        let expected = serde_json::json!([[[0, 1], 1], [[1, 1], 4], [[0, 1], 7]]);
        assert_eq!(Value::Array(rows), expected);
    }
    let path = [Selector::Any, Selector::Key("01")];
    select_reader(input.as_slice(), &path, |_, _| panic!("unexpected key")).unwrap();
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js check() distinguishes
// named properties from array indexes. Both still consume skipped input.
#[test]
fn incompatible_containers_skip_values_and_validate_their_tails() {
    for (selector, valid, malformed) in [
        (Selector::Key("name"), r#"[{"name":"nested"},2]"#, "[1,]"),
        (Selector::Index(0), r#"{"0":"value"}"#, r#"{"0":1,}"#),
    ] {
        let path = [selector];
        select_reader(valid.as_bytes(), &path, |_, _| panic!("unexpected match")).unwrap();
        let result = select_reader(malformed.as_bytes(), &path, |_, _| panic!("unexpected"));
        assert!(result.is_err());
    }
}

// npm/npm-registry-fetch v20.0.1 lib/json-stream.js #onValue gives
// mapJSON a completed JS object, but emits child selections as parsed.
#[test]
fn object_indices_are_ordered_only_inside_selected_subtrees() {
    let input = br#"{"row":{"name":"r","10":"x","2":"y","01":"z","sub":{"b":0,"2":10}}}"#;
    let expected = r#"{"2":"y","10":"x","name":"r","01":"z","sub":{"2":10,"b":0}}"#;
    let mut rows = Vec::new();
    map_json_reader(
        input.as_slice(),
        &[Selector::Key("row")],
        |row, _| {
            assert_eq!(row.to_string(), expected);
            row
        },
        |row| rows.push(row),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].to_string(), expected);

    let mut names = Vec::new();
    let children = [Selector::Key("row"), Selector::Any];
    select_reader(input.as_slice(), &children, |path, _| {
        names.push(path[1].clone());
    })
    .unwrap();
    assert_eq!(names, ["name", "10", "2", "01", "sub"]);
}

// npm-registry-fetch v20.0.1 lib/json-stream.js onValue processes
// each selected property as it arrives, even with repeated object keys.
#[test]
fn duplicate_selected_keys_survive_skipped_objects_and_arrays() {
    let input = br#"{"ignored":{"id":0},"id":1,"x":[1,2],"i\u0064":2}"#;
    let mut values = Vec::new();
    select_reader(input.as_slice(), &[Selector::Key("id")], |path, value| {
        assert_eq!(path, ["id"]);
        values.push(value);
    })
    .unwrap();
    assert_eq!(values, [Value::from(1), Value::from(2)]);
}

// npm/cli 7acc3775 npm-registry-fetch/lib/json-stream.js actualPath:
// decoded keys survive skipped siblings, nested objects and new roots.
#[test]
fn object_keys_reset_after_each_sibling_and_document() {
    let input = r#"{"long":{"id":1},"skip":{"ignored":2},"\u0061":{"id":3}}
        {"":{"id":4},"0":{"id":5}}"#;
    let mut paths = Vec::new();
    let selectors = [Selector::Any, Selector::Key("id")];
    select_reader(input.as_bytes(), &selectors, |path, value| {
        paths.push((path[0].clone(), value.as_u64().unwrap()));
        assert_eq!(path[1], "id");
    })
    .unwrap();
    let expected = [("long", 1), ("a", 3), ("", 4), ("0", 5)];
    assert_eq!(paths, expected.map(|(k, v)| (k.to_owned(), v)));
}

/// Stream mapJSON callbacks with the original JavaScript path types.
/// Array indices are numbers and object property names are strings.
/// As in JSONStream, mapping precedes wrapping a keyed selection.
pub fn map_json_reader(
    input: impl io::Read,
    path: &[Selector<'_>],
    mut map: impl FnMut(Value, Vec<Value>) -> Value,
    mut emit: impl FnMut(Value),
) -> io::Result<()> {
    let adapt = |value, keys: &Keys| map(value, keys.actual_path());
    map_reader(input, path, adapt, |_, value| emit(value), |_| 0)
}

fn map_reader<R: io::Read>(
    input: R,
    path: &[Selector<'_>],
    mut map: impl FnMut(Value, &Keys) -> Value,
    mut emit: impl FnMut(&[String], Value),
    chunk_start: impl FnOnce(&R) -> usize,
) -> io::Result<()> {
    // Keep only the leading literal to diagnose invalid true/false/null
    // tokens. BufReader avoids forcing the remainder of a stream into RAM.
    struct Prefix<'a, R> {
        inner: R,
        eof: &'a std::cell::Cell<bool>,
        head: [u8; 5],
        len: usize,
        offset: usize,
        has_more: bool,
    }
    impl<R: io::Read> io::Read for Prefix<'_, R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            if n == 0 && !buf.is_empty() {
                self.eof.set(true);
            }
            if self.len < self.head.len() || !self.has_more {
                for &byte in &buf[..n] {
                    let space = matches!(byte, b' ' | b'\r' | b'\n' | b'\t');
                    if self.len == 0 && space {
                        self.offset += 1;
                        continue;
                    }
                    self.has_more |= self.len != 0 && !space;
                    if self.len < self.head.len() {
                        self.head[self.len] = byte;
                        self.len += 1;
                    }
                    if self.has_more && self.len == self.head.len() {
                        break;
                    }
                }
            }
            Ok(n)
        }
    }
    let eof = std::cell::Cell::new(false);
    let mut input = Prefix {
        inner: input,
        eof: &eof,
        head: [0; 5],
        len: 0,
        offset: 0,
        has_more: false,
    };
    let mut de = serde_json::Deserializer::from_reader(io::BufReader::new(&mut input));
    let mut keys = Keys::default();
    let result = loop {
        let parse = if path.is_empty() {
            Value::deserialize(&mut de).map(|mut v| {
                // jsonparse finishes a number on its next delimiter. end()
                // does not synthesize one for a bare numeric document.
                if v.is_number() && eof.get() {
                    return;
                }
                normalize_selected(&mut v);
                // JSONStream's onToken only publishes a truthy document root.
                // A selected child, in contrast, can be false, zero or empty.
                if truthy(&v) {
                    emit(&[], v);
                }
            })
        } else {
            (&mut de).deserialize_any(Selection {
                path,
                keys: &mut keys,
                emit: &mut |keys, mut value, key| {
                    normalize_selected(&mut value);
                    let mut mapped = map(value, keys);
                    if mapped.is_null() {
                        return;
                    }
                    if let Some(key) = key {
                        // JSONStream wraps the result of mapJSON directly.
                        // Keep the emitted subtree and its field order intact.
                        let mut entry = serde_json::Map::with_capacity(2);
                        entry.insert("value".into(), mapped);
                        entry.insert("key".into(), key);
                        mapped = Value::Object(entry);
                    }
                    emit(&keys.names, mapped);
                },
                emit_key: false,
            })
        };
        if parse.is_err() {
            break parse;
        }
        // JSONStream starts a new document at each root boundary. In
        // serde_json, end() skips whitespace and peeks at the next byte.
        // Its only syntax error is trailing input, still available to
        // deserialize. A malformed next document fails the parse above.
        match de.end() {
            Err(err) if err.is_syntax() => continue,
            result => break result,
        }
    };
    // A selector stream with no tokens or only a container opener has no items.
    // Whole documents, partially read members and I/O failures stay strict.
    if !path.is_empty()
        && result.as_ref().is_err_and(serde_json::Error::is_eof)
        && (input.len == 0 || matches!(input.head[0], b'{' | b'['))
        && !input.has_more
    {
        return Ok(());
    }
    result.map_err(|err| {
        if err.is_io() {
            return io::Error::from(err);
        }
        let mut failure = JsonStreamError::new(format!(
            "EJSONPARSE: invalid registry JSON at line {}, column {}",
            err.line(),
            err.column()
        ));
        let head = &input.head[..input.len];
        // jsonparse charError quotes the offending byte as JSON. Keep
        // it out of Display, which may be used in transport diagnostics.
        if let Some(index) = invalid_literal_byte(head) {
            let pos = (input.offset + index).saturating_sub(chunk_start(&input.inner));
            let quoted = Value::String(char::from(head[index]).to_string());
            let message = format!("Unexpected {quoted} at position {pos} in state STOP");
            failure.message = Some(message);
        }
        io::Error::new(io::ErrorKind::InvalidData, failure)
    })
}

fn invalid_literal_byte(head: &[u8]) -> Option<usize> {
    let token: &[u8] = match *head.first()? {
        b't' => b"true",
        b'f' => b"false",
        b'n' => b"null",
        b'"' | b',' | b':' | b'[' | b']' | b'{' | b'}' => return None,
        // jsonparse enters NUMBER3 even for '<' in HTML responses. It
        // reports the delimiter after the invalid number, not the opener.
        // Only diagnose tokens already buffered. Never read more of a
        // failed response just to improve the error message.
        b'-' | b'0'..=b'9' | b';'..=b'?' => {
            let numeric = |b: u8| b.is_ascii_digit() || b".eE+-".contains(&b);
            let end = 1 + head[1..].iter().position(|&b| !numeric(b))?;
            let digits = std::str::from_utf8(&head[..end]).ok()?;
            return digits.parse::<f64>().is_err().then_some(end);
        }
        _ => return Some(0),
    };
    head.iter().zip(token).position(|(a, b)| a != b)
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn dot_path(path: &str) -> Vec<Selector<'_>> {
    path.split('.')
        .map(|s| match s {
            "*" => Selector::Any,
            "$*" => Selector::EmitKey,
            "" => Selector::Recursive,
            key => Selector::Key(key),
        })
        .collect()
}

/// JSONStream interprets wildcard strings only in dotted paths. Arrays
/// preserve literal keys, including "*" and "$*", and use true for a wildcard.
pub fn selectors_from_json(path: &Value) -> Vec<Selector<'_>> {
    match path {
        Value::String(s) => dot_path(s),
        Value::Array(keys) => keys
            .iter()
            .map(|key| match key {
                Value::String(s) => Selector::Key(s),
                _ if !truthy(key) => Selector::Undefined,
                Value::Number(_) => Selector::Test(|_| false),
                _ if key.get("recurse").is_some_and(truthy) => Selector::Recursive,
                _ if key.get("emitKey").is_some_and(truthy) => Selector::EmitKey,
                _ => Selector::Any,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Dot paths support wildcards, keyed entries and recursive descent.
pub fn stream(
    raw: &str,
    c: &Config,
    path: Option<&str>,
    emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    let selectors = path.map(dot_path).unwrap_or_default();
    select(raw, c, &selectors, emit)
}

/// Map emitted items, including any key wrapper. Use map_json to transform
/// the original value before wrapping. Returning None discards the match.
pub fn filter_map<T>(
    raw: &str,
    c: &Config,
    path: Option<&str>,
    mut map: impl FnMut(Value, &[String]) -> Option<T>,
    mut emit: impl FnMut(T),
) -> io::Result<()> {
    stream(raw, c, path, |keys, value| {
        if let Some(mapped) = map(value, keys) {
            emit(mapped)
        }
    })
}

/// Prepare the request before compression and stream matching response values.
/// A rejected producer never opens a connection or emits a partial result.
pub fn post(
    raw: &str,
    c: &Config,
    prepare: impl FnOnce() -> io::Result<Vec<u8>>,
    gzip: bool,
    path: &[Selector<'_>],
    emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    use super::Submission;
    let bytes = prepare()?;
    let mut input = bytes.as_slice();
    let method = if gzip {
        Submission::Stream(&mut input, "application/json", true)
    } else {
        Submission::Post(&bytes, "application/json")
    };
    let mut body = super::submit_body(raw, c, method, None)?;
    let reader = body.with_config().limit(64 * 1024 * 1024).reader();
    select_reader(reader, path, emit)
}
