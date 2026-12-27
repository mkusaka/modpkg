//! npm/cacache test/memoization.js and memoized operations in get.js and put.js.
use modpkg_cacache::{
    PutOptions, entry_index as index, memoization::Memo, put, put_stream, read, remove_content,
};
use serde_json::json;
use std::io::ErrorKind;

const KEY: &str = "my-test-key";
const CONTENT: &[u8] = b"foobarbaz";

#[test]
fn optional_memo_on_put() {
    for stream in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let mut memo = Memo::default();
        let opts = PutOptions {
            memo: Some(&mut memo),
            metadata: Some(json!({"foo":"bar"})),
            ..Default::default()
        };
        let digest = if stream {
            put_stream(cache, KEY, CONTENT, opts)
        } else {
            put(cache, KEY, CONTENT, opts)
        }
        .unwrap();
        assert_eq!(read(cache, &digest).unwrap(), CONTENT);
        let entry = index::info(cache, KEY).unwrap().unwrap();
        assert_eq!(entry["metadata"], json!({"foo":"bar"}));
        assert_eq!(entry["integrity"], digest.to_string());
        let result = memo.cached(cache, KEY).unwrap();
        assert_eq!(result.entry, entry);
        assert_eq!(result.data.as_ref(), CONTENT);
        assert_eq!(
            memo.cached_digest(cache, &digest).unwrap().as_ref(),
            CONTENT
        );
        assert!(memo.cached(&cache.join("meh"), KEY).is_none());
        assert!(memo.cached_digest(&cache.join("meh"), &digest).is_none());
        let mut other = Memo::default();
        assert!(other.cached(cache, KEY).is_none());
        assert!(other.cached_digest(cache, &digest).is_none());
        let mut previous = memo.clear();
        assert_eq!(previous.cached(cache, KEY).unwrap(), result);
        assert_eq!(
            previous.cached_digest(cache, &digest).unwrap().as_ref(),
            CONTENT
        );
        assert!(memo.cached(cache, KEY).is_none());
        assert!(memo.cached_digest(cache, &digest).is_none());
    }
}

#[test]
fn read_by_digest_and_key() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let mut memo = Memo::default();
    let digest = put(
        cache,
        KEY,
        CONTENT,
        PutOptions {
            metadata: Some(json!({"foo":"bar"})),
            ..Default::default()
        },
    )
    .unwrap();
    let entry = index::info(cache, KEY).unwrap().unwrap();
    assert_eq!(entry["metadata"], json!({"foo":"bar"}));
    assert_eq!(entry["size"], CONTENT.len());
    assert_eq!(entry["integrity"], digest.to_string());
    for _ in 0..2 {
        assert_eq!(index::get(cache, KEY).unwrap(), CONTENT);
        assert_eq!(read(cache, &digest).unwrap(), CONTENT);
        assert!(memo.cached(cache, KEY).is_none());
        assert!(memo.cached_digest(cache, &digest).is_none());
    }
    for _ in 0..2 {
        assert_eq!(memo.by_digest(cache, &digest).unwrap().as_ref(), CONTENT);
        assert!(memo.cached(cache, KEY).is_none());
        assert_eq!(
            memo.cached_digest(cache, &digest).unwrap().as_ref(),
            CONTENT
        );
    }
    memo.clear();
    for _ in 0..2 {
        let result = memo.get(cache, KEY).unwrap();
        assert_eq!(result.entry, entry);
        assert_eq!(result.data.as_ref(), CONTENT);
        assert_eq!(memo.cached(cache, KEY).unwrap(), result);
        assert_eq!(
            memo.cached_digest(cache, &digest).unwrap().as_ref(),
            CONTENT
        );
    }
    index::delete(cache, KEY, true).unwrap();
    remove_content(cache, &digest).unwrap();
    assert_eq!(memo.info(cache, KEY).unwrap(), Some(entry));
    assert_eq!(memo.get(cache, KEY).unwrap().data.as_ref(), CONTENT);
    assert_eq!(memo.by_digest(cache, &digest).unwrap().as_ref(), CONTENT);
    assert_eq!(
        index::get(cache, KEY).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        read(cache, &digest).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert!(memo.cached(cache, KEY).is_some());
    memo.clear();
    assert_eq!(
        memo.get(cache, KEY).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn a_failed_put_never_populates_memo() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let mut memo = Memo::default();
    let digest = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let opts = PutOptions {
        memo: Some(&mut memo),
        expected: Some(&digest),
        ..Default::default()
    };
    assert!(put_stream(cache, KEY, "bad".as_bytes(), opts).is_err());
    assert!(memo.cached(cache, KEY).is_none());
    assert!(memo.cached_digest(cache, &digest).is_none());
}
