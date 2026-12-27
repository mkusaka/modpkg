//! Typed cases from npm/node-semver test/functions and test/classes (ISC).
use modpkg_node_semver::*;
use std::borrow::Cow;

#[test]
fn invalid_input_returns_none_or_an_explicit_error() {
    for (raw, reason, mode) in include!("fixtures/invalid-versions.in") {
        let opts = Options {
            loose: mode & 1 != 0,
            include_prerelease: mode & 2 != 0,
        };
        assert!(parse_with(raw, opts).is_none(), "{reason}");
        assert_eq!(valid_with(raw, opts), None, "{reason}");
        assert_eq!(
            SemVer::parse_with(raw, opts),
            Err(Error::InvalidVersion),
            "{reason}"
        );
    }
    for raw in ["bad", "1.2.3.4", "NOT VALID", "Infinity.NaN.Infinity"] {
        assert_eq!(SemVer::parse(raw), Err(Error::InvalidVersion));
    }
}

#[test]
fn parse_and_validate_objects() {
    assert_eq!(*parse("1.2.3").unwrap(), SemVer::parse("1.2.3").unwrap());
    assert_eq!(valid("1.2.3").as_deref(), Some("1.2.3"));
    let v = SemVer::parse("4.5.6").unwrap();
    assert!(matches!(parse(&v),Some(Cow::Borrowed(s)) if std::ptr::eq(s,&v)));
    assert_eq!(valid_with(&v, false).as_deref(), Some("4.5.6"));
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let expected = SemVer::parse_with("4.2.0", loose).unwrap();
    assert_eq!(*parse_with("4.2.0", true).unwrap(), expected);
    assert_eq!(*parse_with("4.2.0", loose).unwrap(), expected);
    assert_eq!(valid_with("4.2.0foo", true).as_deref(), Some("4.2.0-foo"));
    assert_eq!(valid_with("4.2.0foo", loose).as_deref(), Some("4.2.0-foo"));
}

#[test]
fn long_build_id() {
    for version in [
        "1.1.1",
        "9007199254740991.9007199254740991.9007199254740991",
    ] {
        let raw = format!("{version}-928490632884417731e7af463c92b034d6a78268fc993bcb88a57944");
        assert_eq!(valid(&raw), Some(raw));
    }
}

#[test]
fn truncate_frozen_semver_and_prerelease_builds() {
    for (raw, kind, wanted) in include!("fixtures/truncations.in") {
        assert_eq!(truncate(raw, kind).as_deref(), wanted);
        let parsed = parse(raw);
        assert_eq!(
            parsed.as_deref().and_then(|v| truncate(v, kind)).as_deref(),
            wanted
        );
    }
    for (raw, _, _, _) in include!("fixtures/valid-versions.in") {
        let parsed = SemVer::parse(raw).unwrap();
        for what in ["prerelease", "prepatch", "preminor", "premajor"] {
            let actual = truncate(raw, what).unwrap();
            assert_eq!(actual, parsed.to_string());
            assert_eq!(truncate(&parsed, what).unwrap(), actual);
            assert!(parse(&actual).unwrap().build.is_empty());
        }
    }
}

#[test]
fn invalid_ranges_never_satisfy() {
    for (range, version) in [
        ("blerg", "1.2.3"),
        ("git+https://user:password0123@github.com/foo", "123.0.0"),
        ("^1.2.3", "2.0.0-pre"),
        ("0.x", ""),
        ("*", ""),
    ] {
        assert!(!satisfies(version, range));
    }
}

#[test]
fn comparator_objects_and_invalid_versions() {
    let opts = Options::default();
    let c = Comparator::parse_with(">=1.2.3", opts).unwrap();
    assert!(c.test_str("1.2.4", opts));
    let c2 = c.clone();
    assert!(c2.test_str("1.2.4", opts));
    let c3 = Comparator::parse_with(&c.to_string(), true.into()).unwrap();
    assert!(c3.test_str("1.2.4", true.into()));
    assert!(!c2.test_str("not a version string", opts));
    let any = Comparator::parse_with("", opts).unwrap();
    assert!(any.test_str("1.2.3", opts));
    assert!(c.intersects(&any, opts));
    assert!(c.test_version(any.semver.as_ref()));
}

#[test]
fn constructor_preserves_identity_for_matching_options() {
    let opts = Options {
        loose: true,
        include_prerelease: true,
    };
    let v = SemVer::parse_with("1.2.3", opts).unwrap();
    assert!(std::ptr::eq(
        SemVer::from_version(&v, opts).unwrap().as_ref(),
        &v
    ));
    let other = SemVer::from_version(&v, Options::default()).unwrap();
    assert!(!std::ptr::eq(other.as_ref(), &v));
    assert_eq!(other.as_ref(), &v);
}

#[test]
fn missing_comparator() {
    let opts = Options::default();
    for text in [">1.0.0", ">=1.2.3"] {
        let comparator = Comparator::parse_with(text, opts).unwrap();
        assert_eq!(
            comparator
                .try_intersects(None, opts)
                .unwrap_err()
                .to_string(),
            "a Comparator is required"
        );
        assert!(comparator.try_intersects(Some(&comparator), opts).unwrap());
    }
}
#[test]
fn missing_range() {
    let range = Range::parse("1.0.0").unwrap();
    assert_eq!(
        range.try_intersects(None).unwrap_err().to_string(),
        "a Range is required"
    );
    assert!(range.try_intersects(Some(&range)).unwrap());
}
#[test]
fn normalized_comparator_errors() {
    let raw = "\t1.2.3-dev=\n1 ";
    assert_eq!(
        Range::parse(raw).unwrap_err().to_string(),
        "Invalid comparator: 1.2.3-dev=1"
    );
    assert_eq!(
        Range::parse_with(raw, true.into()).unwrap_err().to_string(),
        "Invalid SemVer Range: 1.2.3-dev= 1"
    );
}
