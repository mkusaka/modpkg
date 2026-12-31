//! Streaming JSON selection from npm-registry-fetch/lib/json-stream.js.
//! Decode only the selected subtrees, in source order. Parsing errors after
//! an item has been delivered fail the request without replaying that item.
use super::{Config, request_with};
use serde::de::{
    Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor,
};
use serde_json::{Value, json};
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
}

type Callback<'a> = dyn FnMut(&[String], Value) + 'a;
struct Selection<'a, 'b> {
    path: &'a [Selector<'a>],
    keyed: bool,
    keys: &'a mut Vec<String>,
    emit: &'a mut Callback<'b>,
}

impl Selection<'_, '_> {
    fn child(&self, index: Option<usize>) -> Option<(usize, bool)> {
        let name = self.keys.last()?;
        let start = self
            .path
            .iter()
            .take_while(|s| matches!(s, Selector::Recursive))
            .count();
        let selector = self.path.get(start)?;
        let matched = match selector {
            Selector::Key(key) => key == name,
            Selector::Index(n) => Some(*n) == index,
            Selector::Any | Selector::EmitKey => true,
            Selector::Test(test) => test(name),
            Selector::Undefined => return None,
            Selector::Recursive => unreachable!(),
        };
        if matched {
            // Upstream only changes emitKey for a direct match. A recursive
            // descent consumes its next selector but retains the prior mode.
            let keyed = if start == 0 {
                matches!(selector, Selector::EmitKey)
            } else {
                self.keyed
            };
            Some((start + 1, keyed))
        } else if start > 0 {
            Some((0, self.keyed))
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
            let mut value = Value::deserialize(d)?;
            if !value.is_null() {
                if emit_key {
                    let key = self
                        .index
                        .map(Value::from)
                        .unwrap_or_else(|| Value::from(s.keys.last().unwrap().clone()));
                    // JSONStream constructs { value: data } before adding key.
                    value = json!({"value":value,"key":key});
                }
                (s.emit)(s.keys, value);
            }
            Ok(())
        } else {
            d.deserialize_any(Selection {
                path: &s.path[skip..],
                keyed: emit_key,
                ..s
            })
        }
    }
}
impl<'de> Visitor<'de> for Selection<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            self.keys.push(key);
            map.next_value_seed(Item {
                index: None,
                selection: Selection {
                    path: self.path,
                    keyed: self.keyed,
                    keys: self.keys,
                    emit: self.emit,
                },
            })?;
            self.keys.pop();
        }
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        for index in 0.. {
            self.keys.push(index.to_string());
            let next = seq.next_element_seed(Item {
                index: Some(index),
                selection: Selection {
                    path: self.path,
                    keyed: self.keyed,
                    keys: self.keys,
                    emit: self.emit,
                },
            })?;
            self.keys.pop();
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

/// An empty selector slice requests the complete document.
pub fn select(
    raw: &str,
    c: &Config,
    path: &[Selector<'_>],
    mut emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    request_with(raw, c, false, None, &super::GetOptions::default(), |body| {
        let reader = body.with_config().limit(256 * 1024 * 1024).reader();
        select_reader(reader, path, &mut emit)?;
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
            }
            io::Read::read(&mut self.pending, buf)
        }
    }

    let reader = Reader {
        chunks: chunks.into_iter(),
        pending: &[],
    };
    select_reader(reader, path, emit)
}

/// Feed a streaming HTTP body or local reader through identical selection
/// logic. A failed reader remains an I/O failure, even after partial output.
pub fn select_reader(
    input: impl io::Read,
    path: &[Selector<'_>],
    mut emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    // Keep only the leading literal to diagnose invalid true/false/null
    // tokens. BufReader avoids forcing the remainder of a stream into RAM.
    struct Prefix<'a, R> {
        inner: R,
        eof: &'a std::cell::Cell<bool>,
        head: [u8; 5],
        len: usize,
        first: Option<u8>,
        has_more: bool,
    }
    impl<R: io::Read> io::Read for Prefix<'_, R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            if n == 0 && !buf.is_empty() {
                self.eof.set(true);
            }
            let keep = n.min(self.head.len() - self.len);
            self.head[self.len..self.len + keep].copy_from_slice(&buf[..keep]);
            self.len += keep;
            if !self.has_more {
                for &byte in &buf[..n] {
                    if matches!(byte, b' ' | b'\r' | b'\n' | b'\t') {
                        continue;
                    }
                    if self.first.replace(byte).is_some() {
                        self.has_more = true;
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
        first: None,
        has_more: false,
    };
    let mut de = serde_json::Deserializer::from_reader(io::BufReader::new(&mut input));
    let result = if path.is_empty() {
        // JSONStream resets after each root and emits only truthy roots.
        // jsonparse finishes a number when it sees the following delimiter,
        // not at EOF. The ordinary single-document registry API is unrelated.
        de.into_iter::<Value>().try_for_each(|item| {
            let value = item?;
            let emit_root = match &value {
                Value::Null | Value::Bool(false) => false,
                Value::Number(n) => n.as_f64() != Some(0.0) && !eof.get(),
                Value::String(s) => !s.is_empty(),
                _ => true,
            };
            if emit_root {
                emit(&[], value);
            }
            Ok(())
        })
    } else {
        (&mut de)
            .deserialize_any(Selection {
                path,
                keyed: false,
                keys: &mut Vec::new(),
                emit: &mut emit,
            })
            .and_then(|_| de.end())
    };
    // A selector stream has no items when it ends at a container opener.
    // Whole documents, partially read members and I/O failures stay strict.
    if !path.is_empty()
        && result.as_ref().is_err_and(serde_json::Error::is_eof)
        && matches!(input.first, Some(b'{' | b'['))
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
        let pos = err.column().saturating_sub(1);
        if err.line() == 1
            && pos > 0
            && pos < head.len()
            && [b"true".as_slice(), b"false", b"null"].iter().any(|word| {
                word.starts_with(&head[..pos])
                    && word.get(pos).is_some_and(|byte| *byte != head[pos])
            })
        {
            failure.message = Some(format!(
                "Unexpected {:?} at position {pos} in state STOP",
                char::from(head[pos]).to_string()
            ));
        }
        io::Error::new(io::ErrorKind::InvalidData, failure)
    })
}

/// Dot paths support wildcards, keyed entries and recursive descent.
pub fn stream(
    raw: &str,
    c: &Config,
    path: Option<&str>,
    emit: impl FnMut(&[String], Value),
) -> io::Result<()> {
    let selectors: Vec<_> = path
        .into_iter()
        .flat_map(|p| p.split('.'))
        .map(|s| match s {
            "*" => Selector::Any,
            "$*" => Selector::EmitKey,
            "" => Selector::Recursive,
            key => Selector::Key(key),
        })
        .collect();
    select(raw, c, &selectors, emit)
}

/// Map each match before forwarding it. Returning None discards the match.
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
