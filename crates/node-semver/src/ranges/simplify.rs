use crate::{Error, Options, Range, RangeInput, SemVer};
pub fn simplify<'a>(versions: &[&str], range: impl Into<RangeInput<'a>>) -> Result<String, Error> {
    simplify_with(versions, range, Options::default())
}
pub fn simplify_with<'a>(
    versions: &[&str],
    range: impl Into<RangeInput<'a>>,
    o: Options,
) -> Result<String, Error> {
    let sorted = ordered(versions, o)?;
    Ok(simplified(&sorted, range.into(), o))
}

/// npm's simplifyRange sorts the input by SemVer precedence before checking
/// the range. Build metadata does not break ties, unlike sort and rsort.
pub fn simplify_in_place<'a>(
    versions: &mut [&str],
    range: impl Into<RangeInput<'a>>,
    options: Options,
) -> Result<String, Error> {
    let sorted = ordered(versions, options)?;
    for (slot, &(_, raw)) in versions.iter_mut().zip(&sorted) {
        *slot = raw;
    }
    Ok(simplified(&sorted, range.into(), options))
}

fn ordered<'a>(versions: &[&'a str], o: Options) -> Result<Vec<(SemVer, &'a str)>, Error> {
    // JavaScript's sort never calls compare for a single element. An invalid
    // singleton is then rejected by satisfies, leaving no matching versions.
    if let [s] = versions {
        return Ok(match SemVer::parse_with(s, o) {
            Ok(v) => vec![(v, *s)],
            Err(_) => Vec::new(),
        });
    }
    let mut sorted = versions
        .iter()
        .map(|s| SemVer::parse_with(s, o).map(|v| (v, *s)))
        .collect::<Result<Vec<_>, _>>()?;
    crate::functions::sort_versions(&mut sorted, |p| &p.0, SemVer::compare_npm);
    Ok(sorted)
}

fn simplified(sorted: &[(SemVer, &str)], input: RangeInput<'_>, o: Options) -> String {
    // satisfies returns false on invalid ranges.
    let Ok(r) = Range::from_input(input, o) else {
        return String::new();
    };
    let range = match input {
        RangeInput::Raw(raw) => raw,
        _ => &r.raw,
    };
    let mut first = None;
    let mut result = String::new();
    for (i, (v, _)) in sorted.iter().enumerate() {
        if r.test(v) {
            first.get_or_insert(i);
        } else if let Some(j) = first.take() {
            if !result.is_empty() {
                result.push_str(" || ");
            }
            let start = sorted[j].1;
            let end = sorted[i - 1].1;
            if start == end {
                result.push_str(start);
            } else {
                if j == 0 {
                    result.push_str("<=");
                } else {
                    result.push_str(start);
                    result.push_str(" - ");
                }
                result.push_str(end);
            }
        }
    }
    if let Some(j) = first {
        if j == 0 {
            result.push('*');
        } else {
            if !result.is_empty() {
                result.push_str(" || ");
            }
            result.push_str(">=");
            result.push_str(sorted[j].1);
        }
    }
    if result.encode_utf16().count() < range.encode_utf16().count() {
        result
    } else {
        range.to_string()
    }
}

// npm/node-semver@10745038 ranges/simplify.js sorts with compare,
// retaining the original order when two prerelease numbers round equal.
#[test]
fn simplify_preserves_rounded_prerelease_ties_in_place() {
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    for [first, second] in [[a, b], [b, a]] {
        let mut list = ["2.0.0", first, second];
        let result = simplify_in_place(&mut list, ">=1.0.0-0", Options::default());
        assert_eq!(result.unwrap(), "*");
        assert_eq!(list, [first, second, "2.0.0"]);
    }
}

// npm/node-semver@10745038 ranges/simplify.js builds singleton,
// initial, bounded and open-ended groups from the sorted input.
#[test]
fn simplify_preserves_group_boundaries_and_singleton_parsing() {
    let versions = [
        "1.0.0", "1.0.1", "1.0.2", "2.0.0", "3.0.0", "4.0.0", "5.0.0", "5.0.1", "5.0.2", "6.0.0",
    ];
    let range = "1.0.0 || 1.0.1 || 2.0.0 || 4.0.0 || 5.0.0 || 5.0.2 || 6.0.0";
    let expected = "<=1.0.1 || 2.0.0 || 4.0.0 - 5.0.0 || >=5.0.2";
    assert_eq!(simplify(&versions, range).unwrap(), expected);
    assert_eq!(simplify(&["1.2.3"], "^1.0.0").unwrap(), "*");
    assert_eq!(simplify(&["bad"], "*").unwrap(), "");
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    assert_eq!(simplify_with(&["01.02.03"], "^1.0.0", loose).unwrap(), "*");
}

// npm/node-semver@10745038 test/ranges/simplify.js, with shuffled input.
#[test]
fn simplify_sorts_in_place_even_when_the_range_is_invalid() {
    let options = Options::default();
    let mut versions = ["1.0.2", "1.0.1", "1.0.0", "1.1.0", "1.0.4", "1.0.3"];
    let spec = "1.0.0 || 1.0.1 || 1.0.2 || 1.0.3 || 1.0.4";
    let range = Range::parse(spec).unwrap();
    let result = simplify_in_place(&mut versions, &range, options).unwrap();
    assert_eq!(result, "<=1.0.4");
    let expected = ["1.0.0", "1.0.1", "1.0.2", "1.0.3", "1.0.4", "1.1.0"];
    assert_eq!(versions, expected);

    let mut ties = ["1.0.0+2", "1.0.0+1", "0.0.1", "2.0.0"];
    let result = simplify_in_place(&mut ties, "bad", options).unwrap();
    assert!(result.is_empty());
    assert_eq!(ties, ["0.0.1", "1.0.0+2", "1.0.0+1", "2.0.0"]);
}
