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
        // npm/cacache v21.0.1 test/memoization.js, "can fetch data by key"
        // and "can fetch data by digest": cache namespaces use the original string.
        for suffix in ["meh", "/", "/."] {
            let mut name = cache.as_os_str().to_owned();
            name.push(suffix);
            let alias = std::path::PathBuf::from(name);
            assert_ne!(alias.as_os_str(), cache.as_os_str());
            assert!(memo.cached(&alias, KEY).is_none());
            assert!(memo.cached_digest(&alias, &digest).is_none());
        }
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

// npm/cacache v21.0.1 test/get.js "get.byDigest with memoization" and
// "get with memoization". Size applies to cold reads only.
#[test]
fn bulk_size_failure_does_not_populate_either_memo_namespace() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let digest = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let mut memo = Memo::default();
    let bad = Some(CONTENT.len() as u64 + 1);
    let direct = index::get_with_size(cache, KEY, bad).unwrap_err();
    let keyed = memo.get_with_size(cache, KEY, bad).unwrap_err();
    let hashed = memo.by_digest_with_size(cache, &digest, bad).unwrap_err();
    for error in [direct, keyed, hashed] {
        assert!(error.to_string().starts_with("EBADSIZE"));
    }
    assert!(memo.cached(cache, KEY).is_none());
    assert!(memo.cached_digest(cache, &digest).is_none());

    let data = memo.by_digest_with_size(cache, &digest, Some(0)).unwrap();
    assert_eq!(data.as_ref(), CONTENT);
    assert_eq!(memo.by_digest_with_size(cache, &digest, bad).unwrap(), data);
    assert!(memo.cached(cache, KEY).is_none());
    let record = memo.get_with_size(cache, KEY, Some(0)).unwrap();
    assert_eq!(record.entry["size"], CONTENT.len());
    assert_eq!(record.data, data);
    assert_eq!(memo.get_with_size(cache, KEY, bad).unwrap(), record);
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

// npm/cacache v21.0.1 test/memoization.js, "accepts optional injected cache".
#[test]
fn a_distinct_cache_spelling_reads_newly_published_content() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let other = cache.join("");
    let mut memo = Memo::default();
    let original = put(
        cache,
        KEY,
        CONTENT,
        PutOptions {
            memo: Some(&mut memo),
            ..Default::default()
        },
    )
    .unwrap();
    let latest = put(cache, KEY, b"updated", PutOptions::default()).unwrap();
    assert_eq!(memo.get(&other, KEY).unwrap().data.as_ref(), b"updated");
    assert_eq!(memo.get(cache, KEY).unwrap().data.as_ref(), CONTENT);
    assert!(memo.cached_digest(&other, &original).is_none());
    assert!(memo.cached_digest(cache, &latest).is_none());
    let mut old = memo.clear();
    assert!(memo.cached(&other, KEY).is_none());
    assert!(old.cached_digest(&other, &latest).is_some());
    assert!(old.cached_digest(cache, &original).is_some());
}
