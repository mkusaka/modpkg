use crate::{Options, Range, RangeInput, SemVer};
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
fn select<'a, 'r>(
    versions: &[&'a str],
    r: impl Into<RangeInput<'r>>,
    max: bool,
    o: Options,
) -> Option<&'a str> {
    let range = Range::from_input(r, o).ok()?;
    let mut best: Option<(SemVer, &str)> = None;
    for &s in versions {
        let Ok(v) = SemVer::parse_with(s, o) else {
            continue;
        };
        if range.test(&v)
            && best
                .as_ref()
                .is_none_or(|(b, _)| if max { v > *b } else { v < *b })
        {
            best = Some((v, s));
        }
    }
    best.map(|(_, s)| s)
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
mod min_version;
mod outside;
pub use min_version::{min_version, min_version_with};
pub use outside::{gtr, gtr_with, ltr, ltr_with, outside, outside_input};
mod simplify;
mod subset;
pub use simplify::{simplify, simplify_with};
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
    Ok(Range::from_input(a, o)?.intersects(Range::from_input(b, o)?.as_ref()))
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
