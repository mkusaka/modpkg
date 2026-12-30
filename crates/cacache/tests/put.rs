//! npm/cacache test/put.js, get.js, rm.js, content/write.js and content/read.js.
use modpkg_cacache::{
    PutOptions, copy, entry_index as index, put, put_stream, read, write_data, write_stream,
};
use modpkg_ssri::{Integrity, from_data};
use serde_json::json;
use std::{fs, io::ErrorKind};
const KEY: &str = "my-test-key";
const CONTENT: &[u8] = b"foobarbaz";
fn sri(data: &[u8], algorithm: &str) -> Integrity {
    Integrity::parse(&from_data(data, algorithm).unwrap().to_string()).unwrap()
}
#[test]
fn bulk_and_stream_round_trip() {
    for stream in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let options = PutOptions {
            metadata: Some(json!({"foo":"bar"})),
            ..Default::default()
        };
        let result = if stream {
            put_stream(cache, KEY, CONTENT, options)
        } else {
            put(cache, KEY, CONTENT, options)
        }
        .unwrap();
        assert_eq!(result.to_string(), sri(CONTENT, "sha512").to_string());
        let tag = fs::read_to_string(cache.join("CACHEDIR.TAG")).unwrap();
        assert!(tag.starts_with("Signature: 8a477f597d28d172789f06886806bc55\n"));
        let item = index::info(cache, KEY).unwrap().unwrap();
        assert_eq!(item["key"], KEY);
        assert_eq!(item["integrity"], result.to_string());
        assert_eq!(item["size"], 9);
        assert_eq!(item["metadata"], json!({"foo":"bar"}));
        assert_eq!(fs::read(item["path"].as_str().unwrap()).unwrap(), CONTENT);
        assert_eq!(index::get(cache, KEY).unwrap(), CONTENT);
        assert_eq!(read(cache, &result).unwrap(), CONTENT);
        let dest = cache.join("copymehere");
        assert_eq!(index::copy(cache, KEY, &dest).unwrap(), item);
        assert_eq!(fs::read(&dest).unwrap(), CONTENT);
        fs::remove_file(&dest).unwrap();
        copy(cache, &result, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), CONTENT);
        index::delete(cache, KEY, false).unwrap();
        assert!(index::info(cache, KEY).unwrap().is_none());
        assert_eq!(
            index::get(cache, KEY).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            index::copy(cache, KEY, &dest).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(read(cache, &result).unwrap(), CONTENT);
    }
}

// npm/cacache v21.0.1 test/get.js "get.copy with fs.copyfile" and
// "get.copy will throw ENOENT if not found".
#[test]
fn copy_by_key_returns_only_basic_metadata() {
    use modpkg_cacache::copy_by_key;

    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let dest = cache.join("copymehere");
    let error = copy_by_key(cache, KEY, &dest).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!dest.exists());
    for metadata in [None, Some(json!({"foo":"bar"}))] {
        let options = PutOptions {
            metadata: metadata.clone(),
            ..Default::default()
        };
        let pin = put(cache, KEY, CONTENT, options).unwrap().to_string();
        let report = copy_by_key(cache, KEY, &dest).unwrap();
        let expected = if let Some(value) = metadata {
            json!({"metadata":value,"size":9,"integrity":pin})
        } else {
            json!({"size":9,"integrity":pin})
        };
        assert_eq!(report.to_string(), expected.to_string());
        assert_eq!(fs::read(&dest).unwrap(), CONTENT);
    }
}

// npm/cacache v21.0.1 lib/content/write.js write(), bulk counterpart
// of test/content/write.js "errors if input size does not match expected".
#[test]
fn bulk_length_is_checked_before_algorithm_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    for size in [1, 5] {
        let error = write_data(cache, b"foo", &["unsupported"], None, Some(size)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(
            error.to_string(),
            format!("EBADSIZE: expected {size} bytes, got 3")
        );
    }
    assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
}

#[test]
fn failed_verification_never_inserts() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let bad = sri(b"incorrect", "sha1");
    for stream in [false, true] {
        for (size, expected, code) in [
            (Some(2), None, "EBADSIZE"),
            (None, Some(&bad), "EINTEGRITY"),
        ] {
            let options = PutOptions {
                size,
                expected,
                ..Default::default()
            };
            let result = if stream {
                put_stream(cache, KEY, CONTENT, options)
            } else {
                put(cache, KEY, CONTENT, options)
            };
            assert!(result.unwrap_err().to_string().contains(code));
            assert!(index::find(cache, KEY).unwrap().is_none());
            assert!(!cache.join("content-v2").exists());
        }
    }
    assert_eq!(fs::read_dir(cache.join("tmp")).unwrap().count(), 0);
}

#[test]
fn concurrent_identical_puts() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let keys = [KEY, "my-test-key2"];
    std::thread::scope(|s| {
        for i in 0..12 {
            s.spawn(move || {
                put(cache, keys[i % 2], CONTENT, Default::default()).unwrap();
            });
        }
    });
    for key in keys {
        assert_eq!(index::get(cache, key).unwrap(), CONTENT);
        assert_eq!(
            index::bucket_entries(&index::bucket_path(cache, key).unwrap())
                .unwrap()
                .len(),
            6
        );
    }
    assert!(
        fs::read_dir(cache.join("tmp"))
            .map_or_else(|e| e.kind() == ErrorKind::NotFound, |dir| dir.count() == 0)
    );
}

#[test]
fn multiple_algorithms_and_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let data = b"multiple algorithms!";
    let result = write_data(cache, data, &["sha512", "sha1"], None, None).unwrap();
    for algorithm in ["sha1", "sha512"] {
        let expected = sri(data, algorithm);
        assert!(result.integrity.to_string().contains(&expected.to_string()));
        assert_eq!(read(cache, &expected).unwrap(), data);
    }
    let default = write_data(cache, CONTENT, &[], None, None).unwrap();
    assert_eq!(
        default.integrity.to_string(),
        sri(CONTENT, "sha512").to_string()
    );
    assert_eq!(read(cache, &default.integrity).unwrap(), CONTENT);
}

// npm/cacache v21.0.1 lib/content/write.js publishes only the addresses
// computed from opts.algorithms, independently of opts.integrity.
#[test]
fn one_requested_algorithm_publishes_only_its_own_address() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let expected = sri(CONTENT, "sha512");
    for algorithm in ["sha256", "sha384"] {
        let result = write_data(cache, CONTENT, &[algorithm], Some(&expected), Some(9)).unwrap();
        let address = sri(CONTENT, algorithm);
        assert_eq!(result.integrity, address);
        assert_eq!(read(cache, &address).unwrap(), CONTENT);
    }
    let content = modpkg_cacache::has_content(cache, &expected).unwrap();
    assert!(content.is_none());
}

#[test]
fn stream_size() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    for data in [&CONTENT[3..], b"foobarbazquux"] {
        let error = write_stream(cache, data, None, Some(9)).unwrap_err();
        assert!(error.to_string().contains("EBADSIZE"));
    }
    let result = write_stream(cache, CONTENT, None, Some(9)).unwrap();
    assert_eq!(
        result.integrity.to_string(),
        sri(CONTENT, "sha512").to_string()
    );
    assert_eq!(read(cache, &result.integrity).unwrap(), CONTENT);
}

#[test]
fn verified_copy_preserves_existing_destination_on_error() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let dest = cache.join("target");
    fs::write(&dest, "old").unwrap();
    let digest = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let item = index::info(cache, KEY).unwrap().unwrap();
    let path = item["path"].as_str().unwrap();
    for (bad, code) in [("oops", "EBADSIZE"), ("foobarbAx", "EINTEGRITY")] {
        fs::write(path, bad).unwrap();
        assert!(
            index::copy(cache, KEY, &dest)
                .unwrap_err()
                .to_string()
                .contains(code)
        );
        assert!(
            index::get(cache, KEY)
                .unwrap_err()
                .to_string()
                .contains(code)
        );
        assert_eq!(fs::read(&dest).unwrap(), b"old");
    }
    assert!(
        read(cache, &digest)
            .unwrap_err()
            .to_string()
            .contains("EINTEGRITY")
    );
}

#[test]
fn remove_only_selected_content() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let digest = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let original = index::info(cache, KEY).unwrap().unwrap();
    let path = std::path::Path::new(original["path"].as_str().unwrap());
    assert!(path.is_file());
    assert!(modpkg_cacache::remove_content(cache, &digest).unwrap());
    assert_eq!(path.metadata().unwrap_err().kind(), ErrorKind::NotFound);
    assert!(!modpkg_cacache::remove_content(cache, &digest).unwrap());
    assert_eq!(
        index::get(cache, KEY).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(index::info(cache, KEY).unwrap().unwrap(), original);
}

#[test]
fn open_content_can_be_written_again() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let digest = put(cache, KEY, CONTENT, Default::default()).unwrap();
    let item = index::info(cache, KEY).unwrap().unwrap();
    let path = item["path"].as_str().unwrap();
    let _open = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let result = write_stream(cache, CONTENT, None, None).unwrap();
    assert_eq!(result.integrity, digest);
    assert_eq!(fs::read(path).unwrap(), CONTENT);
}

#[test]
fn bulk_write_error_cleans_up() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    fs::write(cache.join("content-v2"), "oh no a file").unwrap();
    assert!(write_data(cache, CONTENT, &[], None, None).is_err());
    assert!(
        fs::read_dir(cache.join("tmp"))
            .map_or_else(|e| e.kind() == ErrorKind::NotFound, |dir| dir.count() == 0)
    );
}

#[test]
fn stream_and_bulk_read_alternate_algorithm() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let dest = cache.join("copied");
    for algorithm in ["sha384", "sha512"] {
        let digest = sri(CONTENT, algorithm);
        assert_eq!(
            copy(cache, &digest, &dest).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert!(!dest.exists());
        assert_eq!(
            read(cache, &digest).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        modpkg_cacache::write(cache, &digest, CONTENT).unwrap();
        copy(cache, &digest, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), CONTENT);
        assert_eq!(read(cache, &digest).unwrap(), CONTENT);
        fs::remove_file(&dest).unwrap();
    }
}

#[test]
fn verify_preserves_multiple_stream_hashes_and_timestamp() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let data = &b"CONTENT!"[..];
    let digest = put_stream(
        cache,
        "test",
        data,
        PutOptions {
            algorithms: &["sha256"],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(digest, sri(data, "sha256"));
    let merged = put_stream(
        cache,
        "test",
        data,
        PutOptions {
            expected: Some(&digest),
            time: Some(1234),
            ..Default::default()
        },
    )
    .unwrap();
    let before = index::info(cache, "test").unwrap().unwrap();
    assert_eq!(before["time"], 1234);
    modpkg_cacache::verify(cache).unwrap();
    let after = index::info(cache, "test").unwrap().unwrap();
    assert_eq!(before, after);
    assert_eq!(after["integrity"], merged.to_string());
    assert!(
        merged
            .to_string()
            .contains(&sri(data, "sha512").to_string())
    );
    assert!(merged.to_string().contains(&digest.to_string()));
    assert_eq!(index::get(cache, "test").unwrap(), data);
    assert_eq!(read(cache, &digest).unwrap(), data);
}

#[test]
fn bulk_verification_algorithm_is_independent_of_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let expected = sri(CONTENT, "sha256");
    let digest = put(
        cache,
        KEY,
        CONTENT,
        PutOptions {
            expected: Some(&expected),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(digest, sri(CONTENT, "sha512"));
    assert_eq!(index::get(cache, KEY).unwrap(), CONTENT);
    assert!(
        modpkg_cacache::has_content(cache, &expected)
            .unwrap()
            .is_none()
    );
}

#[test]
fn duplicate_bulk_put_preserves_open_object_and_repairs_corrupt_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let data = vec![42; 32769];
    let digest = put(cache, KEY, &data, Default::default()).unwrap();
    let item = index::info(cache, KEY).unwrap().unwrap();
    let path = item["path"].as_str().unwrap();
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Allow concurrent readers but explicitly deny replacement.
        options.share_mode(1);
    }
    let reader = options.open(path).unwrap();
    assert_eq!(
        put(cache, "second", &data, Default::default()).unwrap(),
        digest
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            reader.metadata().unwrap().ino(),
            fs::metadata(path).unwrap().ino()
        );
    }
    drop(reader);
    let mut corrupt = data.clone();
    corrupt[32768] ^= 1;
    fs::write(path, corrupt).unwrap();
    assert_eq!(
        index::get(cache, KEY).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    put(cache, KEY, &data, Default::default()).unwrap();
    assert_eq!(index::get(cache, "second").unwrap(), data);
}
