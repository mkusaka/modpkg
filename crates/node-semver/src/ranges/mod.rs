use crate::{Options, Range, RangeInput, SemVer, VersionInput, parse_with};
use std::borrow::Cow;
pub fn valid_range<'a>(s: impl Into<RangeInput<'a>>) -> Option<String> {
    valid_range_with(s, Options::default())
}
pub fn valid_range_with<'a>(s: impl Into<RangeInput<'a>>, o: Options) -> Option<String> {
    let normalized = Range::from_input(s, o).ok()?.to_string();
    Some(if normalized.is_empty() {
        "*".to_string()
    } else {
        normalized
    })
}
fn select<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    r: impl Into<RangeInput<'r>>,
    max: bool,
    o: Options,
) -> Option<T> {
    try_select(versions, r, max, o).ok().flatten()
}

fn try_select<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    r: impl Into<RangeInput<'r>>,
    max: bool,
    o: Options,
) -> Result<Option<T>, crate::Error> {
    let Ok(range) = Range::from_input(r, o) else {
        return Ok(None);
    };
    let mut best: Option<(Cow<'a, SemVer>, T)> = None;
    for &s in versions {
        let Some(v) = parse_with(s, range.test_options()) else {
            continue;
        };
        if !range.try_test(&v)? {
            continue;
        }
        if best.as_ref().is_none_or(|(b, _)| {
            let order = v.compare_npm(b);
            if max { order.is_gt() } else { order.is_lt() }
        }) {
            // new SemVer(best, options) may reject a loose version
            // even after a wildcard accepted the original object.
            let best_version = if v.options == o {
                v
            } else {
                Cow::Owned(SemVer::from_version(&v, o)?.into_owned())
            };
            best = Some((best_version, s));
        }
    }
    Ok(best.map(|(_, s)| s))
}
// npm/node-semver 10745038 ranges/{min,max}-satisfying.js and
// ranges/simplify.js all test the original strings against the range.
#[test]
fn direct_bounds_do_not_accept_loose_candidate_strings() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let bound = crate::Comparator::parse_with(">=1.2.3", loose).unwrap();
    let low = ["01.2.3", "2.0.0"];
    let high = ["1.2.3", "02.0.0"];
    assert_eq!(min_satisfying_with(&low, &bound, loose), Some("2.0.0"));
    assert_eq!(max_satisfying_with(&high, &bound, loose), Some("1.2.3"));
    assert_eq!(simplify_with(&low, &bound, loose).unwrap(), ">=1.2.3");
    assert_eq!(simplify_with(&low, ">=1.2.3", loose).unwrap(), "*");
}

pub fn max_satisfying<'a, 'r>(
    versions: &[&'a str],
    r: impl Into<RangeInput<'r>>,
) -> Option<&'a str> {
    select(versions, r, true, Options::default())
}
pub fn min_satisfying<'a, 'r>(
    versions: &[&'a str],
    r: impl Into<RangeInput<'r>>,
) -> Option<&'a str> {
    select(versions, r, false, Options::default())
}
/// Return the original candidate. Entries of equal precedence retain input order.
pub fn max_satisfying_input<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    range: impl Into<RangeInput<'r>>,
    options: Options,
) -> Option<T> {
    select(versions, range, true, options)
}
pub fn min_satisfying_input<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    range: impl Into<RangeInput<'r>>,
    options: Options,
) -> Option<T> {
    select(versions, range, false, options)
}
/// Preserve candidate errors while treating invalid ranges as no match.
pub fn try_max_satisfying_input<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    range: impl Into<RangeInput<'r>>,
    options: Options,
) -> Result<Option<T>, crate::Error> {
    try_select(versions, range, true, options)
}

/// Checked counterpart of min_satisfying_input.
pub fn try_min_satisfying_input<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    range: impl Into<RangeInput<'r>>,
    options: Options,
) -> Result<Option<T>, crate::Error> {
    try_select(versions, range, false, options)
}

// npm/node-semver 10745038 ranges/{min,max}-satisfying.js catches
// range construction errors only. Compare and winner conversion can throw.
#[test]
fn checked_selection_reports_invalid_loose_prereleases() {
    let strict = Options::default();
    let loose = Options {
        loose: true,
        ..strict
    };
    let pre = Options {
        include_prerelease: true,
        ..strict
    };
    let v = SemVer::parse_with("1.2.3-09007199254740991", loose).unwrap();
    let candidates = [&v];
    for (spec, opts, expected) in [
        (">=1.2.3-0", strict, Err(crate::Error::InvalidVersion)),
        (">=1.2.3-0", loose, Ok(Some(&v))),
        ("*", strict, Ok(None)),
        ("*", pre, Err(crate::Error::InvalidVersion)),
        ("invalid", strict, Ok(None)),
    ] {
        assert_eq!(try_max_satisfying_input(&candidates, spec, opts), expected);
        assert_eq!(try_min_satisfying_input(&candidates, spec, opts), expected);
    }
    assert!(max_satisfying_input(&candidates, "*", pre).is_none());
    assert!(min_satisfying_input(&candidates, "*", pre).is_none());
}

mod min_version;
mod outside;
pub use min_version::{min_version, min_version_with};
pub use outside::{gtr, gtr_with, ltr, ltr_with, outside, outside_input};
mod simplify;
mod subset;
pub use simplify::{simplify, simplify_in_place, simplify_input_in_place, simplify_with};
pub use subset::{subset, subset_with};

pub fn max_satisfying_with<'a, 'r>(
    versions: &[&'a str],
    r: impl Into<RangeInput<'r>>,
    o: Options,
) -> Option<&'a str> {
    select(versions, r, true, o)
}
pub fn min_satisfying_with<'a, 'r>(
    versions: &[&'a str],
    r: impl Into<RangeInput<'r>>,
    o: Options,
) -> Option<&'a str> {
    select(versions, r, false, o)
}
pub fn intersects<'a>(
    a: impl Into<RangeInput<'a>>,
    b: impl Into<RangeInput<'a>>,
) -> Result<bool, crate::Error> {
    intersects_with(a, b, Options::default())
}
pub fn intersects_with<'a>(
    a: impl Into<RangeInput<'a>>,
    b: impl Into<RangeInput<'a>>,
    o: Options,
) -> Result<bool, crate::Error> {
    let left = Range::from_input(a, o)?;
    let right = Range::from_input(b, o)?;
    left.try_intersects_with(Some(right.as_ref()), o)
}
pub fn to_comparators<'a>(s: impl Into<RangeInput<'a>>) -> Result<Vec<Vec<String>>, crate::Error> {
    to_comparators_with(s, Options::default())
}
pub fn to_comparators_with<'a>(
    s: impl Into<RangeInput<'a>>,
    options: Options,
) -> Result<Vec<Vec<String>>, crate::Error> {
    Ok(Range::from_input(s, options)?
        .set
        .iter()
        .map(|g| g.iter().map(ToString::to_string).collect())
        .collect())
}

// npm/node-semver@10745038 test/ranges/{max,min}-satisfying.js,
// extended to parsed candidates, build ties and both prerelease policies.
#[test]
fn satisfying_candidates_keep_the_original_object() {
    let check = |raw: &[&str], spec: &str, pre, low: usize, high: usize| {
        let versions: Vec<_> = raw.iter().map(|s| SemVer::parse(s).unwrap()).collect();
        let refs: Vec<_> = versions.iter().collect();
        let range = Range::parse(spec).unwrap();
        let options = Options {
            include_prerelease: pre,
            ..Options::default()
        };
        let min = min_satisfying_input(&refs, &range, options).unwrap();
        let max = max_satisfying_input(&refs, &range, options).unwrap();
        assert!(std::ptr::eq(min, refs[low]));
        assert!(std::ptr::eq(max, refs[high]));
        assert!(min_satisfying_input(&refs, "invalid", options).is_none());
        assert!(max_satisfying_input(&refs, "invalid", options).is_none());
    };
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    for pair in [[a, b], [b, a]] {
        check(&pair, ">=1.0.0-0", false, 0, 0);
    }
    let patch = ["1.2.3", "1.2.4", "1.2.5", "1.2.6"];
    let candidates = ["1.2.4-alpha", "1.2.3", "1.2.4-beta"];
    for pre in [false, true] {
        check(&["1.2.3", "1.2.4"], "1.2", pre, 0, 1);
        check(&["1.2.4", "1.2.3"], "1.2", pre, 1, 0);
        check(&patch, "~1.2.3", pre, 0, 3);
        check(&["1.2.3+one", "1.2.3+two"], "1.2", pre, 0, 0);
        check(&candidates, "1.2", pre, 1, if pre { 2 } else { 1 });
    }
}

// npm/node-semver 10745038 test/ranges/to-comparators.js, "comparators test".
#[test]
fn comparator_lists_honor_loose_parsing() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let raw = "01.02.03 || garbage";
    assert!(to_comparators(raw).is_err());
    let actual = to_comparators_with(raw, loose).unwrap();
    assert_eq!(actual, vec![vec!["1.2.3"]]);
}
