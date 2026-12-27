//! Translation of npm/ssri test/{create,integrity-stream,from,check}.js.
use modpkg_ssri::{Integrity, IntegrityStream, from_data, from_stream};
use std::io::{ErrorKind, Write};

#[test]
fn generates_integrity() {
    let target = from_data(b"foo", "sha512").unwrap();
    let sri = Integrity::parse(&target.to_string()).unwrap();
    let mut stream = IntegrityStream::new(&[]).unwrap();
    stream.write_all(b"f").unwrap();
    stream.write_all(b"oo").unwrap();
    let result = stream.finish(Some(&sri), Some(3)).unwrap();
    assert_eq!(result.size, 3);
    assert_eq!(result.integrity, sri);
    assert_eq!(result.verified, Some(target));
    assert_eq!(from_stream(&b"foo"[..], &[]).unwrap(), sri);
}

#[test]
fn multiple_algorithms() {
    let data = &b"hi"[..];
    let target = "sha512-FQoU7VvqbMcxz4bEFWasQnqNtI7xuf1iZmSzv7uZBx+kySLzPd44cZuMg1Tit6udd+Dmf8EoQ5IKcS5z1Vjhlw==";
    let repeated = from_stream(data, &["sha512", "sha512"]).unwrap();
    assert_eq!(repeated.candidates().count(), 2);
    assert_eq!(repeated.to_string(), format!("{target} {target}"));
    let mixed = from_stream(data, &["sha256", "sha384"]).unwrap();
    assert_eq!(
        mixed.to_string(),
        "sha256-j0NDRmSPa5bfid2pAcUXaxCm2Dlh3TwayItZstwyeqQ= sha384-B5EAbfgShHckT1PQ/c4hDbgfVXV1EOJqzuNcGKa86qKNzbv9bcBBubTcextU439S"
    );
    assert_eq!(
        mixed
            .check_stream(data, None)
            .unwrap()
            .verified
            .unwrap()
            .algorithm,
        "sha384"
    );
}
#[test]
fn bad_size_has_precedence() {
    let sri = from_stream(&b"foo"[..], &[]).unwrap();
    for (data, size, code) in [
        ("bar", Some(2), "EBADSIZE"),
        ("foo", Some(0), "EBADSIZE"),
        ("bar", Some(3), "EINTEGRITY"),
        ("bar", None, "EINTEGRITY"),
    ] {
        let error = sri.check_stream(data.as_bytes(), size).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(error.to_string().contains(code));
    }
}
#[test]
fn hex() {
    for algorithm in ["sha1", "sha256", "sha384", "sha512"] {
        let hash = from_data(b"hello", algorithm).unwrap();
        let sri = Integrity::from_hex(&hash.hex_digest(), algorithm).unwrap();
        assert_eq!(sri.preferred(), &hash);
        assert_eq!(
            sri.check_stream(&b"hello"[..], None).unwrap().verified,
            Some(hash)
        );
        assert!(Integrity::from_hex("123", algorithm).is_err());
    }
}

// npm/ssri test/integrity-stream.js:56. Rust consumers can observe each
// completion property after EOF without retaining or replaying input bytes.
#[test]
fn observe_finished_stream() {
    let input = &b"foo"[..];
    let target = from_stream(input, &[]).unwrap();
    let mut collected = Vec::new();
    let mut stream = IntegrityStream::new(&[]).unwrap();
    stream.copy_to(input, &mut collected).unwrap();
    let completed = stream.finish(Some(&target), None).unwrap();
    assert_eq!(collected, input);
    for result in [&completed, &completed] {
        assert_eq!(result.integrity, target);
        assert_eq!(result.size, 3);
        assert_eq!(result.verified.as_ref(), Some(target.preferred()));
    }
}
