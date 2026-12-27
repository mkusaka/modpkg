//! npm/ssri test/{integrity,update,create,integrity-stream,mutable-opts-resilience}.js.
//! Use full-length digests instead of the JS parser's placeholder hashes.
use modpkg_ssri::{Integrity, IntegrityStream, from_data, from_stream};
use std::io::Write;

fn sri(data: &[u8], algorithms: &[&str]) -> Integrity {
    from_stream(data, algorithms).unwrap()
}

#[test]
fn string_and_strict_separator() {
    let a = "sha1-eUN/Xt2hP5wGabl43XqQZt0gWfE=";
    let b = "sha256-Qhx213Vjr6GRSEawEL0WTzlb00whAuXpngy5zxc8HYc=";
    let input = format!("{a} {b}");
    let parsed = Integrity::parse(&input).unwrap();
    assert_eq!(parsed.to_string(), input);
    assert_eq!(parsed.stringify(true, " "), b);
    assert_eq!(parsed.stringify(false, "\n"), format!("{a}\n{b}"));
}

#[test]
fn merge_only_compatible_algorithms() {
    let first = sri(b"foo", &["sha1"]);
    let mut merged = first.clone();
    let other = sri(b"foo", &["sha512"]);
    merged.merge(&other).unwrap();
    assert_eq!(merged.to_string(), format!("{first} {other}"));
    let conflict = sri(b"baz", &["sha384", "sha1"]);
    assert_eq!(
        merged.merge(&conflict).unwrap_err().to_string(),
        "hashes do not match, cannot update integrity"
    );
    merged.merge(&other).unwrap();
    merged.merge(&first).unwrap();
    assert_eq!(merged.to_string(), format!("{first} {other}"));
}

#[test]
fn match_strongest_common_algorithm() {
    let all = sri(b"foo", &["sha1", "sha512"]);
    let weak = sri(b"foo", &["sha1"]);
    let strong = sri(b"foo", &["sha512"]);
    let bad = sri(b"bar", &["sha512"]);
    assert_eq!(all.matches(&weak), Some(weak.preferred()));
    assert_eq!(all.matches(&all), Some(strong.preferred()));
    assert!(all.matches(&bad).is_none());
    assert!(all.matches(&sri(b"foo", &["sha384"])).is_none());
    let mixed = Integrity::parse(&format!("{weak} {bad}")).unwrap();
    assert!(all.matches(&mixed).is_none());
    assert_eq!(
        all.matches(&Integrity::parse(&format!("{mixed} {strong}")).unwrap()),
        Some(strong.preferred())
    );
}

#[test]
fn create_like_from_data() {
    let expected = from_data(b"hi", "sha512").unwrap();
    let mut stream = IntegrityStream::new(&[]).unwrap();
    stream.write_all(b"hi").unwrap();
    let result = stream.finish(None, None).unwrap();
    assert_eq!(result.integrity.preferred(), &expected);
    assert_eq!(result.integrity.to_string(), expected.to_string());
    assert_eq!(result.size, 2);
}

#[test]
fn default_and_optional_algorithms() {
    let target = from_data(b"foo", "sha512").unwrap();
    assert_eq!(sri(b"foo", &[]).preferred(), &target);
    let hashes = sri(b"foo", &["sha1", "sha256"]);
    assert_eq!(
        hashes.to_string(),
        format!(
            "{} {}",
            from_data(b"foo", "sha1").unwrap(),
            from_data(b"foo", "sha256").unwrap()
        )
    );
}

#[test]
fn check_late_integrity_and_size() {
    let data = b"hello world";
    let target = sri(data, &[]);
    let bad = sri(b"deepbeets", &[]);
    let pending = || {
        let mut stream = IntegrityStream::new(&[]).unwrap();
        stream.write_all(data).unwrap();
        stream
    };
    for value in [&bad, &Integrity::parse(&bad.to_string()).unwrap()] {
        assert!(
            pending()
                .finish(Some(value), None)
                .unwrap_err()
                .to_string()
                .contains("EINTEGRITY")
        );
    }
    for value in [&target, &Integrity::parse(&target.to_string()).unwrap()] {
        assert_eq!(
            pending()
                .finish(Some(value), None)
                .unwrap()
                .verified
                .as_ref(),
            Some(target.preferred())
        );
    }
    assert_eq!(pending().finish(None, Some(11)).unwrap().size, 11);
    assert!(
        pending()
            .finish(None, Some(2))
            .unwrap_err()
            .to_string()
            .contains("EBADSIZE")
    );
}

#[test]
fn verify_correct_and_incorrect_data() {
    let mut stream = IntegrityStream::new(&[]).unwrap();
    let mut collected = Vec::new();
    for chunk in [&b"fo"[..], b"o"] {
        stream.write_all(chunk).unwrap();
        collected.extend_from_slice(chunk);
    }
    let target = sri(b"foo", &[]);
    let result = stream.finish(Some(&target), None).unwrap();
    assert_eq!(collected, b"foo");
    assert_eq!(result.size, 3);
    assert_eq!(result.integrity, target);
    assert_eq!(result.verified.as_ref(), Some(target.preferred()));
    let mut stream = IntegrityStream::new(&[]).unwrap();
    stream.write_all(b"foo").unwrap();
    assert!(
        stream
            .finish(Some(&sri(b"bar", &[])), None)
            .unwrap_err()
            .to_string()
            .contains("EINTEGRITY")
    );
}
