//! Translated from npm/node-semver test/functions and test/ranges (ISC).
use modpkg_node_semver::*;
use std::cmp::Ordering::*;

fn options(mode: u8) -> Options {
    Options {
        loose: mode & 1 != 0,
        include_prerelease: mode & 2 != 0,
    }
}

#[test]
fn operators() {
    assert_eq!(cmp("1.2.3", "a frog", "4.5.6"), Err(Error::InvalidOperator));
    for (a, b, m) in include!("fixtures/comparisons.in") {
        let check = |x, op, y| cmp_with(x, op, y, options(m)).unwrap();
        assert!(check(a, ">", b));
        assert!(check(b, "<", a));
        assert!(!check(b, ">", a));
        assert!(!check(a, "<", b));
        assert!(check(b, "==", b));
        assert!(check(a, ">=", b));
        assert!(check(b, "<=", a));
        assert!(check(a, "!=", b));
    }
}
#[test]
fn equality() {
    for (a, b, m) in include!("fixtures/equality.in") {
        let check = |op| cmp_with(a, op, b, options(m)).unwrap();
        assert!(check(""));
        assert!(check("="));
        assert!(check("=="));
        assert!(!check("!="));
        assert!(!check("==="));
        assert!(check("!=="));
        let normalize = |x| SemVer::parse_with(x, options(m)).unwrap().to_string();
        assert!(cmp(&normalize(a), "===", &normalize(b)).unwrap());
        assert!(!cmp(&normalize(a), "!==", &normalize(b)).unwrap());
    }
}
#[test]
fn clean_versions() {
    for (s, v) in [
        ("1.2.3", "1.2.3"),
        (" 1.2.3 ", "1.2.3"),
        (" 1.2.3-4 ", "1.2.3-4"),
        (" 1.2.3-pre ", "1.2.3-pre"),
        ("  =v1.2.3   ", "1.2.3"),
        ("v1.2.3", "1.2.3"),
        (" v1.2.3 ", "1.2.3"),
        ("\t1.2.3", "1.2.3"),
        ("0.12.0-dev.1150+3c22cecee", "0.12.0-dev.1150"),
    ] {
        assert_eq!(clean(s).as_deref(), Some(v));
    }
    for s in [">1.2.3", "~1.2.3", "<=1.2.3", "1.2.x"] {
        assert_eq!(clean(s), None);
    }
}
#[test]
fn build_order() {
    let (a, b, c, d) = ("1.0.0", "1.0.0+0", "1.0.0+1", "1.0.0+1.0");
    for (x, y, want) in [
        (a, b, Less),
        (b, b, Equal),
        (b, a, Greater),
        (b, "1.0.0+0.0", Less),
        (b, c, Less),
        (c, b, Greater),
        (d, c, Greater),
    ] {
        assert_eq!(compare_build(x, y), Ok(want));
    }
}
#[test]
fn loose_versions() {
    for (a, b) in [
        ("=1.2.3", "1.2.3"),
        ("01.02.03", "1.2.3"),
        ("1.2.3-beta.01", "1.2.3-beta.1"),
        ("   =1.2.3", "1.2.3"),
        ("1.2.3foo", "1.2.3-foo"),
    ] {
        assert!(SemVer::parse(a).is_err());
        assert_eq!(SemVer::parse_with(a, options(1)).unwrap().to_string(), b);
        assert!(cmp_with(a, "=", b, options(1)).unwrap());
        assert!(eq(a, b).is_err());
        assert!(compare(b, a).is_err());
        assert_eq!(compare_loose(a, b), Ok(Equal));
    }
}
#[test]
fn sorting() {
    let list = ["1.2.3+1", "1.2.3+0", "1.2.3", "5.9.6", "0.1.2"];
    let mut sorted = ["0.1.2", "1.2.3", "1.2.3+0", "1.2.3+1", "5.9.6"];
    assert_eq!(sort(&list).unwrap(), sorted);
    sorted.reverse();
    assert_eq!(rsort(&list).unwrap(), sorted);
}
#[test]
fn satisfying() {
    for (list, r, min, max, m) in [
        (&["1.2.3", "1.2.4"][..], "1.2", "1.2.3", "1.2.4", 0),
        (&["1.2.4", "1.2.3"][..], "1.2", "1.2.3", "1.2.4", 0),
        (
            &["1.2.3", "1.2.4", "1.2.5", "1.2.6"][..],
            "~1.2.3",
            "1.2.3",
            "1.2.6",
            0,
        ),
        (
            &[
                "1.1.0", "1.2.0", "1.2.1", "1.3.0", "2.0.0b1", "2.0.0b2", "2.0.0b3", "2.0.0",
                "2.1.0",
            ][..],
            "~2.0.0",
            "2.0.0",
            "2.0.0",
            1,
        ),
    ] {
        assert_eq!(min_satisfying_with(list, r, options(m)), Some(min));
        assert_eq!(max_satisfying_with(list, r, options(m)), Some(max));
    }
    let invalid = "some frogs and sneks-v2.5.6";
    assert_eq!(min_satisfying(&[], invalid), None);
    assert_eq!(max_satisfying(&[], invalid), None);
}
#[test]
fn comparators() {
    for (r, expected) in include!("fixtures/to-comparators.in") {
        assert_eq!(to_comparators(r).unwrap(), expected, "{r}");
    }
}

#[test]
fn major_minor_patch() {
    for (a, b, c, expected, m) in [
        ("1.2.3", "1.1.3", "1.2.1", 1, 0),
        (" 1.2.3 ", " 1.1.3 ", " 1.2.1 ", 1, 0),
        (" 2.2.3-4 ", " 1.2.3-4 ", " 1.2.2-4 ", 2, 0),
        (" 3.2.3-pre ", " 1.3.3-pre ", " 1.2.3-pre ", 3, 0),
        ("v5.2.3", "v1.5.3", "v1.2.5", 5, 0),
        (" v8.2.3 ", " v1.8.3 ", " v1.2.8 ", 8, 0),
        ("\t13.2.3", "\t1.13.3", "\t1.2.13", 13, 0),
        ("=21.2.3", "=1.21.3", "=1.2.21", 21, 1),
        ("v=34.2.3", "v=1.34.3", "v=1.2.34", 34, 1),
    ] {
        assert_eq!(major_with(a, options(m)), Ok(expected));
        assert_eq!(minor_with(b, options(m)), Ok(expected));
        assert_eq!(patch_with(c, options(m)), Ok(expected));
    }
}
#[test]
fn prerelease_parts() {
    for (input, m, want) in [
        ("1.2.2-alpha.1", 0, Some("alpha.1")),
        ("0.6.1-1", 0, Some("1")),
        ("1.0.0-beta.2", 0, Some("beta.2")),
        ("v0.5.4-pre", 0, Some("pre")),
        ("0.6.1beta", 1, Some("beta")),
        ("1.0.0", 1, None),
        ("~2.0.0-alpha.1", 0, None),
        ("invalid version", 0, None),
    ] {
        assert_eq!(
            prerelease_with(input, options(m)),
            want.map(|s| s.split('.').map(String::from).collect())
        );
    }
}
#[test]
fn reverse_comparison() {
    assert_eq!(rcompare("1.0.0", "1.0.1"), Ok(Greater));
    assert_eq!(rcompare("1.0.0", "1.0.0"), Ok(Equal));
    assert_eq!(rcompare("1.0.0+0", "1.0.0"), Ok(Equal));
    assert_eq!(rcompare("1.0.1", "1.0.0"), Ok(Less));
}
#[test]
fn comparisons_and_predicates() {
    for (pairs, order) in [
        (&include!("fixtures/comparisons.in")[..], Greater),
        (&include!("fixtures/equality.in")[..], Equal),
    ] {
        for &(a, b, m) in pairs {
            for (x, y, expected) in [
                (a, b, order),
                (b, a, order.reverse()),
                (a, a, Equal),
                (b, b, Equal),
            ] {
                assert_eq!(compare_with(x, y, options(m)), Ok(expected));
                let parsed = |v| SemVer::parse_with(v, options(m)).unwrap();
                assert_eq!(parsed(x).cmp(&parsed(y)), expected);
                for (op, ok) in [
                    ("=", expected.is_eq()),
                    ("!=", expected.is_ne()),
                    (">", expected.is_gt()),
                    ("<", expected.is_lt()),
                    (">=", expected.is_ge()),
                    ("<=", expected.is_le()),
                ] {
                    assert_eq!(cmp_with(x, op, y, options(m)), Ok(ok));
                }
                // The upstream fixture calls each named function with its own
                // loose flag, not just the generic operator dispatcher.
                assert_eq!(eq_with(x, y, options(m)), Ok(expected.is_eq()));
                assert_eq!(neq_with(x, y, options(m)), Ok(expected.is_ne()));
                assert_eq!(lt_with(x, y, options(m)), Ok(expected.is_lt()));
                assert_eq!(lte_with(x, y, options(m)), Ok(expected.is_le()));
                assert_eq!(gt_with(x, y, options(m)), Ok(expected.is_gt()));
                assert_eq!(gte_with(x, y, options(m)), Ok(expected.is_ge()));
                assert_eq!(rcompare_with(x, y, options(m)), Ok(expected.reverse()));
                if m == 0 {
                    assert_eq!(eq(x, y), Ok(expected.is_eq()));
                    assert_eq!(neq(x, y), Ok(expected.is_ne()));
                    assert_eq!(lt(x, y), Ok(expected.is_lt()));
                    assert_eq!(gt(x, y), Ok(expected.is_gt()));
                    assert_eq!(gte(x, y), Ok(expected.is_ge()));
                    assert_eq!(lte(x, y), Ok(expected.is_le()));
                }
            }
        }
    }
}

#[test]
fn named_comparisons_reject_invalid_operands_in_each_option_mode() {
    for mode in 0..4 {
        let o = options(mode);
        for (a, b) in [("bad", "1.0.0"), ("1.0.0", "bad")] {
            for cmp in [eq_with, neq_with, lt_with, lte_with, gt_with, gte_with] {
                assert_eq!(cmp(a, b, o), Err(Error::InvalidVersion));
            }
            assert_eq!(rcompare_with(a, b, o), Err(Error::InvalidVersion));
        }
    }
}
