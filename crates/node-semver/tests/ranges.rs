//! Ported from npm/node-semver test/classes/range.js and test/ranges/*.js (ISC).
use modpkg_node_semver::*;
use std::{borrow::Cow, collections::HashSet, sync::Arc};

// Extend npm/node-semver 10745038 test/classes/comparator.js:7-22.
#[test]
fn comparator_bounds_inherit_only_the_loose_flag() {
    for loose in [false, true] {
        let options = Options {
            loose,
            include_prerelease: true,
        };
        let cmp = Comparator::parse_with(">= v1.2.3", options).unwrap();
        assert_eq!(cmp.to_string(), ">=1.2.3");
        assert!(cmp.test_str("1.2.4", options));
        assert!(!cmp.test_str("not a version string", options));
        let bound = cmp.semver.as_ref().unwrap();
        assert_eq!(bound.options.loose, loose);
        assert!(!bound.options.include_prerelease);
        let rebuilt = SemVer::from_version(bound, options).unwrap();
        assert!(matches!(rebuilt, Cow::Owned(_)));
        let range = Range::parse_with(">=1.2.3", options).unwrap();
        assert!(range.test(&SemVer::parse("1.2.4-beta").unwrap()));
    }
}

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

// Extend npm/node-semver 10745038 test/fixtures/range-parse.js:133-134
// with the loose numeric spellings handled by classes/range.js replaceCaret.
#[test]
fn caret_bounds_distinguish_literal_and_padded_zero_components() {
    let loose = Options {
        loose: true,
        include_prerelease: false,
    };
    for (input, upper, inside) in [
        ("^0.0.1-beta", "0.0.2", "0.0.1"),
        ("^0.00.1-beta", "0.1.0", "0.0.2"),
        ("^00.0.1-beta", "1.0.0", "0.1.0"),
    ] {
        let range = Range::parse_with(input, loose).unwrap();
        assert_eq!(range.to_string(), format!(">=0.0.1-beta <{upper}-0"));
        assert!(range.test(&SemVer::parse(inside).unwrap()));
        assert!(!satisfies_with(upper, input, loose));
    }
    let all = Options {
        include_prerelease: true,
        ..loose
    };
    let spec = "^00.02.x";
    assert_eq!(
        valid_range_with(spec, all).as_deref(),
        Some(">=0.2.0-0 <1.0.0-0")
    );
    assert!(satisfies_with("0.3.0-rc.1", spec, all));
    assert!(!satisfies_with("0.3.0-rc.1", spec, loose));
    assert!(!satisfies_with("1.0.0-rc.1", spec, all));
    for invalid in ["^0.00.1-beta", "^00.0.1-beta", spec] {
        assert_eq!(valid_range(invalid), None);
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
        assert_eq!(subset_with(a, b, o), Ok(expected), "{a} subset of {b}");
        assert_eq!(subset_with(&left, b, o), Ok(expected), "{a} subset of {b}");
        assert_eq!(subset_with(a, &right, o), Ok(expected), "{a} subset of {b}");
        assert_eq!(
            subset_with(&left, &right, o),
            Ok(expected),
            "{a} subset of {b}"
        );
    }
}

// Extend npm/node-semver 10745038 classes/comparator.js and classes/range.js
// coverage for string equality at the JavaScript numeric precision boundary.
#[test]
fn normalized_comparators_distinguish_equal_precedence_prereleases() {
    let a = "1.0.0-9007199254740992";
    let b = "1.0.0-9007199254740993";
    assert_eq!(SemVer::parse(a).unwrap(), SemVer::parse(b).unwrap());
    let options = Options::default();
    for (x, y, expected) in [
        (a, b, false),
        (b, a, false),
        (a, a, true),
        ("1.0.0+x", "1.0.0+y", true),
    ] {
        let left = format!("<={x}");
        let right = format!(">={y}");
        let low = Comparator::parse_with(&left, options).unwrap();
        let high = Comparator::parse_with(&right, options).unwrap();
        assert_eq!(low.intersects(&high, options), expected);
        assert_eq!(high.intersects(&low, options), expected);
        let lhs = Range::parse(&left).unwrap();
        let rhs = Range::parse(&right).unwrap();
        assert_eq!(lhs.intersects(&rhs), expected);
        assert_eq!(rhs.intersects(&lhs), expected);
    }
    let distinct = format!(">={a} >={b}");
    assert_eq!(Range::parse(&distinct).unwrap().to_string(), distinct);
    let duplicate = Range::parse(">=1.0.0+x >=1.0.0+y").unwrap();
    assert_eq!(duplicate.to_string(), ">=1.0.0");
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

// Additional differential cases verified against the pinned node-semver.
#[test]
fn simplify_invalid_range_and_singleton() {
    assert_eq!(
        simplify(&["1.0.0", "2.0.0"], "not-a-range").as_deref(),
        Ok("")
    );
    assert_eq!(simplify(&["foo"], "*").as_deref(), Ok(""));
    assert_eq!(simplify(&["foo", "1.0.0"], "*"), Err(Error::InvalidVersion));
    assert_eq!(
        simplify_with(
            &["01.0.0", "2.0.0"],
            ">=01.0.0",
            Options {
                loose: true,
                ..Options::default()
            }
        )
        .as_deref(),
        Ok("*")
    );
}

#[test]
fn minimum_version_drops_comparator_build_metadata() {
    for (range, expected) in [
        (">1.0.0+build", "1.0.1"),
        (">=v1.0.0+build", "1.0.0"),
        (">1.0.0-pre+build", "1.0.0-pre.0"),
        (">=01.0.0+build", "1.0.0"),
    ] {
        let v = min_version_with(
            range,
            Options {
                loose: true,
                ..Options::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(v.to_string(), expected);
        assert!(v.build.is_empty());
    }
}

#[test]
fn wildcard_patch_prerelease_is_checked_before_expansion() {
    for (suffix, strict, loose) in [
        ("-beta", true, true),
        ("-", false, true),
        ("-bad/", false, false),
        ("-01", false, true),
        ("pre", false, true),
        ("-a..b", false, false),
    ] {
        for (is_loose, valid) in [(false, strict), (true, loose)] {
            let o = Options {
                loose: is_loose,
                include_prerelease: false,
            };
            let expected = valid.then_some(">=1.0.0 <1.1.0-0");
            for prefix in ["1.0.x", "~1.0.*", "~>1.0.X"] {
                let raw = format!("{prefix}{suffix}");
                assert_eq!(
                    valid_range_with(&raw, o).as_deref(),
                    expected,
                    "{raw} {o:?}"
                );
            }
        }
    }
}

#[test]
fn wildcard_order_is_enforced_only_by_plain_xranges() {
    for loose in [false, true] {
        let o = Options {
            loose,
            include_prerelease: false,
        };
        for raw in ["1.x.2", "x.1.2", "=1.x.2", ">1.x.2"] {
            assert_eq!(valid_range_with(raw, o), None, "{raw} {o:?}");
        }
        for (raw, expected) in [
            ("^1.x.2", ">=1.0.0 <2.0.0-0"),
            ("~1.x.2", ">=1.0.0 <2.0.0-0"),
            ("^x.1.2", "*"),
            ("~x.1.2", "*"),
            ("1.x.2 - 2.x.4", ">=1.0.0 <3.0.0-0"),
        ] {
            assert_eq!(
                valid_range_with(raw, o).as_deref(),
                Some(expected),
                "{raw} {o:?}"
            );
        }
    }
}

#[test]
fn comparator_normalization_order() {
    for (raw, expected) in [
        ("==x", "*"),
        ("==1", ">=1.0.0 <2.0.0-0"),
        ("~ > 1.2.3", ">=1.2.3 <1.3.0-0"),
        ("~= 1.2.3", ">=1.2.3 <1.3.0-0"),
        ("^= 1.2.3", ">=1.2.3 <2.0.0-0"),
        (">=v0.0.0", ">=0.0.0"),
        (">=0.0.0+build", "*"),
    ] {
        assert_eq!(valid_range(raw).as_deref(), Some(expected), "{raw}");
    }
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    for (raw, expected) in [
        ("1.2.3 - broken", "1.2.3"),
        ("broken - 1.2.3", "1.2.3"),
        (">==0.0.0", ">=0.0.0"),
        ("==1.2.3", "1.2.3"),
    ] {
        assert_eq!(valid_range(raw), None, "{raw}");
        assert_eq!(
            valid_range_with(raw, loose).as_deref(),
            Some(expected),
            "{raw}"
        );
    }
}

#[test]
fn formatted_value_is_lazy_and_cached() {
    let r = modpkg_node_semver::Range::parse(">= v1.2.3").unwrap();
    assert_eq!(r.formatted(), None);
    assert_eq!(r.format(), ">=1.2.3");
    assert_eq!(r.formatted(), Some(">=1.2.3"));
    assert!(std::ptr::eq(r.format(), r.format()));
}

// Extend npm/node-semver 10745038 test/ranges/min-version.js. Even loose
// ranges construct strict, build-free version objects when computing their minimum.
#[test]
fn minimum_version_reparses_normalized_comparators_in_strict_mode() {
    let options = Options {
        loose: true,
        include_prerelease: true,
    };
    for (range, expected) in [
        (">=01.02.03", "1.2.3"),
        ("^01.02.03", "1.2.3"),
        (">=01.02.03-rc1+abc", "1.2.3-rc1"),
        (">01.02.03-rc1", "1.2.3-rc1.0"),
        (">=0.0.0-0", "0.0.0"),
        ("<2.0.0-09007199254740992", "0.0.0"),
        ("* || >=3.2.1-09007199254740992", "0.0.0"),
    ] {
        let v = min_version_with(range, options).unwrap().unwrap();
        assert_eq!(v.to_string(), expected, "{range}");
        assert_eq!(v.options, Options::default(), "{range}");
        assert!(v.build.is_empty(), "{range}");
    }
    // The loose prerelease component is not normalized into a safe integer.
    // The strict reparse therefore fails, including for ignored upper bounds.
    for input in [
        ">=01.02.03-09007199254740992",
        ">=1 <2.0.0-09007199254740992",
        "<2.0.0-09007199254740992 >=1.0.0",
        "1 || >=3.2.1-09007199254740992",
    ] {
        assert_eq!(
            min_version_with(input, options),
            Err(Error::InvalidVersion),
            "{input}"
        );
    }
}

#[test]
fn minimum_version_only_reparses_incremented_candidate_for_different_options() {
    let range = ">1.2.9007199254740991";
    assert_eq!(
        min_version(range).unwrap().unwrap().to_string(),
        "1.2.9007199254740992"
    );
    for (loose, include_prerelease) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            min_version_with(
                range,
                Options {
                    loose,
                    include_prerelease
                }
            ),
            Err(Error::InvalidVersion)
        );
    }
}

// npm/node-semver 10745038 classes/range.js: Range.intersects receives its
// own options, independent of the options used to construct either input.
#[test]
fn range_intersection_does_not_inherit_constructor_prerelease_flags() {
    let inclusive = Options {
        include_prerelease: true,
        ..Default::default()
    };
    for left in [Options::default(), inclusive] {
        for right in [Options::default(), inclusive] {
            for (a, b, default_result) in [
                (">=0.0.0-alpha", "<0.0.0", false),
                ("0.0.0-alpha", "<0.0.0", false),
                (">=1.0.0-0 <1.0.0", ">=1.0.0-0", true),
            ] {
                let x = Range::parse_with(a, left).unwrap();
                let y = Range::parse_with(b, right).unwrap();
                assert_eq!(
                    x.intersects(&y),
                    default_result,
                    "{a} {b} {left:?} {right:?}"
                );
                assert_eq!(y.intersects(&x), default_result);
                assert!(x.intersects_with(&y, inclusive));
                assert!(y.intersects_with(&x, inclusive));
                assert_eq!(x.intersects_with(&y, Options::default()), default_result);
                assert_eq!(intersects(a, b), Ok(default_result));
                assert_eq!(intersects_with(a, b, inclusive), Ok(true));
            }
        }
    }
}
