use crate::{Error, Options, SemVer, compare_with};
use std::cmp::Ordering;
pub fn cmp(a: &str, op: &str, b: &str) -> Result<bool, Error> {
    cmp_with(a, op, b, Options::default())
}
pub fn cmp_with(a: &str, op: &str, b: &str, o: Options) -> Result<bool, Error> {
    // Dispatch before parsing operands so an unknown operator wins.
    let order = || crate::compare_with(a, b, o);
    Ok(match op {
        "===" => a == b,
        "!==" => a != b,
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
    Ok(SemVer::parse_with(a, o)?.cmp(&SemVer::parse_with(b, o)?))
}
// npm/node-semver functions/compare-build.js compares version precedence first;
// the SemVer class method itself only compares the build identifiers.
fn compare_versions_with_build(a: &SemVer, b: &SemVer) -> Ordering {
    a.cmp(b).then_with(|| a.compare_build(b))
}
pub fn compare_build(a: &str, b: &str) -> Result<Ordering, Error> {
    compare_build_with(a, b, Options::default())
}
pub fn compare_build_with(a: &str, b: &str, options: Options) -> Result<Ordering, Error> {
    Ok(compare_versions_with_build(
        &SemVer::parse_with(a, options)?,
        &SemVer::parse_with(b, options)?,
    ))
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
            compare_versions_with_build(&b.0, &a.0)
        } else {
            compare_versions_with_build(&a.0, &b.0)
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
    Ok(compare_with(a, b, options)?.is_eq())
}
pub fn neq(a: &str, b: &str) -> Result<bool, Error> {
    neq_with(a, b, Options::default())
}
pub fn neq_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    Ok(compare_with(a, b, options)?.is_ne())
}
pub fn gt(a: &str, b: &str) -> Result<bool, Error> {
    gt_with(a, b, Options::default())
}
pub fn gt_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    Ok(compare_with(a, b, options)?.is_gt())
}
pub fn gte(a: &str, b: &str) -> Result<bool, Error> {
    gte_with(a, b, Options::default())
}
pub fn gte_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    Ok(compare_with(a, b, options)?.is_ge())
}
pub fn lt(a: &str, b: &str) -> Result<bool, Error> {
    lt_with(a, b, Options::default())
}
pub fn lt_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    Ok(compare_with(a, b, options)?.is_lt())
}
pub fn lte(a: &str, b: &str) -> Result<bool, Error> {
    lte_with(a, b, Options::default())
}
pub fn lte_with(a: &str, b: &str, options: Options) -> Result<bool, Error> {
    Ok(compare_with(a, b, options)?.is_le())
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
