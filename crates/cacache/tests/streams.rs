//! npm/cacache content, get, memoization and utility tests. Rust readers
//! expose metadata for the lifetime of the stream instead of EventEmitter.
use modpkg_cacache::{
    PutOptions, entry_index as index, memoization::Memo, put, remove_all, stream, stream_by_digest,
    util::tmp_name, write_stream,
};
use serde_json::json;
use std::{
    fs,
    io::{ErrorKind, Read, Write},
};
const KEY: &str = "my-test-key";
const CONTENT: &[u8] = b"foobarbaz";

#[test]
fn metadata_and_memoization() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let sri = put(
        cache,
        KEY,
        CONTENT,
        PutOptions {
            metadata: Some(json!({"foo":"bar"})),
            ..Default::default()
        },
    )
    .unwrap();
    let mut memo = Memo::default();
    let mut other = Memo::default();
    let mut data = vec![];
    stream(cache, KEY, None)
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    assert_eq!(data, CONTENT);
    assert!(memo.cached(cache, KEY).is_none());
    assert!(memo.cached_digest(cache, &sri).is_none());
    data.clear();
    stream_by_digest(cache, &sri, Some(&mut memo))
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    assert_eq!(data, CONTENT);
    assert!(memo.cached(cache, KEY).is_none());
    assert_eq!(&*memo.cached_digest(cache, &sri).unwrap(), CONTENT);
    assert!(memo.cached_digest(&cache.join("other"), &sri).is_none());
    memo.clear();
    let entry = index::info(cache, KEY).unwrap().unwrap();
    {
        let mut reader = stream(cache, KEY, Some(&mut memo)).unwrap();
        let check = |item: &serde_json::Value| {
            assert_eq!(item["integrity"], sri.to_string());
            assert_eq!(item["metadata"], json!({"foo":"bar"}));
            assert_eq!(item["size"], CONTENT.len());
        };
        check(reader.entry().unwrap());
        data.clear();
        reader.read_to_end(&mut data).unwrap();
        check(reader.entry().unwrap());
        assert_eq!(data, CONTENT);
    }
    assert_eq!(memo.cached(cache, KEY).unwrap().entry, entry);
    assert_eq!(&*memo.cached(cache, KEY).unwrap().data, CONTENT);
    assert_eq!(&*memo.cached_digest(cache, &sri).unwrap(), CONTENT);
    assert!(memo.cached(&cache.join("other"), KEY).is_none());
    assert!(other.cached(cache, KEY).is_none());
    assert!(other.cached_digest(cache, &sri).is_none());
    remove_all(cache).unwrap();
    data.clear();
    stream(cache, KEY, Some(&mut memo))
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    assert_eq!(data, CONTENT);
    data.clear();
    stream_by_digest(cache, &sri, Some(&mut memo))
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    assert_eq!(data, CONTENT);
    memo.clear();
    assert!(memo.cached(cache, KEY).is_none());
    assert!(memo.cached_digest(cache, &sri).is_none());
}
#[test]
fn abandoned_or_corrupt_stream_never_memoized() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let sri = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let mut memo = Memo::default();
    let mut first = [0u8; 1];
    stream(cache, KEY, Some(&mut memo))
        .unwrap()
        .read_exact(&mut first)
        .unwrap();
    assert!(memo.cached(cache, KEY).is_none());
    let record = index::info(cache, KEY).unwrap().unwrap();
    fs::write(record["path"].as_str().unwrap(), b"incorrect").unwrap();
    {
        let mut reader = stream(cache, KEY, Some(&mut memo)).unwrap();
        assert!(
            reader
                .read_to_end(&mut Vec::new())
                .unwrap_err()
                .to_string()
                .contains("EINTEGRITY")
        );
        assert!(reader.read(&mut first).is_err());
    }
    assert!(memo.cached(cache, KEY).is_none());
    assert!(memo.cached_digest(cache, &sri).is_none());
}
#[test]
fn eof_remains_final_after_append() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    put(cache, KEY, CONTENT, Default::default()).unwrap();
    let mut reader = stream(cache, KEY, None).unwrap();
    let path = reader.entry().unwrap()["path"].as_str().unwrap().to_owned();
    let mut out = vec![];
    reader.read_to_end(&mut out).unwrap();
    assert_eq!(out, CONTENT);
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(b"bad")
        .unwrap();
    assert_eq!(reader.read(&mut [0]).unwrap(), 0);
}
#[test]
fn invalid_integrities() {
    let d = tempfile::tempdir().unwrap();
    for invalid in ["sha1-deadbeef", "sha1-deadbeef sha1-13371337"] {
        let entry = json!({"integrity":invalid});
        assert_eq!(
            index::read_entry(d.path(), &entry).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
}
#[test]
fn failed_content_move() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let sri = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let item = index::info(cache, KEY).unwrap().unwrap();
    let path = item["path"].as_str().unwrap();
    fs::remove_file(path).unwrap();
    fs::create_dir(path).unwrap();
    assert!(write_stream(cache, CONTENT, Some(&sri), None).is_err());
    assert_eq!(fs::read_dir(cache.join("tmp")).unwrap().count(), 0);
}
#[test]
fn failed_compaction_cleans_temporary_file() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let bucket = index::bucket_path(cache, KEY).unwrap();
    for rev in [1, 2, 2, 1] {
        put(
            cache,
            KEY,
            CONTENT,
            PutOptions {
                metadata: Some(json!({"rev":rev})),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let result = index::compact(
        cache,
        KEY,
        |a, b| {
            if bucket.is_file() {
                fs::remove_file(&bucket).unwrap();
                fs::create_dir(&bucket).unwrap();
            }
            a["metadata"]["rev"] == b["metadata"]["rev"]
        },
        None,
    );
    assert!(result.is_err());
    assert_eq!(fs::read_dir(cache.join("tmp")).unwrap().count(), 0);
}
#[test]
fn names_in_tmp() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let plain = tmp_name(root, "").unwrap();
    let prefixed = tmp_name(root, "my-prefix").unwrap();
    for p in [&plain, &prefixed] {
        assert_eq!(p.parent().unwrap(), root.join("tmp"));
        assert!(!p.exists());
    }
    assert!(
        prefixed
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("my-prefix-")
    );
    assert!(tmp_name(root, "../escape").is_err());
}
#[test]
fn external_integrity_stream() {
    use modpkg_ssri::IntegrityStream;
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let fresh = || IntegrityStream::new(&["sha512"]).unwrap();
    let mut reference = fresh();
    reference.write_all(CONTENT).unwrap();
    let reference = reference.finish(None, None).unwrap();
    let result = modpkg_cacache::write_with_stream(cache, CONTENT, fresh()).unwrap();
    assert_eq!(result.integrity, reference.integrity);
    assert_eq!(result.size, reference.size);
    assert_eq!(result.size, CONTENT.len() as u64);
    assert_eq!(
        modpkg_cacache::read(cache, &reference.integrity).unwrap(),
        CONTENT
    );
    let mut seeded = fresh();
    seeded.write_all(b"prefix").unwrap();
    assert!(modpkg_cacache::write_with_stream(cache, CONTENT, seeded).is_err());
}

// The upstream registration has a title but no test body. Exercise the
// algorithm component of both the cache key and the projected content path.
#[test]
fn identical_digest_text_with_distinct_algorithms() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path();
    for alg in ["sha1", "sha256"] {
        let id = format!("{alg}-deadbeef");
        index::insert(cache, alg, Some(&id), Default::default()).unwrap();
    }
    let paths = ["sha1", "sha256"].map(|alg| {
        let info = index::info(cache, alg).unwrap().unwrap();
        assert_eq!(info["integrity"], format!("{alg}-deadbeef"));
        let path = std::path::PathBuf::from(info["path"].as_str().unwrap());
        assert!(path.starts_with(cache.join("content-v2").join(alg)));
        assert!(index::get(cache, alg).is_err());
        path
    });
    assert_eq!(paths[0].file_name(), paths[1].file_name());
    assert_ne!(paths[0], paths[1]);
}
