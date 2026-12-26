//! Ported from npm/node-semver test/classes/range.js and test/ranges/*.js (ISC).
use modpkg_node_semver::*;
use std::{borrow::Cow, collections::HashSet, sync::Arc};

#[test]
fn every_option_combination_retains_the_original_range_inputs() {
    let mut modes: [Vec<_>; 4] = std::array::from_fn(|_| Vec::new());
    let mut order = Vec::new();
    for (raw, _, mode) in include!("fixtures/range-parse.in") {
        if modes[mode].is_empty() {
            order.push(mode)
        }
        modes[mode].push(raw);
    }
    assert_eq!(order, [0, 1, 2, 3]);
    assert_eq!(modes[0].len(), 348);
    assert_eq!(modes[0].iter().collect::<HashSet<_>>().len(), 335);
    for mode in &modes[1..] {
        assert_eq!(mode, &modes[0]);
    }
}

#[test]
fn range_constructor_from_range_or_comparator() {
    for options in [
        Options {
            loose: true,
            include_prerelease: false,
        },
        Options {
            loose: false,
            include_prerelease: true,
        },
    ] {
        let r = Range::parse_with("1.2.3", options).unwrap();
        assert!(
            matches!(Range::from_input(&r,options), Ok(Cow::Borrowed(other)) if std::ptr::eq(other,&r))
        );
        assert!(matches!(
            Range::from_input(&r, Options::default()),
            Ok(Cow::Owned(_))
        ));
    }
    let comparator = Comparator::parse_with(">=1.2.3", Options::default()).unwrap();
    let r = Range::from_input(&comparator, Options::default()).unwrap();
    assert_eq!(r.raw, comparator.to_string());
    assert_eq!(r.set[0][0], comparator);
}

#[test]
fn legacy_options_and_strict_vs_loose_ranges() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    for (s, expected) in [
        (">01.02.03", ">1.2.3"),
        (">=01.02.03", ">=1.2.3"),
        ("~1.02.03beta", ">=1.2.3-beta <1.3.0-0"),
    ] {
        assert!(Range::parse(s).is_err());
        let r = Range::parse_with(s, loose).unwrap();
        assert_eq!(r.to_string(), expected);
        assert!(Range::from_input(&r, Options::default()).is_err());
    }
    for (s, expected) in [
        (">= 1.2.3", ">=1.2.3"),
        ("1.2.3", "1.2.3"),
        (">= v1.2.3", ">=1.2.3"),
    ] {
        assert_eq!(Range::parse(s).unwrap().to_string(), expected);
        assert_eq!(
            Range::parse_with(s, Options::default())
                .unwrap()
                .to_string(),
            expected
        );
    }
    assert!(Range::parse_with("sadf||asdf", loose).is_err());
}

#[test]
fn subset_of_itself_object_and_string_forms() {
    let s = "^1";
    let r = Range::parse(s).unwrap();
    assert_eq!(subset(s, s), Ok(true));
    assert_eq!(subset(s, &r), Ok(true));
    assert_eq!(subset(&r, s), Ok(true));
    assert_eq!(subset(&r, &Range::parse(s).unwrap()), Ok(true));
    assert_eq!(subset(&r, &r), Ok(true));
    let mut shared = Range::parse(s).unwrap();
    shared.set.clone_from(&r.set);
    assert!(Arc::ptr_eq(&shared.set[0], &r.set[0]));
    let cloned = r.clone();
    let mut detached = r.clone();
    detached.set = r
        .set
        .iter()
        .map(|group| Arc::from(group.to_vec()))
        .collect();
    assert!(!Arc::ptr_eq(&detached.set[0], &r.set[0]));
    for other in [shared, cloned, detached] {
        assert_eq!(subset(&r, &other), Ok(true));
        assert_eq!(subset(&other, &r), Ok(true));
    }
}

#[test]
fn subset_matrix_with_preparsed_inputs() {
    let rows = include!("fixtures/subset.in");
    assert_eq!(rows.len(), 82);
    for (a, b, expected, include_prerelease) in rows {
        let o = Options {
            loose: false,
            include_prerelease,
        };
        let left = Range::parse_with(a, o).unwrap();
        let right = Range::parse_with(b, o).unwrap();
        assert_eq!(subset_with(&left, b, o), Ok(expected), "{a} subset of {b}");
        assert_eq!(subset_with(a, &right, o), Ok(expected), "{a} subset of {b}");
        assert_eq!(
            subset_with(&left, &right, o),
            Ok(expected),
            "{a} subset of {b}"
        );
    }
}

#[test]
fn intersects_with_comparator_and_range_objects() {
    for loose in [false, true] {
        for (a, b, expected, mode) in include!("fixtures/comparator-intersection.in") {
            let o = Options {
                loose,
                include_prerelease: mode & 2 != 0,
            };
            let left = Comparator::parse_with(a, Options::default()).unwrap();
            let right = Comparator::parse_with(b, Options::default()).unwrap();
            assert_eq!(
                intersects_with(&left, &right, o),
                Ok(expected),
                "{a} vs {b}"
            );
            assert_eq!(
                intersects_with(&right, &left, o),
                Ok(expected),
                "{b} vs {a}"
            );
        }
        for (a, b, expected, mode) in include!("fixtures/range-intersection.in") {
            let o = Options {
                loose,
                include_prerelease: mode & 2 != 0,
            };
            let left = Range::parse(a).unwrap();
            let right = Range::parse(b).unwrap();
            assert_eq!(
                intersects_with(&left, &right, o),
                Ok(expected),
                "{a} vs {b}"
            );
            assert_eq!(
                intersects_with(&right, &left, o),
                Ok(expected),
                "{b} vs {a}"
            );
        }
    }
}

#[test]
fn min_and_max_satisfying() {
    for (versions, range, min, max, loose) in [
        (&["1.2.3", "1.2.4"][..], "1.2", "1.2.3", "1.2.4", false),
        (&["1.2.4", "1.2.3"], "1.2", "1.2.3", "1.2.4", false),
        (
            &["1.2.3", "1.2.4", "1.2.5", "1.2.6"],
            "~1.2.3",
            "1.2.3",
            "1.2.6",
            false,
        ),
        (
            &[
                "1.1.0", "1.2.0", "1.2.1", "1.3.0", "2.0.0b1", "2.0.0b2", "2.0.0b3", "2.0.0",
                "2.1.0",
            ],
            "~2.0.0",
            "2.0.0",
            "2.0.0",
            true,
        ),
    ] {
        let o = Options {
            loose,
            ..Options::default()
        };
        assert_eq!(min_satisfying_with(versions, range, o), Some(min));
        assert_eq!(max_satisfying_with(versions, range, o), Some(max));
    }
    let bad = "some frogs and sneks-v2.5.6";
    assert_eq!(min_satisfying(&[], bad), None);
    assert_eq!(max_satisfying(&[], bad), None);
}

#[test]
fn outside_invalid_direction() {
    assert!(
        outside(
            "1.2.3",
            ">1.5.0",
            "blerg",
            Options {
                loose: true,
                ..Options::default()
            }
        )
        .is_err()
    );
}
