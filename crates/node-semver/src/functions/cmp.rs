use crate::{Error, Options, SemVer, VersionInput, compare_input, compare_with};
use std::cmp::Ordering;
pub fn cmp(a: &str, op: &str, b: &str) -> Result<bool, Error> {
    cmp_with(a, op, b, Options::default())
}
pub fn cmp_with(a: &str, op: &str, b: &str, o: Options) -> Result<bool, Error> {
    cmp_input(a, op, b, o)
}

/// Strict equality compares strings verbatim and parsed operands by their
/// normalized version field. Other operators compare SemVer precedence.
pub fn cmp_input<'a>(
    a: impl Into<VersionInput<'a>>,
    op: &str,
    b: impl Into<VersionInput<'a>>,
    options: Options,
) -> Result<bool, Error> {
    let (a, b) = (a.into(), b.into());
    // Dispatch before parsing operands so an unknown operator wins.
    let order = || compare_input(a, b, options);
    Ok(match op {
        "===" => a.strict_text() == b.strict_text(),
        "!==" => a.strict_text() != b.strict_text(),
        "" | "=" | "==" => order()?.is_eq(),
        "!=" => !order()?.is_eq(),
        ">" => order()?.is_gt(),
        ">=" => order()?.is_ge(),
        "<" => order()?.is_lt(),
        "<=" => order()?.is_le(),
        _ => return Err(Error::InvalidOperator),
    })
}
pub fn compare_loose(a: &str, b: &str) -> Result<Ordering, Error> {
    let o = Options {
        loose: true,
        include_prerelease: false,
    };
    compare_with(a, b, o)
}
pub fn compare_build(a: &str, b: &str) -> Result<Ordering, Error> {
    compare_build_with(a, b, Options::default())
}
pub fn compare_build_with(a: &str, b: &str, options: Options) -> Result<Ordering, Error> {
    compare_build_input(a, b, options)
}
pub fn compare_build_input<'a>(
    a: impl Into<VersionInput<'a>>,
    b: impl Into<VersionInput<'a>>,
    options: Options,
) -> Result<Ordering, Error> {
    let left = a.into().construct(options)?;
    let right = b.into().construct(options)?;
    Ok(left.compare_build(&right))
}
pub fn rcompare(a: &str, b: &str) -> Result<Ordering, Error> {
    rcompare_with(a, b, Options::default())
}
pub fn rcompare_with(a: &str, b: &str, options: Options) -> Result<Ordering, Error> {
    compare_with(b, a, options)
}
fn sorted<'a>(list: &[&'a str], reverse: bool, options: Options) -> Result<Vec<&'a str>, Error> {
    // Array.sort never calls the comparator for a singleton.
    if list.len() < 2 {
        return Ok(list.to_vec());
    }
    let mut pairs = list
        .iter()
        .map(|&s| SemVer::parse_with(s, options).map(|v| (v, s)))
        .collect::<Result<Vec<_>, _>>()?;
    pairs.sort_by(|a, b| {
        if reverse {
            b.0.compare_build(&a.0)
        } else {
            a.0.compare_build(&b.0)
        }
    });
    Ok(pairs.into_iter().map(|(_, s)| s).collect())
}
pub fn sort<'a>(list: &[&'a str]) -> Result<Vec<&'a str>, Error> {
    sort_with(list, Options::default())
}
pub fn sort_with<'a>(list: &[&'a str], options: Options) -> Result<Vec<&'a str>, Error> {
    sorted(list, false, options)
}
pub fn rsort<'a>(list: &[&'a str]) -> Result<Vec<&'a str>, Error> {
    rsort_with(list, Options::default())
}
pub fn rsort_with<'a>(list: &[&'a str], options: Options) -> Result<Vec<&'a str>, Error> {
    sorted(list, true, options)
}
pub fn eq(a: &str, b: &str) -> Result<bool, Error> {
    eq_with(a, b, Options::default())
}
pub fn eq_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    cmp_with(a, "=", b, options)
}
pub fn neq(a: &str, b: &str) -> Result<bool, Error> {
    neq_with(a, b, Options::default())
}
pub fn neq_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    cmp_with(a, "!=", b, options)
}
pub fn gt(a: &str, b: &str) -> Result<bool, Error> {
    gt_with(a, b, Options::default())
}
pub fn gt_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    cmp_with(a, ">", b, options)
}
pub fn gte(a: &str, b: &str) -> Result<bool, Error> {
    gte_with(a, b, Options::default())
}
pub fn gte_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    cmp_with(a, ">=", b, options)
}
pub fn lt(a: &str, b: &str) -> Result<bool, Error> {
    lt_with(a, b, Options::default())
}
pub fn lt_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    cmp_with(a, "<", b, options)
}
pub fn lte(a: &str, b: &str) -> Result<bool, Error> {
    lte_with(a, b, Options::default())
}
pub fn lte_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    cmp_with(a, "<=", b, options)
}

// npm/node-semver 10745038 test/functions/{eq,neq,gt,gte,lt,lte}.js,
// "comparison tests" and "equality tests" with the loose fixtures.
#[test]
fn named_predicates_respect_loose_options() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let check = |a: &str, b: &str, order: Ordering| {
        assert_eq!(eq_with(a, b, loose), Ok(order.is_eq()));
        assert_eq!(neq_with(a, b, loose), Ok(!order.is_eq()));
        assert_eq!(gt_with(a, b, loose), Ok(order.is_gt()));
        assert_eq!(gte_with(a, b, loose), Ok(order.is_ge()));
        assert_eq!(lt_with(a, b, loose), Ok(order.is_lt()));
        assert_eq!(lte_with(a, b, loose), Ok(order.is_le()));
    };
    for (a, b) in [
        ("1.2.3", "=1.2.3"),
        ("1.2.3-0", "v 1.2.3-0"),
        ("1.2.3-beta+build", " = 1.2.3-beta+otherbuild"),
    ] {
        assert!(eq(a, b).is_err());
        check(a, b, Ordering::Equal);
        check(b, a, Ordering::Equal);
    }
    for (a, b) in [("v0.0.0", "0.0.0-foo"), ("=1.2.3", "1.2.3-0")] {
        check(a, b, Ordering::Greater);
        check(b, a, Ordering::Less);
    }
}

// npm/node-semver 10745038 test/functions/{sort,rsort}.js, "sorting".
// Keep the input spelling and compare build fields in both directions.
#[test]
fn sort_options_and_singletons() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let list = ["1.2.3+1", "01.02.03+0", "1.2.3", "5.9.6", "0.1.2"];
    let mut expected = ["0.1.2", "1.2.3", "01.02.03+0", "1.2.3+1", "5.9.6"];
    assert!(sort(&list).is_err());
    assert_eq!(sort_with(&list, loose).unwrap(), expected);
    expected.reverse();
    assert_eq!(rsort_with(&list, loose).unwrap(), expected);
    assert_eq!(sort(&["bad"]).unwrap(), ["bad"]);
    assert_eq!(rsort(&["bad"]).unwrap(), ["bad"]);
}

// npm/node-semver 10745038 test/functions/cmp.js, "invalid cmp usage".
#[test]
fn invalid_operator_precedes_operand_errors() {
    for (a, b) in [("1.2.3", "4.5.6"), ("bad", "bad")] {
        assert!(matches!(cmp(a, "a frog", b), Err(Error::InvalidOperator)));
    }
    assert!(cmp("bad", "===", "bad").unwrap());
    assert!(cmp("bad", "==", "bad").is_err());
}

// npm/node-semver@10745038 test/functions/compare-build.js, "compareBuild",
// extended to parsed operands and SemVer constructor option changes.
#[test]
fn compare_build_reconstructs_only_when_options_change() {
    let options = Options::default();
    for (left, right, order) in [
        ("1.0.0", "1.0.0+0", Ordering::Less),
        ("1.0.0+0", "1.0.0+0", Ordering::Equal),
        ("1.0.0+0", "1.0.0", Ordering::Greater),
        ("1.0.0+0", "1.0.0+0.0", Ordering::Less),
        ("1.0.0+0", "1.0.0+1", Ordering::Less),
        ("1.0.0+1", "1.0.0+0", Ordering::Greater),
        ("1.0.0+1.0", "1.0.0+1", Ordering::Greater),
    ] {
        let a = SemVer::parse(left).unwrap();
        let b = SemVer::parse(right).unwrap();
        assert_eq!(compare_build(left, right).unwrap(), order);
        assert_eq!(compare_build_input(&a, &b, options).unwrap(), order);
        assert_eq!(compare_input(&a, &b, options).unwrap(), Ordering::Equal);
    }

    let a = SemVer::parse("1.0.0+1").unwrap();
    let b = SemVer::parse("1.0.0+0").unwrap();
    for o in [
        Options {
            loose: true,
            ..options
        },
        Options {
            include_prerelease: true,
            ..options
        },
    ] {
        // new SemVer(parsed, changedOptions) reparses .version, which omits build.
        assert_eq!(compare_build_input(&a, &b, o).unwrap(), Ordering::Equal);
        assert_eq!(compare_build_input(&a, "1.0.0+0", o).unwrap(), Ordering::Less);
        let mixed = compare_build_input("1.0.0+1", &b, o).unwrap();
        assert_eq!(mixed, Ordering::Greater);
    }
}

// npm/node-semver 10745038 test/functions/compare-build.js and rcompare.js.
#[test]
fn loose_comparisons_distinguish_build_order_from_version_order() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let a = "01.2.3+10";
    let b = "1.2.3+2";
    assert!(compare_build(a, b).is_err());
    assert_eq!(compare_build_with(a, b, loose).unwrap(), Ordering::Greater);
    assert_eq!(rcompare_with(a, b, loose).unwrap(), Ordering::Equal);
    assert_eq!(rcompare_with(a, "1.2.4", loose).unwrap(), Ordering::Greater);
}

// npm/node-semver 10745038 test/functions/cmp.js "equality tests" and
// all 37 pairs in test/fixtures/equality.js, including parsed operands.
#[test]
fn strict_comparison_uses_version_only_for_parsed_operands() {
    let check = |x: &str, y: &str, loose| {
        let options = Options {
            loose,
            ..Options::default()
        };
        let a = SemVer::parse_with(x, options).unwrap();
        let b = SemVer::parse_with(y, options).unwrap();
        for op in ["", "=", "=="] {
            assert!(cmp_with(x, op, y, options).unwrap());
        }
        assert!(!cmp_with(x, "!=", y, options).unwrap());
        assert!(!cmp_with(x, "===", y, options).unwrap());
        assert!(cmp_with(x, "!==", y, options).unwrap());
        assert!(cmp_input(&a, "===", &b, options).unwrap());
        assert!(!cmp_input(&a, "!==", &b, options).unwrap());
        let canonical = a.to_string();
        assert!(cmp_input(&a, "===", &canonical, options).unwrap());
        assert!(cmp_input(&canonical, "===", &b, options).unwrap());
        assert!(cmp_input(&a, "==", y, options).unwrap());
        assert!(!cmp_input(&a, "===", y, options).unwrap());
    };
    for version in ["1.2.3", "1.2.3-0", "1.2.3-1", "1.2.3-beta"] {
        for prefix in ["v", "=", "v ", "= ", " v", " =", " v ", " = "] {
            check(version, &format!("{prefix}{version}"), true);
        }
    }
    for version in ["1.2.3-beta", "1.2.3"] {
        let left = format!("{version}+build");
        let right = format!("{version}+otherbuild");
        check(&left, &format!(" = {right}"), true);
        check(&left, &right, false);
    }
    check("  v1.2.3+build", "1.2.3+otherbuild", false);
}
