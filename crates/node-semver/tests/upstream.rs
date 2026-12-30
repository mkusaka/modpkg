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
            assert_eq!(left.compare_str(b), Ok(order));
            assert_eq!(right.compare_str(a), Ok(order.reverse()));
            assert_eq!(left.compare_str(a), Ok(Ordering::Equal));
            assert_eq!(right.compare_str(b), Ok(Ordering::Equal));
            if order == Ordering::Equal {
                assert_eq!(left.compare_pre(&right), Ordering::Equal);
            }
        }
    }
}
// npm/node-semver@10745038 test/classes/semver.js, "compare main vs pre",
// "compareBuild" and "comparisons" with raw string operands.
#[test]
fn compare_components_as_strings() {
    use Ordering::{Equal, Greater, Less};
    let stable = SemVer::parse("1.2.3").unwrap();
    for (raw, expected) in [
        ("2.3.4", Less),
        ("1.2.4", Less),
        ("0.1.2", Greater),
        ("1.2.2", Greater),
        ("1.2.3-pre", Equal),
    ] {
        assert_eq!(stable.compare_main_str(raw), Ok(expected));
    }
    let pre = SemVer::parse("1.2.3-alpha.0.pr.1").unwrap();
    for (raw, expected) in [
        ("9.9.9-alpha.0.pr.1", Equal),
        ("1.2.3", Less),
        ("1.2.3-alpha.0.pr.2", Less),
        ("1.2.3-alpha.0.2", Greater),
    ] {
        assert_eq!(pre.compare_pre_str(raw), Ok(expected));
    }
    let build = SemVer::parse("1.0.0+0").unwrap();
    assert_eq!(build.compare_build_str("1.0.0+0.0"), Ok(Less));
    assert!(stable.compare_str("bad").is_err());

    let raw = format!("1.2.3{}", "a".repeat(MAX_LENGTH - 5));
    let loose = SemVer::parse_with(&raw, options(1)).unwrap();
    let normalized = loose.to_string();
    assert_eq!(normalized.len(), MAX_LENGTH + 1);
    assert_eq!(loose.compare_str(&normalized), Ok(Equal));
    assert!(loose.compare_main_str(&normalized).is_err());
}

#[test]
fn satisfies_matrix() {
    for (pairs, expected) in [
        (&include!("fixtures/range-include.in")[..], true),
        (&include!("fixtures/range-exclude.in")[..], false),
    ] {
        for &(r, v, m) in pairs {
            let actual = Range::parse_with(r, options(m)).is_ok_and(|range| {
                assert_eq!(range.test_str(v), expected, "{r} {v} {m}");
                let opts = options(m);
                assert_eq!(satisfies_input(v, &range, opts), expected, "{r} {v} {m}");
                SemVer::parse_with(v, opts).is_ok_and(|version| {
                    let both = satisfies_input(&version, &range, opts);
                    assert_eq!(both, expected, "{r} {v} {m}");
                    assert_eq!(satisfies_input(&version, r, opts), both);
                    range.test(&version)
                })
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
    // npm/node-semver@10745038 test/functions/inc.js and test/classes/semver.js
    // use the same test/fixtures/increments.js for functional and mutating calls.
    for (s, r, expected, loose, id, base) in include!("fixtures/increments.in") {
        let opts = Options {
            loose,
            ..Options::default()
        };
        let actual = inc_with(s, r, opts, id, base);
        assert_eq!(actual.as_deref(), expected, "{s} {r} {id}");
        let Ok(mut version) = RawSemVer::parse_with(s, opts) else {
            assert_eq!(expected, None, "{s}");
            continue;
        };
        let copy = inc_input(&version, r, opts, id, base);
        assert_eq!(copy.as_deref(), expected, "{s} {r} {id}");
        assert_eq!(version.raw(), s);
        let build = version.parsed().build.clone();
        let result = version.inc(r, id, base);
        if let Some(next) = expected {
            result.unwrap();
            assert_eq!(version.version(), next, "{s} {r} {id}");
            assert_eq!(version.parsed().build, build);
        } else {
            assert!(result.is_err(), "{s} {r} {id}");
            assert_eq!(version.raw(), s);
        }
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
            // npm/node-semver@10745038 test/ranges/outside.js, all four
            // positive and negative fixture sets with mixed input forms.
            let opts = options(o);
            let version = SemVer::parse_with(v, opts).unwrap();
            let range = Range::parse_with(r, opts).unwrap();
            for result in [
                outside_input(&version, &range, direction, opts),
                outside_input(&version, r, direction, opts),
                outside_input(v, &range, direction, opts),
            ] {
                assert_eq!(result, Ok(expected), "{v} {direction} {r} {opts:?}");
            }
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
    // npm/node-semver@10745038 test/functions/diff.js "diff versions test",
    // extended to SemVer objects and mixed operands.
    for (a, b, expected) in include!("fixtures/diff.in") {
        assert_eq!(diff(a, b), Ok(expected));
        let left = SemVer::parse(a).unwrap();
        let right = SemVer::parse(b).unwrap();
        assert_eq!(diff_input(&left, &right), Ok(expected));
        assert_eq!(diff_input(&right, &left), Ok(expected));
        assert_eq!(diff_input(a, &right), Ok(expected));
        assert_eq!(diff_input(&left, b), Ok(expected));
    }
    assert!(diff("bad", "1.2.3").is_err());
    let beta = SemVer::parse_with("01.02.03beta", options(1)).unwrap();
    assert_eq!(diff_input(&beta, "1.2.3"), Ok(Some("patch")));
    assert!(diff_input(&beta, "bad").is_err());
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
