//! Port of npm/cacache test/content/write.js stream cases.
use modpkg_cacache::{has_content, read, write_stream};
use modpkg_ssri::{Integrity, from_stream};
use std::{
    io::{self, Read},
    path::Path,
};

fn key(data: &[u8]) -> Integrity {
    from_stream(data, &[]).unwrap()
}
fn clean(cache: &Path) {
    assert_eq!(std::fs::read_dir(cache.join("tmp")).unwrap().count(), 0);
}

#[test]
fn check_digest_and_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let sri = key(b"foobarbaz");
    let err = write_stream(cache, &b"bazbarfoo"[..], Some(&sri), None).unwrap_err();
    assert!(err.to_string().contains("EINTEGRITY"));
    assert!(has_content(cache, &sri).unwrap().is_none());
    clean(cache);
    let result = write_stream(cache, &b"foobarbaz"[..], Some(&sri), None).unwrap();
    assert_eq!(result.integrity, sri);
    assert_eq!(result.size, 9);
    assert_eq!(read(cache, &sri).unwrap(), b"foobarbaz");
    clean(cache);
    let duplicate = write_stream(cache, &b"foobarbaz"[..], None, None).unwrap();
    assert_eq!(duplicate.integrity, sri);
    clean(cache);
}

#[test]
fn empty_input_and_size_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    assert!(
        write_stream(cache, &b""[..], None, None)
            .unwrap_err()
            .to_string()
            .contains("ENODATA")
    );
    for data in ["abc", "abcdefghi"] {
        let err = write_stream(cache, data.as_bytes(), None, Some(5)).unwrap_err();
        assert!(err.to_string().contains("EBADSIZE"));
        assert!(
            err.to_string()
                .contains(&format!("expected 5 bytes, got {}", data.len()))
        );
        assert!(has_content(cache, &key(data.as_bytes())).unwrap().is_none());
        clean(cache);
    }
}

#[test]
fn stream_error_leaves_no_file() {
    struct Fail;
    impl Read for Fail {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("bleh"))
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let input = (&b"foobarbaz"[..]).chain(Fail);
    assert_eq!(
        write_stream(cache, input, None, None)
            .unwrap_err()
            .to_string(),
        "bleh"
    );
    assert!(has_content(cache, &key(b"foobarbaz")).unwrap().is_none());
    clean(cache);
}

#[test]
fn verify_multiple_chunks_and_strongest_digest() {
    let tmp = tempfile::tempdir().unwrap();
    let data = vec![86; 65537];
    let sri = from_stream(data.as_slice(), &["sha1", "sha384"]).unwrap();
    let verified = write_stream(
        tmp.path(),
        data.as_slice(),
        Some(&sri),
        Some(data.len() as u64),
    )
    .unwrap();
    assert_eq!(verified.verified.as_ref(), Some(sri.preferred()));
    assert_eq!(read(tmp.path(), &sri).unwrap(), data);
}

#[test]
fn existing_content_is_not_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path();
    let data = &b"foobarbaz"[..];
    let sri = key(data);
    modpkg_cacache::write(cache, &sri, data).unwrap();
    let hash = sri.preferred();
    let hex = hash.hex_digest();
    let path = cache
        .join("content-v2")
        .join(&hash.algorithm)
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..]);
    std::fs::write(&path, b"nope").unwrap();
    for expected in [Some(&sri), None] {
        let result = write_stream(cache, data, expected, None).unwrap();
        assert_eq!(result.integrity.to_string(), sri.to_string());
        assert_eq!(std::fs::read(&path).unwrap(), b"nope");
        assert!(read(cache, &sri).is_err());
        clean(cache);
    }
}
