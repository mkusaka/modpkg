//! Translated fixture matrices from npm/node-semver (see package.metadata.upstream).
use modpkg_node_semver::*;
use std::cmp::Ordering;
fn options(mode: u8) -> Options {
    Options {
        loose: mode & 1 != 0,
        include_prerelease: mode & 2 != 0,
    }
}
#[test]
fn comparisons() {
    for (pairs, order) in [
        (&include!("fixtures/comparisons.in")[..], Ordering::Greater),
        (&include!("fixtures/equality.in")[..], Ordering::Equal),
    ] {
        for &(a, b, m) in pairs {
            let parse = |v| SemVer::parse_with(v, options(m)).unwrap();
            assert_eq!(parse(a).cmp(&parse(b)), order, "{a} {b}");
        }
    }
}
#[test]
fn satisfies_matrix() {
    for (pairs, expected) in [
        (&include!("fixtures/range-include.in")[..], true),
        (&include!("fixtures/range-exclude.in")[..], false),
    ] {
        for &(r, v, m) in pairs {
            let actual = Range::parse_with(r, options(m)).is_ok_and(|range| {
                SemVer::parse_with(v, options(m)).is_ok_and(|version| range.test(&version))
            });
            assert_eq!(actual, expected, "{r} {v} {m}");
        }
    }
}
#[test]
fn range_parse() {
    let mut failed = 0;
    for (r, expected, m) in include!("fixtures/range-parse.in") {
        let actual = Range::parse_with(r, options(m)).ok().map(|r| {
            if r.to_string().is_empty() {
                "*".to_string()
            } else {
                r.to_string()
            }
        });
        if actual.as_deref() != expected {
            eprintln!("{r:?} {m} {actual:?} != {expected:?}");
            failed += 1;
        }
    }
    assert_eq!(failed, 0);
}
#[test]
fn comparator_intersection() {
    for (a, b, expected, m) in include!("fixtures/comparator-intersection.in") {
        let parse = |s| Comparator::parse_with(s, options(m)).unwrap();
        assert_eq!(
            parse(a).intersects(&parse(b), options(m)),
            expected,
            "{a} {b}"
        );
    }
}
#[test]
fn range_intersection() {
    for (a, b, expected, m) in include!("fixtures/range-intersection.in") {
        let parse = |s| Range::parse_with(s, options(m)).unwrap();
        assert_eq!(parse(a).intersects(&parse(b)), expected, "{a} {b}");
    }
}
#[test]
fn selection() {
    let versions = ["1.2.3", "1.2.0", "1.4.0", "1.4.1-beta.0", "2.0.0"];
    assert_eq!(max_satisfying(&versions, "^1.2"), Some("1.4.0"));
    assert_eq!(min_satisfying(&versions, "^1.2"), Some("1.2.0"));
}
