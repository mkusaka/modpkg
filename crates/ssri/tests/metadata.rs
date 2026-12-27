//! Ports of npm/ssri test/{from,parse,integrity,match,check,integrity-stream}.js.
use modpkg_ssri::{
    Integrity, IntegrityStream, from_data, from_stream,
    metadata::{self, Entry, Metadata},
};
use std::io::Cursor;

const DATA: &[u8] = include_bytes!("metadata.rs");
fn hash(algorithm: &str) -> String {
    from_data(DATA, algorithm).unwrap().to_string()
}
fn hash_like() -> Entry<'static> {
    Entry {
        algorithm: "sha512",
        digest: "WrLorGiX4iEWOOOaJSiCrmDIamA47exH+Bz7tVwIPb4sCU8w4iNqGCqYuspMMeU5pgz/sU7koP5u8W3RCUojGw==",
        options: vec!["foo"],
        ..Default::default()
    }
}
fn assert_hash_like(parsed: Metadata<'_>) {
    let expected = hash_like();
    let entries = parsed.hashes("sha512").collect::<Vec<_>>();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].source, format!("sha512-{}?foo", expected.digest));
    assert_eq!(entries[0].algorithm, expected.algorithm);
    assert_eq!(entries[0].digest, expected.digest);
    assert_eq!(entries[0].options, ["foo"]);
}
#[test]
fn hash_like_input() {
    assert_hash_like(Metadata::from_entries([hash_like()]).unwrap());
}
#[test]
fn integrity_like_input() {
    let mut groups = [vec![hash_like()]];
    let parsed = Metadata::from_entries(groups.iter().flatten().cloned()).unwrap();
    groups[0].clear();
    assert_hash_like(parsed);
}
#[test]
fn json() {
    let text = "sha512-foo sha256-bar!";
    let parsed = Metadata::parse(text, false).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), text);
    assert_eq!(
        serde_json::to_value(parsed.hashes("sha512").next().unwrap()).unwrap(),
        "sha512-foo"
    );
}
#[test]
fn concat() {
    let parse = |s| Metadata::parse(s, false).unwrap();
    let base = parse("sha512-foo");
    let like = |algorithm| Entry {
        algorithm,
        digest: "bar",
        ..Default::default()
    };
    assert_eq!(
        base.concat(&parse("sha512-bar"), false)
            .unwrap()
            .stringify(false, " "),
        "sha512-foo sha512-bar"
    );
    let group = Metadata::from_entries([like("sha384")]).unwrap();
    assert_eq!(
        base.concat(&group, false).unwrap().stringify(false, " "),
        "sha512-foo sha384-bar"
    );
    let groups = Metadata::from_entries([like("sha384"), Entry::parse("sha1-baz", false)]).unwrap();
    assert_eq!(
        base.concat(&groups, false).unwrap().stringify(false, " "),
        "sha512-foo sha384-bar sha1-baz"
    );
    let mut combined = base.clone();
    for s in ["sha1-bar", "sha1-baz", "sha512-quux"] {
        combined = combined.concat(&parse(s), false).unwrap();
    }
    assert_eq!(
        combined.stringify(false, " "),
        "sha512-foo sha512-quux sha1-bar sha1-baz"
    );
    let strict = Metadata::from_entries([hash_like()]).unwrap();
    assert_eq!(
        strict
            .concat(&parse("sha1-eUN/Xt2hP5wGabl43XqQZt0gWfE="), true)
            .unwrap(),
        strict
    );
}
#[test]
fn pick_algorithm() {
    let sri = Metadata::parse("sha1-foo sha512-bar sha384-baz", false).unwrap();
    assert_eq!(sri.pick_algorithm(), "sha512");
    assert_eq!(sri.pick_algorithm_by(|_, b| b == "sha384"), "sha384");
}
#[test]
fn hex_digest() {
    assert_eq!(
        Metadata::parse("sha512-foo", false)
            .unwrap()
            .hex_digest()
            .unwrap(),
        "7e8a"
    );
    assert_eq!(
        Entry::parse("sha512-bar", false).hex_digest().unwrap(),
        "6daa"
    );
}
#[test]
fn from_hex() {
    assert_eq!(
        metadata::from_hex("deadbeef", "sha1", &[]).unwrap(),
        "sha1-3q2+7w=="
    );
    assert_eq!(
        metadata::from_hex("deadbeef", "sha512", &["a", "b", "c"]).unwrap(),
        "sha512-3q2+7w==?a?b?c"
    );
    assert!(Integrity::from_hex("deadbeef", "sha512").is_err());
}
#[test]
fn match_hash() {
    let integrity = hash("sha512");
    let entry = Entry::parse(&integrity, false);
    let mismatch = from_data(b"mismatch", "sha512").unwrap().to_string();
    for single in [true, false] {
        for (value, expected) in [
            (Some(&*integrity), true),
            (Some("sha-233"), false),
            (None, false),
            (Some(&*mismatch), false),
            (Some(&*hash("sha1")), false),
        ] {
            let other = value.and_then(|s| {
                if single {
                    Metadata::from_entries([Entry::parse(s, false)])
                } else {
                    Metadata::parse(s, false)
                }
            });
            assert_eq!(entry.matches(other.as_ref()), expected);
        }
    }
}
fn assert_multiple(integrity: Integrity) {
    let a = hash("sha256");
    let b = hash("sha384");
    assert_eq!(integrity.to_string(), format!("{a} {b}"));
    assert_eq!(
        integrity.with_options(&["foo", "bar"]),
        format!("{a}?foo?bar {b}?foo?bar")
    );
}
#[test]
fn from_bytes() {
    for data in [DATA, std::str::from_utf8(DATA).unwrap().as_bytes()] {
        assert_eq!(from_stream(data, &[]).unwrap().to_string(), hash("sha512"));
    }
    assert_multiple(from_stream(DATA, &["sha256", "sha384"]).unwrap());
}
#[test]
fn from_reader() {
    let mut stream = Cursor::new(DATA);
    assert_eq!(
        from_stream(&mut stream, &[]).unwrap().to_string(),
        hash("sha512")
    );
    assert_eq!(stream.position(), DATA.len() as u64);
    stream.set_position(0);
    assert_multiple(from_stream(&mut stream, &["sha256", "sha384"]).unwrap());
}
#[test]
fn passthrough() {
    let expected = from_stream(&b"foo"[..], &[]).unwrap();
    let mut stream = IntegrityStream::new(&[]).unwrap();
    let mut output = Vec::new();
    stream.copy_to(&b"f"[..], &mut output).unwrap();
    stream.copy_to(&b"oo"[..], &mut output).unwrap();
    let result = stream.finish(Some(&expected), None).unwrap();
    assert_eq!(output, b"foo");
    assert_eq!(result.integrity, expected);
    assert_eq!(result.verified.as_ref(), Some(expected.preferred()));
    assert_eq!(result.size, 3);
}
#[test]
fn check_data() {
    let h = from_data(DATA, "sha512").unwrap();
    let text = h.to_string();
    let structured = Metadata::from_entries([Entry {
        algorithm: "sha512",
        digest: &text[7..],
        ..Default::default()
    }])
    .unwrap();
    for input in [
        text.clone(),
        structured.stringify(false, " "),
        format!("sha512-nope {text}"),
    ] {
        assert_eq!(metadata::check_data(DATA, &input, None).unwrap(), h);
    }
    assert_eq!(
        metadata::check_data(std::str::from_utf8(DATA).unwrap().as_bytes(), &text, None).unwrap(),
        h
    );
    for input in ["sha512-nope", "garbage", ""] {
        assert!(metadata::check_data(b"nope", input, None).is_err());
    }
    for (input, size, message) in [
        (&*text, None, "Integrity checksum failed"),
        (&*text, Some(3), "data size mismatch"),
        ("", None, "No valid integrity hashes"),
    ] {
        assert!(
            metadata::check_data(b"nope", input, size)
                .unwrap_err()
                .to_string()
                .contains(message)
        );
    }
    let custom = format!("sha512-nope {} {text}", hash("sha1"));
    let metadata = Metadata::parse(&custom, false).unwrap();
    let alg = metadata.pick_algorithm_by(|_, b| b == "sha1");
    assert_eq!(
        metadata
            .selected(alg)
            .unwrap()
            .check_data(DATA)
            .unwrap()
            .algorithm,
        "sha1"
    );
    let first = format!("{} {} {text}", hash("sha256"), hash("sha1"));
    let metadata = Metadata::parse(&first, false).unwrap();
    let alg = metadata.pick_algorithm_by(|_, _| false);
    assert_eq!(
        metadata
            .selected(alg)
            .unwrap()
            .check_data(DATA)
            .unwrap()
            .algorithm,
        "sha256"
    );
    let mixed = format!("{} {} {}", hash("sha1"), hash("sha384"), hash("sha256"));
    assert_eq!(
        metadata::check_data(DATA, &mixed, None).unwrap().algorithm,
        "sha384"
    );
    assert!(metadata::check_data(DATA, &format!("sha512-nope {}", hash("sha1")), None).is_err());
}
#[test]
fn check_stream() {
    let h = from_data(DATA, "sha512").unwrap();
    let text = h.to_string();
    let inputs = [
        Metadata::parse(&text, false).unwrap(),
        Metadata::from_entries([Entry {
            algorithm: "sha512",
            digest: &text[7..],
            ..Default::default()
        }])
        .unwrap(),
        Metadata::from_entries([Entry::parse(&text, false)]).unwrap(),
    ];
    for sri in inputs {
        let mut stream = Cursor::new(DATA);
        assert_eq!(
            sri.check_stream(&mut stream, None, &[])
                .unwrap()
                .verified
                .as_ref(),
            Some(&h)
        );
        assert_eq!(stream.position(), DATA.len() as u64);
    }
    let custom = format!("sha512-nope {} {text}", hash("sha1"));
    let metadata = Metadata::parse(&custom, false).unwrap();
    assert_eq!(
        metadata.check_stream(DATA, None, &[]).unwrap().verified,
        Some(h)
    );
    let alg = metadata.pick_algorithm_by(|_, b| b == "sha1");
    assert_eq!(
        metadata
            .selected(alg)
            .unwrap()
            .check_stream(DATA, None)
            .unwrap()
            .verified
            .unwrap()
            .algorithm,
        "sha1"
    );
    let mixed = format!("{} {} {}", hash("sha1"), hash("sha384"), hash("sha256"));
    let metadata = Metadata::parse(&mixed, false).unwrap();
    for algorithms in [&[][..], &["sha256"], &["sha512"]] {
        let res = metadata.check_stream(DATA, None, algorithms).unwrap();
        assert_eq!(res.verified.unwrap().algorithm, "sha384");
        for algorithm in algorithms {
            assert!(res.integrity.to_string().contains(&hash(algorithm)));
        }
    }
    for input in [&*text, "garbage", "sha512-nope"] {
        let err = Integrity::parse(input)
            .and_then(|sri| sri.check_stream(&b"mismatch"[..], None))
            .unwrap_err();
        assert!(err.to_string().contains("EINTEGRITY"));
    }
    assert!(
        metadata
            .check_stream(DATA, Some(DATA.len() as u64 - 1), &[])
            .unwrap_err()
            .to_string()
            .contains("EBADSIZE")
    );
}

// npm/ssri test/integrity.js:135. Metadata and an individual hash are
// distinguished by the return types rather than runtime marker fields.
#[test]
fn typed_integrity_and_hash() {
    let sri: Metadata<'_> = Metadata::parse("sha512-bar", false).unwrap();
    let hash: &Entry<'_> = sri.hashes("sha512").next().unwrap();
    assert_eq!(hash.algorithm, "sha512");
    assert_eq!(hash.digest, "bar");
    assert_eq!(sri.stringify(false, " "), "sha512-bar");
}
