//! cacache/lib/put.js. Publish index metadata only after the content digest
//! and byte count have been checked and the verified object is in place.
use crate::entry_index::{EntryOptions, insert};
use modpkg_ssri::{Integrity, IntegrityStream, StreamResult};
use std::{
    io::{self, Read, Write},
    path::Path,
};

#[derive(Default)]
pub struct PutOptions<'a> {
    pub expected: Option<&'a Integrity>,
    pub algorithms: &'a [&'a str],
    pub size: Option<u64>,
    pub metadata: Option<serde_json::Value>,
    pub memo: Option<&'a mut crate::memoization::Memo>,
    pub time: Option<u64>,
}

pub fn write_data(
    cache: &Path,
    data: &[u8],
    algorithms: &[&str],
    expected: Option<&Integrity>,
    size: Option<u64>,
) -> io::Result<StreamResult> {
    // cacache checks bulk lengths before initializing any hash algorithm.
    let found = data.len() as u64;
    if let Some(expected) = size
        && expected != found
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("EBADSIZE: expected {expected} bytes, got {found}"),
        ));
    }
    let default = ["sha512"];
    let algorithms = if algorithms.is_empty() {
        &default
    } else {
        algorithms
    };
    let mut stream = IntegrityStream::new(algorithms)?;
    stream.write_all(data)?;
    // The integrity to check can use a different algorithm than the
    // content addresses requested for publication.
    let external = expected.filter(|s| !algorithms.contains(&s.preferred().algorithm.as_str()));
    let mut result = stream.finish(if external.is_some() { None } else { expected }, None)?;
    if let Some(sri) = external {
        result.verified = Some(sri.check_data(data)?.clone());
    }
    // Compute all requested digests in one pass. Derive each path from the
    // computed digest, never from an unverified user-supplied string.
    if algorithms.len() == 1 {
        // The common single-address put already has its computed hash.
        // Avoid formatting and reparsing it before publication.
        crate::publish(cache, result.integrity.preferred(), data)?;
        return Ok(result);
    }
    for digest in result.integrity.to_string().split_whitespace() {
        let sri = Integrity::parse(digest)?;
        crate::publish(cache, sri.preferred(), data)?;
    }
    Ok(result)
}

fn index(
    cache: &Path,
    key: &str,
    options: PutOptions<'_>,
    result: StreamResult,
    data: Option<&[u8]>,
) -> io::Result<Integrity> {
    let entry = insert(
        cache,
        key,
        Some(&result.integrity.to_string()),
        EntryOptions {
            time: options.time,
            size: Some(result.size),
            metadata: options.metadata,
        },
    )?;
    if let (Some(memo), Some(item)) = (options.memo, entry) {
        if let Some(bytes) = data.filter(|bytes| bytes.len() <= crate::memoization::CAPACITY) {
            memo.remember(cache, &item, bytes.into());
        } else {
            memo.invalidate(cache, key);
        }
    }
    Ok(result.integrity)
}

pub fn put(cache: &Path, key: &str, data: &[u8], options: PutOptions<'_>) -> io::Result<Integrity> {
    let result = write_data(
        cache,
        data,
        options.algorithms,
        options.expected,
        options.size,
    )?;
    index(cache, key, options, result, Some(data))
}

// A successful stream must match its declared size. Avoid buffering a
// prefix of a known oversized entry that the LRU could never accept.
// Unknown lengths still use the running size check below.
fn memo_buffer(options: &PutOptions<'_>) -> Option<Vec<u8>> {
    let limit = crate::memoization::CAPACITY as u64;
    (options.memo.is_some() && options.size.is_none_or(|n| n <= limit)).then(Vec::new)
}

// npm/cli 7acc3775 cacache/lib/memoization.js maxSize, and
// npm/cacache test/content/write.js size mismatch before publication.
#[test]
fn oversized_streams_skip_buffering_but_still_validate_length() {
    let tmp = tempfile::tempdir().unwrap();
    let mut memo = crate::memoization::Memo::default();
    let mut options = PutOptions {
        memo: Some(&mut memo),
        ..Default::default()
    };
    assert!(memo_buffer(&options).is_some());
    let limit = crate::memoization::CAPACITY as u64;
    options.size = Some(limit);
    assert!(memo_buffer(&options).is_some());
    options.size = Some(limit + 1);
    assert!(memo_buffer(&options).is_none());
    let error = put_stream(tmp.path(), "key", &b"small"[..], options).unwrap_err();
    assert!(error.to_string().contains("EBADSIZE"));
    let item = crate::entry_index::info(tmp.path(), "key").unwrap();
    assert!(item.is_none());
}

pub fn put_stream(
    cache: &Path,
    key: &str,
    input: impl Read,
    options: PutOptions<'_>,
) -> io::Result<Integrity> {
    let mut data = memo_buffer(&options);
    let result = crate::content::write::write_stream_observed(
        cache,
        input,
        options.expected,
        options.size,
        options.algorithms,
        |chunk| {
            if let Some(bytes) = data.as_mut() {
                if bytes.len() + chunk.len() <= crate::memoization::CAPACITY {
                    bytes.extend_from_slice(chunk);
                } else {
                    data = None;
                }
            }
        },
    )?;
    index(cache, key, options, result, data.as_deref())
}
