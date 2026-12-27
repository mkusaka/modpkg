//! Upstream test/integration/{whitespace,comparator-normalization,long-identifiers}.js.
use modpkg_node_semver::*;
fn modes() -> impl Iterator<Item = Options> {
    (0..4).map(|m| Options {
        loose: m & 1 != 0,
        include_prerelease: m & 2 != 0,
    })
}
fn check(
    input: &str,
    expected: &str,
    min: Option<&str>,
    versions: &[&str],
    matching: &[&str],
    o: Options,
) {
    let r = Range::parse_with(input, o).unwrap();
    assert_eq!(r.to_string(), expected);
    assert_eq!(valid_range_with(input, o).as_deref(), Some(expected));
    for v in versions {
        assert_eq!(r.test(&SemVer::parse(v).unwrap()), matching.contains(v));
        assert_eq!(satisfies_with(v, input, o), matching.contains(v));
    }
    assert_eq!(
        min_version_with(input, o)
            .unwrap()
            .map(|v| v.to_string())
            .as_deref(),
        min
    );
    assert_eq!(
        min_satisfying_with(versions, input, o),
        matching.first().copied()
    );
    assert_eq!(
        max_satisfying_with(versions, input, o),
        matching.last().copied()
    );
}
fn invalid(input: &str, o: Options) {
    assert!(Range::parse_with(input, o).is_err(), "{input:?} {o:?}");
    assert!(valid_range_with(input, o).is_none());
    let versions = ["0.0.0", "1.2.3-dev", "1.2.3", "1.5.0", "2.0.0"];
    for v in versions {
        assert!(!satisfies_with(v, input, o));
    }
    assert!(min_version_with(input, o).is_err());
    assert!(min_satisfying_with(&versions, input, o).is_none());
    assert!(max_satisfying_with(&versions, input, o).is_none());
}

#[test]
fn comparator_normalization() {
    let mut checked = 0;
    for name in ["", "dev", "v", "vv", "1.dev", "dev.1", "beta.1", "preview"] {
        for build in ["", "+build", "+build.1"] {
            for ws in [" ", "  ", "\t", "\n", "\u{a0}", "\u{feff}"] {
                for o in modes() {
                    let version = if name.is_empty() {
                        "1.2.3".into()
                    } else {
                        format!("1.2.3-{name}")
                    };
                    let input = format!("{version}{build}{ws}={ws}{version}");
                    let other = if name.is_empty() {
                        "1.2.3-dev"
                    } else {
                        "1.2.3"
                    };
                    check(
                        &input,
                        &version,
                        Some(&version),
                        &["1.2.2", &version, other, "1.2.4"],
                        &[&version],
                        o,
                    );
                    assert_eq!(
                        Range::parse_with(&input, o).unwrap().raw,
                        format!("{version}{build} = {version}")
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 576);
}

#[test]
fn malformed_boundaries() {
    for input in [
        "1.2.3-dev= 1",
        "1.2.3-v= x",
        "1.2.3-1.dev= 2.0.0",
        "1.2.3-dev+build= 1",
        "1.2.3= 1",
        "1.2.3-beta.1= 1",
    ] {
        for o in modes() {
            invalid(input, o);
        }
    }
}

#[test]
fn long_identifiers() {
    let long = "928490632884417731e7af463c92b034d6a78268fc993bcb88a57944";
    let mut versions = vec![
        format!("0.0.0-{long}"),
        format!("1.1.1-{long}"),
        format!("9007199254740991.9007199254740991.9007199254740991-{long}"),
    ];
    for n in [15, 16, 17, 18, 249] {
        versions.push(format!("1.2.3-{}a", "9".repeat(n)));
    }
    for o in modes() {
        for version in &versions {
            assert_eq!(
                SemVer::parse_with(version, o).unwrap().to_string(),
                *version
            );
            let expected = format!(">={version} <={version}");
            let values = ["0.0.0-0", version, "1.2.4"];
            for (input, out) in [
                (format!("= \t {version}"), version),
                (format!(">= \t {version} <= \n {version}"), &expected),
                (format!("{version} - {version}"), &expected),
            ] {
                check(&input, out, Some(version), &values, &[version], o);
            }
        }
        for id in [
            long.into(),
            "9".repeat(17),
            "9".repeat(250),
            "9".repeat(251),
        ] {
            let input = format!("1.2.3+{id}");
            if input.len() <= 256 {
                assert_eq!(SemVer::parse_with(&input, o).unwrap().build, [id]);
            } else {
                assert!(SemVer::parse_with(&input, o).is_err());
            }
            check(
                &format!("= {input}"),
                "1.2.3",
                Some("1.2.3"),
                &["0.0.0-0", "1.2.3", "1.2.4"],
                &["1.2.3"],
                o,
            );
            check(
                &format!(">= {input} <= {input}"),
                ">=1.2.3 <=1.2.3",
                Some("1.2.3"),
                &["0.0.0-0", "1.2.3", "1.2.4"],
                &["1.2.3"],
                o,
            );
        }
        for input in [
            format!("1.2.3-{}a", "9".repeat(250)),
            "9007199254740992.1.1".into(),
            "1.9007199254740992.1".into(),
            "1.1.9007199254740992".into(),
        ] {
            assert!(SemVer::parse_with(&input, o).is_err());
            invalid(&format!("= {input}"), o);
        }
    }
}

#[test]
fn whitespace() {
    let medium = " ".repeat(125);
    let large = " ".repeat(500_000);
    let prefix = "v".repeat(500_000);
    let r = format!("1.2.3 {large} <1.3.0");
    check(
        &r,
        "1.2.3 <1.3.0",
        Some("1.2.3"),
        &["1.2.3"],
        &["1.2.3"],
        Options::default(),
    );
    assert!(Range::parse("> invalid").is_err());
    for s in [
        format!("1.2.3 {} <1.3.0", "0".repeat(500_000)),
        prefix.clone(),
    ] {
        assert!(Range::parse(&s).is_err());
        assert!(valid_range(&s).is_none());
        assert!(min_version(&s).is_err());
        assert!(min_satisfying(&["1.2.3"], &s).is_none());
        assert!(max_satisfying(&["1.2.3"], &s).is_none());
    }
    check(
        &format!(">= {prefix}1"),
        ">=1.0.0",
        Some("1.0.0"),
        &["1.2.3"],
        &["1.2.3"],
        Options::default(),
    );
    assert_eq!(
        valid(&format!("{medium}1.2.3{medium}")).as_deref(),
        Some("1.2.3")
    );
    assert!(valid(&format!("{large}1.2.3{large}")).is_none());
    assert_eq!(
        Comparator::parse_with(&format!("{large}<{large}1.2.3{large}"), Options::default())
            .unwrap()
            .to_string(),
        "<1.2.3"
    );
}

#[test]
fn unicode_whitespace_and_utf16_length() {
    for c in ['\u{feff}', '\u{3000}', '\u{a0}', '\u{2001}'] {
        let v = format!("{c}1.2.3{c}");
        assert_eq!(valid(&v).as_deref(), Some("1.2.3"));
        assert_eq!(clean(&format!("{c}=v1.2.3{c}")).as_deref(), Some("1.2.3"));
        assert_eq!(valid_range(&format!(">={v}")).as_deref(), Some(">=1.2.3"));
    }
    assert!(valid("\u{85}1.2.3").is_none());
    assert!(valid_range(">=\u{85}1.2.3").is_none());
    for count in [251, 252] {
        let input = format!("{}1.2.3", "\u{3000}".repeat(count));
        assert_eq!(valid(&input).is_some(), count == 251);
    }
}

#[test]
fn release_bounds() {
    let versions = [
        "0.0.0",
        "0.2.3",
        "0.2.4",
        "0.3.0",
        "1.0.0",
        "1.2.2",
        "1.2.3-dev",
        "1.2.3",
        "1.2.4",
        "1.3.0",
        "1.5.0",
        "2.0.0",
    ];
    type Case<'a> = (&'a str, &'a str, Option<&'a str>, &'a [&'a str]);
    let cases: [Case<'_>; 9] = include!("fixtures/release-bounds.in");
    for (input, expected, minimum, matching) in cases {
        check(
            input,
            expected,
            minimum,
            &versions,
            matching,
            Options::default(),
        );
    }
}

#[test]
fn loose_alternatives() {
    let versions = ["0.0.0", "1.2.3-dev", "1.2.3", "1.5.0", "2.0.0"];
    for opts in modes().filter(|o| o.loose) {
        for (input, expected) in [
            ("1.2.3-dev || 1.2.3-dev= x", "1.2.3-dev"),
            ("1.2.3-dev= 1 || 2.0.0", "2.0.0"),
            ("1.2.3 || 1.2.3= x", "1.2.3"),
        ] {
            check(
                input,
                expected,
                Some(expected),
                &versions,
                &[expected],
                opts,
            );
        }
    }
}
