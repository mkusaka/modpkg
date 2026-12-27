//! Ports of npm/ssri test/parse.js and test/stringify.js. The text parser
//! accepts short fixture digests exactly as upstream does. Verification does not.
use modpkg_ssri::{
    Integrity,
    metadata::{Entry, Metadata},
};
const SHA512: &str = "sha512-WrLorGiX4iEWOOOaJSiCrmDIamA47exH+Bz7tVwIPb4sCU8w4iNqGCqYuspMMeU5pgz/sU7koP5u8W3RCUojGw==";
const SHA256: &str = "sha256-Qhx213Vjr6GRSEawEL0WTzlb00whAuXpngy5zxc8HYc=";

#[test]
fn parse_single_with_options() {
    for suffix in ["", "?one?two?three"] {
        for strict in [false, true] {
            let input = format!("      {SHA512}{suffix}    ");
            let parsed = Metadata::parse(&input, strict).unwrap();
            let hashes = parsed.hashes("sha512").collect::<Vec<_>>();
            assert_eq!(hashes.len(), 1);
            let hash = hashes[0];
            assert_eq!(hash, &Entry::parse(input.trim(), strict));
            assert_eq!(hash.source, input.trim());
            assert_eq!(hash.algorithm, "sha512");
            assert_eq!(hash.digest, &SHA512[7..]);
            if suffix.is_empty() {
                assert!(hash.options.is_empty());
            } else {
                assert_eq!(hash.options, ["one", "two", "three"]);
            }
        }
    }
}
#[test]
fn unsupported_and_unknown_algorithms() {
    let digest = "x".repeat(49);
    for (algorithm, strict) in [
        ("md5", true),
        ("foo", true),
        ("foo", false),
        ("sha512", true),
    ] {
        let input = format!("{algorithm}-{digest}");
        let hash = Entry::parse(&input, strict);
        assert_eq!(hash.source, input);
        if algorithm == "sha512" {
            assert_eq!(hash.algorithm, algorithm);
            assert_eq!(hash.digest, digest);
        } else {
            assert_eq!(hash.algorithm, "");
            assert_eq!(hash.digest, "");
        }
        assert!(hash.options.is_empty());
    }
    for strict in [true, false] {
        assert_eq!(
            Metadata::parse(
                "mdc2\0/../../../hello_what_am_I_doing_here-Juwtg9UFssfrRfwsXu+n/Q==",
                strict
            ),
            Metadata::parse("", strict)
        );
    }
}
#[test]
fn groups_repeated_algorithms() {
    let input = format!("sha1-first {SHA256} sha1-OthERhaSh unknown-WoWoWoWoW");
    let parsed = Metadata::parse(&input, false).unwrap();
    for (algorithm, expected) in [
        ("sha1", vec!["sha1-first", "sha1-OthERhaSh"]),
        ("sha256", vec![SHA256]),
    ] {
        let hashes = parsed.hashes(algorithm).collect::<Vec<_>>();
        assert_eq!(hashes.len(), expected.len());
        for (hash, source) in hashes.iter().zip(expected) {
            assert_eq!(hash.source, source);
            assert_eq!(hash.algorithm, algorithm);
            assert_eq!(hash.digest, source.split_once('-').unwrap().1);
        }
    }
    assert_eq!(
        parsed.stringify(false, " "),
        format!("sha1-first sha1-OthERhaSh {SHA256}")
    );
}
#[test]
fn whitespace_and_separators() {
    let input = "\tsha512-foobarbaz \n\rsha384-bazbarfoo\n         \t  \t\t sha256-foo";
    let parsed = Metadata::parse(input, false).unwrap();
    for token in input.split_whitespace() {
        let (a, b) = token.split_once('-').unwrap();
        let h = parsed.hashes(a).next().unwrap();
        assert_eq!((h.source.as_ref(), h.algorithm, h.digest), (token, a, b));
    }
    let parsed = Metadata::parse("sha512-asdf sha1-qwer", false).unwrap();
    assert_eq!(parsed.stringify(false, ""), "sha512-asdf sha1-qwer");
    assert_eq!(parsed.stringify(false, "\t"), "sha512-asdf\tsha1-qwer");
    let text = Metadata::parse(" \tsha512-foo?bar    \n\n\nsha1-nope\r", false).unwrap();
    assert_eq!(text.stringify(false, " "), "sha512-foo?bar sha1-nope");
    assert!(Integrity::parse("sha512-foo?bar sha1-nope").is_err());
}
#[test]
fn malformed_and_strict_entries() {
    for (strict, prefix) in [
        (false, "thisisbad -deadbeef sha512-".into()),
        (true, format!("sha1-xyz sha512-@#$@%#$ {SHA512}?\x01\x02")),
    ] {
        let text = format!("{prefix} {SHA512}");
        assert_eq!(
            Metadata::parse(&text, strict)
                .unwrap()
                .stringify(false, " "),
            SHA512
        );
    }
}
#[test]
fn serialize_hash_and_integrity_likes() {
    let mut entry = Entry {
        algorithm: "sha512",
        digest: "foo",
        ..Default::default()
    };
    assert_eq!(entry.stringify(false), "sha512-foo");
    let bar = Entry {
        digest: "bar",
        ..entry.clone()
    };
    let plain = Metadata::from_entries([entry.clone(), bar.clone()]).unwrap();
    assert_eq!(plain.stringify(false, "\n"), "sha512-foo\nsha512-bar");
    assert_eq!(plain.stringify(false, " | "), "sha512-foo | sha512-bar");
    entry.options = vec!["ayy", "woo"];
    let other = Entry {
        algorithm: "whirlpool",
        digest: "wut",
        ..Default::default()
    };
    assert_eq!(
        Metadata::from_entries([entry, bar, other])
            .unwrap()
            .stringify(false, " "),
        "sha512-foo?ayy?woo sha512-bar whirlpool-wut"
    );
}
#[test]
fn strict_serialization() {
    let data = Metadata::from_entries([
        Entry::parse("sha1-feh", false),
        Entry {
            algorithm: "sha256",
            digest: "wut!!!??!!??!",
            ..Default::default()
        },
        Entry {
            options: vec!["foo"],
            ..Entry::parse(SHA256, false)
        },
        Entry {
            options: vec!["\x01"],
            ..Entry::parse(SHA512, false)
        },
    ])
    .unwrap();
    assert_eq!(data.stringify(true, " "), format!("{SHA256}?foo"));
    let src = format!("{SHA512} {SHA256}");
    assert_eq!(
        Metadata::parse(&src, true)
            .unwrap()
            .stringify(true, " \r|\n\t"),
        format!("{SHA512} \r \n\t{SHA256}")
    );
}
