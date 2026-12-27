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
            let left = parse(a);
            let right = parse(b);
            assert_eq!(left.cmp(&right), order, "{a} {b}");
            assert_eq!(right.cmp(&left), order.reverse());
            assert_eq!(left.cmp(&parse(b)), order);
            assert_eq!(right.cmp(&parse(a)), order.reverse());
            assert_eq!(left.cmp(&parse(a)), Ordering::Equal);
            assert_eq!(right.cmp(&parse(b)), Ordering::Equal);
            if order == Ordering::Equal {
                assert_eq!(left.compare_pre(&right), Ordering::Equal);
            }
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
            assert_eq!(
                modpkg_node_semver::satisfies_with(v, r, options(m)),
                expected,
                "{r} {v} {m}"
            );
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
        assert_eq!(
            valid_range_with(r, options(m)).as_deref(),
            expected,
            "{r} {m}"
        );
        if let Some(normalized) = expected {
            assert_eq!(
                valid_range_with(normalized, options(m & 2)).as_deref(),
                expected,
                "round trip {r} {m}"
            );
        }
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
            parse(b).intersects(&parse(a), options(m)),
            expected,
            "{b} {a}"
        );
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
        assert_eq!(parse(b).intersects(&parse(a)), expected, "{b} {a}");
        assert_eq!(parse(a).intersects(&parse(b)), expected, "{a} {b}");
    }
}
#[test]
fn selection() {
    let versions = ["1.2.3", "1.2.0", "1.4.0", "1.4.1-beta.0", "2.0.0"];
    assert_eq!(max_satisfying(&versions, "^1.2"), Some("1.4.0"));
    assert_eq!(min_satisfying(&versions, "^1.2"), Some("1.2.0"));
}
#[test]
fn increments() {
    for (s, r, expected, loose, id, base) in include!("fixtures/increments.in") {
        assert_eq!(
            inc_with(
                s,
                r,
                Options {
                    loose,
                    ..Options::default()
                },
                id,
                base
            )
            .as_deref(),
            expected,
            "{s} {r} {id}"
        );
    }
}
#[test]
fn truncations() {
    for (s, r, expected) in include!("fixtures/truncations.in") {
        assert_eq!(truncate(s, r).as_deref(), expected, "{s} {r}");
    }
}
#[test]
fn valid_versions() {
    for (s, core, pre, build) in include!("fixtures/valid-versions.in") {
        let v = SemVer::parse(s).unwrap();
        assert_eq!(v.core(), core);
        assert_eq!(v.prerelease.join("."), pre);
        assert_eq!(v.build.join("."), build);
    }
}
#[test]
fn invalid_versions() {
    for (s, reason, o) in include!("fixtures/invalid-versions.in") {
        assert!(SemVer::parse_with(s, options(o)).is_err(), "{reason}");
    }
}
#[test]
fn outside_ranges() {
    for (cases, direction, expected) in [
        (&include!("fixtures/version-gt-range.in")[..], ">", true),
        (&include!("fixtures/version-lt-range.in")[..], "<", true),
        (
            &include!("fixtures/version-not-gt-range.in")[..],
            ">",
            false,
        ),
        (
            &include!("fixtures/version-not-lt-range.in")[..],
            "<",
            false,
        ),
    ] {
        for &(r, v, o) in cases {
            assert_eq!(
                outside(v, r, direction, options(o)),
                Ok(expected),
                "{v} {direction} {r}"
            );
            let check = if direction == ">" { gtr_with } else { ltr_with };
            assert_eq!(check(v, r, options(o)), Ok(expected), "{v} {direction} {r}");
        }
    }
}
#[test]
fn minimum_and_diff() {
    assert_eq!(
        min_version(">1.2.3-alpha.1").unwrap().unwrap().to_string(),
        "1.2.3-alpha.1.0"
    );
    assert_eq!(min_version(">1.2.3 <1.2.4"), Ok(None));
    assert_eq!(diff("1.0.0-1", "1.1.1"), Ok(Some("major")));
    assert_eq!(diff("1.2.3", "1.2.4-beta"), Ok(Some("prepatch")));
}

#[test]
fn subset_ranges() {
    for (a, b, expected, include_prerelease) in include!("fixtures/subset.in") {
        assert_eq!(
            subset_with(
                a,
                b,
                Options {
                    include_prerelease,
                    loose: false
                }
            ),
            Ok(expected),
            "{a} subset of {b}"
        );
    }
}
#[test]
fn version_difference() {
    for (a, b, expected) in include!("fixtures/diff.in") {
        assert_eq!(diff(a, b), Ok(expected));
    }
    assert!(diff("bad", "1.2.3").is_err());
}
#[test]
fn minimum_version() {
    for (r, expected) in include!("fixtures/min-version.in") {
        assert_eq!(
            min_version(r).unwrap().map(|v| v.to_string()).as_deref(),
            expected,
            "{r}"
        );
    }
}
#[test]
fn coercion() {
    use modpkg_node_semver::{CoerceInput, coerce_input};
    let opts = Options::default();
    for input in [
        CoerceInput::Null,
        CoerceInput::Object,
        CoerceInput::Function,
    ] {
        assert!(coerce_input(input, opts, false).is_none());
    }
    let v = SemVer::parse("1.2.3").unwrap();
    assert!(std::ptr::eq(
        coerce_input(CoerceInput::Version(&v), opts, false)
            .unwrap()
            .as_ref(),
        &v
    ));
    assert_eq!(
        coerce_input(CoerceInput::Number(10.0), opts, false)
            .unwrap()
            .to_string(),
        "10.0.0"
    );
    for (s, pre, want) in [
        ("42.6.7.9.3-alpha", false, "42.6.7"),
        ("42.6.7-alpha+rev.1", true, "42.6.7-alpha"),
        ("v2", false, "2.0.0"),
    ] {
        let v = coerce_input(
            CoerceInput::Text(s),
            Options {
                include_prerelease: pre,
                ..opts
            },
            false,
        )
        .unwrap();
        assert_eq!(
            modpkg_node_semver::valid_with(v.as_ref(), opts).as_deref(),
            Some(want)
        );
    }
    for (s, expected, rtl, include_prerelease) in include!("fixtures/coerce.in") {
        let actual = coerce_with(
            s,
            Options {
                include_prerelease,
                loose: false,
            },
            rtl,
        );
        let expected = expected.map(|v| SemVer::parse(v).unwrap());
        assert_eq!(actual, expected, "{s}");
        if let (Some(a), Some(e)) = (actual, expected) {
            assert_eq!(a.compare_build(&e), Ordering::Equal, "{s}");
        }
    }
}
#[test]
fn simplified_ranges() {
    let versions = [
        "1.0.0", "1.0.1", "1.0.2", "1.0.3", "1.0.4", "1.1.0", "1.1.1", "1.1.2", "1.2.0", "1.2.1",
        "1.2.2", "1.2.3", "1.2.4", "1.2.5", "2.0.0", "2.0.1", "2.1.0", "2.1.1", "2.1.2", "2.2.0",
        "2.2.1", "2.2.2", "2.3.0", "2.3.1", "2.4.0", "3.0.0", "3.1.0", "3.2.0", "3.3.0",
    ];
    for (r, expected) in [
        ("1.x", "1.x"),
        ("1.0.0 || 1.0.1 || 1.0.2 || 1.0.3 || 1.0.4", "<=1.0.4"),
        (">=3.0.0 <3.1.0", "3.0.0"),
        ("3.0.0 || 3.1 || 3.2 || 3.3", ">=3.0.0"),
        ("1 || 2 || 3", "*"),
        ("2.1 || 2.2 || 2.3", "2.1.0 - 2.3.1"),
    ] {
        assert_eq!(simplify(&versions, r).as_deref(), Ok(expected));
        assert_eq!(
            simplify(&versions, &Range::parse(r).unwrap()).as_deref(),
            Ok(expected)
        );
    }
}

#[test]
fn intersects_in_both_directions_and_modes() {
    for &(a, b, expected, m) in include!("fixtures/comparator-intersection.in")
        .iter()
        .chain(include!("fixtures/range-intersection.in").iter())
    {
        for loose in [false, true] {
            let o = Options {
                loose,
                ..options(m)
            };
            for (x, y) in [(a, b), (b, a)] {
                assert_eq!(
                    intersects_with(x, y, o),
                    Ok(expected),
                    "{x} intersects {y} {o:?}"
                );
            }
        }
    }
}

#[test]
fn class_increments_preserve_build() {
    for (input, kind, expected, loose, id, base) in include!("fixtures/increments.in") {
        let o = Options {
            loose,
            ..Options::default()
        };
        let result = SemVer::parse_with(input, o).and_then(|mut v| {
            let build = v.build.clone();
            v.inc(kind, id, base, o)?;
            assert_eq!(v.build, build);
            Ok(v.to_string())
        });
        assert_eq!(result.ok().as_deref(), expected, "{input} {kind} {id}");
    }
}
