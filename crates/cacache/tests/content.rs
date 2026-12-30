//! Cases translated from npm/cacache test/content/read.js and test/verify.js.
use modpkg_cacache::{VerifyStats, has_content, read, read_with_size, verify, write};
use modpkg_ssri::{Integrity, from_data};
use std::{fs, io::ErrorKind};
fn sri(data: &[u8], algorithm: &str) -> Integrity {
    Integrity::parse(&from_data(data, algorithm).unwrap().to_string()).unwrap()
}
#[test]
fn content_by_digest() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let data = b"foobarbaz";
    for algorithm in ["sha1", "sha256", "sha384", "sha512"] {
        let key = sri(data, algorithm);
        assert!(has_content(cache, &key).unwrap().is_none());
        assert_eq!(read(cache, &key).unwrap_err().kind(), ErrorKind::NotFound);
        write(cache, &key, data).unwrap();
        assert_eq!(
            has_content(cache, &key).unwrap(),
            Some((key.preferred().clone(), 9))
        );
        assert_eq!(read(cache, &key).unwrap(), data);
        assert_eq!(read_with_size(cache, &key, Some(9)).unwrap(), data);
        assert!(
            read_with_size(cache, &key, Some(8))
                .unwrap_err()
                .to_string()
                .contains("EBADSIZE")
        );
    }
    assert_eq!(
        verify(cache).unwrap(),
        VerifyStats {
            verified_content: 4,
            kept_size: 36,
            ..Default::default()
        }
    );
}
// npm/cacache v21.0.1 test/content/read.js "read: errors if content size
// does not match size option". The public option and the index record
// have distinct meanings for zero.
#[test]
fn zero_size_option_uses_stat_while_an_indexed_zero_remains_exact() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    for data in [&b"data"[..], &b""[..]] {
        let key = sri(data, "sha512");
        write(cache, &key, data).unwrap();
        assert_eq!(read_with_size(cache, &key, Some(0)).unwrap(), data);
        let item = serde_json::json!({"size":0,"integrity":key.to_string()});
        let result = modpkg_cacache::entry_index::read_entry(cache, &item);
        if data.is_empty() {
            assert!(result.unwrap().is_empty());
        } else {
            assert!(result.unwrap_err().to_string().starts_with("EBADSIZE"));
        }
    }
}

#[test]
fn alternate_digest() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let key = sri(b"present", "sha512");
    let missing = sri(b"missing", "sha512");
    let weak = sri(b"weak", "sha1");
    let multi = Integrity::parse(&format!("{weak} {missing} {key}")).unwrap();
    write(cache, &weak, b"weak").unwrap();
    assert_eq!(read(cache, &multi).unwrap_err().kind(), ErrorKind::NotFound);
    write(cache, &multi, b"present").unwrap();
    assert_eq!(read(cache, &multi).unwrap(), b"present");
    assert_eq!(
        has_content(cache, &multi).unwrap(),
        Some((key.preferred().clone(), 7))
    );
    write(cache, &missing, b"missing").unwrap();
    assert_eq!(read(cache, &multi).unwrap(), b"missing");
}
#[test]
fn verify_corrupt_content() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    assert_eq!(verify(cache).unwrap(), VerifyStats::default());
    let key = sri(b"abc", "sha256");
    write(cache, &key, b"abc").unwrap();
    let dir = cache.join("content-v2/sha256/ba/78");
    let path = dir.join("16bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    fs::write(&path, b"corrupt").unwrap();
    fs::write(dir.join("abc"), b"other").unwrap();
    assert_eq!(
        verify(cache).unwrap(),
        VerifyStats {
            bad_content_count: 1,
            reclaimed_size: 7,
            ..Default::default()
        }
    );
    assert!(!path.exists());
    assert_eq!(fs::read(dir.join("abc")).unwrap(), b"other");
}
#[test]
#[cfg(unix)]
fn verify_ignores_symlinks() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path().join("cache");
    let outside = d.path().join("fixture");
    fs::create_dir_all(&cache).unwrap();
    fs::create_dir_all(outside.join("sha256/ba/78")).unwrap();
    let file =
        outside.join("sha256/ba/78/16bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    fs::write(&file, b"other").unwrap();
    std::os::unix::fs::symlink(&outside, cache.join("content-v2")).unwrap();
    assert_eq!(verify(&cache).unwrap(), VerifyStats::default());
    assert_eq!(fs::read(file).unwrap(), b"other");
}

#[test]
fn alternate_bytes_at_the_wrong_content_path_are_rejected() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path();
    let first = sri(b"abc", "sha256");
    let other = sri(b"def", "sha256");
    let both = Integrity::parse(&format!("{first} {other}")).unwrap();
    write(cache, &first, b"abc").unwrap();
    write(cache, &other, b"def").unwrap();
    let path = |sri: &Integrity| {
        let hex = sri.preferred().hex_digest();
        cache
            .join("content-v2/sha256")
            .join(&hex[..2])
            .join(&hex[2..4])
            .join(&hex[4..])
    };
    // Both entries contain bytes allowed by the SRI, but neither matches
    // the digest under which the cache claims to store it.
    fs::write(path(&first), b"def").unwrap();
    fs::write(path(&other), b"abc").unwrap();
    assert_eq!(
        read(cache, &both).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    fs::write(path(&other), b"def").unwrap();
    assert_eq!(read(cache, &both).unwrap(), b"def");
}

#[test]
fn copies_verified_content_to_a_file() {
    let d = tempfile::tempdir().unwrap();
    let data = b"foobarbaz";
    let key = sri(data, "sha512");
    write(d.path(), &key, data).unwrap();
    let out = d.path().join("foobar-file");
    modpkg_cacache::copy(d.path(), &key, &out).unwrap();
    assert_eq!(fs::read(out).unwrap(), data);
}

#[test]
fn missing_and_alternate_digests() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let empty = sri(b"", "sha1");
    write(d, &empty, b"").unwrap();
    assert_eq!(
        has_content(d, &empty).unwrap(),
        Some((empty.preferred().clone(), 0))
    );
    let foo = sri(b"foo", "sha512");
    let bar = sri(b"bar", "sha512");
    let both = Integrity::parse(&format!("{foo} {bar}")).unwrap();
    assert!(has_content(d, &foo).unwrap().is_none());
    assert!(has_content(d, &both).unwrap().is_none());
    write(d, &bar, b"bar").unwrap();
    assert_eq!(read(d, &both).unwrap(), b"bar");
}

#[test]
fn empty_content_is_present_and_multiple_missing_digests_are_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let key = sri(b"", "sha1");
    write(cache, &key, b"").unwrap();
    assert_eq!(
        has_content(cache, &key).unwrap(),
        Some((key.preferred().clone(), 0))
    );
    let a = sri(b"not here", "sha1");
    let b = sri(b"also not here", "sha1");
    assert!(has_content(cache, &a).unwrap().is_none());
    assert!(
        has_content(cache, &Integrity::parse(&format!("{a} {b}")).unwrap())
            .unwrap()
            .is_none()
    );
}
