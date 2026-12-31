use crate::{Error, Options, Range, RangeInput, SemVer, VersionInput};
use std::borrow::Cow;

pub fn simplify<'a>(versions: &[&str], range: impl Into<RangeInput<'a>>) -> Result<String, Error> {
    simplify_with(versions, range, Options::default())
}
pub fn simplify_with<'a>(
    versions: &[&str],
    range: impl Into<RangeInput<'a>>,
    o: Options,
) -> Result<String, Error> {
    let sorted = ordered(versions, o)?;
    simplified(&sorted, range.into(), o)
}

/// npm's simplifyRange sorts the input by SemVer precedence before checking
/// the range. Build metadata does not break ties, unlike sort and rsort.
pub fn simplify_in_place<'a>(
    versions: &mut [&str],
    range: impl Into<RangeInput<'a>>,
    options: Options,
) -> Result<String, Error> {
    simplify_input_in_place(versions, range, options)
}

/// Like simplify_in_place, retaining the identity of parsed SemVer objects
/// when sorting and deciding whether a closed interval is a singleton.
pub fn simplify_input_in_place<'a, 'r, T: Copy + Into<VersionInput<'a>>>(
    versions: &mut [T],
    range: impl Into<RangeInput<'r>>,
    options: Options,
) -> Result<String, Error> {
    let sorted = ordered(versions, options)?;
    for (slot, &(_, raw)) in versions.iter_mut().zip(&sorted) {
        *slot = raw;
    }
    simplified(&sorted, range.into(), options)
}

fn ordered<'a, T: Copy + Into<VersionInput<'a>>>(
    versions: &[T],
    o: Options,
) -> Result<Vec<(Cow<'a, SemVer>, T)>, Error> {
    // JavaScript's sort never calls compare for a single element. An invalid
    // singleton is then rejected by satisfies, leaving no matching versions.
    if let [s] = versions {
        return Ok(match crate::parse_with(*s, o) {
            Some(v) => vec![(v, *s)],
            None => Vec::new(),
        });
    }
    let mut sorted = versions
        .iter()
        .map(|&s| s.into().construct(o).map(|v| (v, s)))
        .collect::<Result<Vec<_>, _>>()?;
    crate::functions::sort_versions(&mut sorted, |p| &p.0, SemVer::compare_npm);
    Ok(sorted)
}

fn simplified<'a, T: Copy + Into<VersionInput<'a>>>(
    sorted: &[(Cow<'a, SemVer>, T)],
    input: RangeInput<'_>,
    o: Options,
) -> Result<String, Error> {
    // satisfies returns false on invalid ranges.
    let Ok(r) = Range::from_input(input, o) else {
        return Ok(String::new());
    };
    let range = match input {
        RangeInput::Raw(raw) => raw,
        _ => &r.raw,
    };
    let mut first = None;
    let mut result = String::new();
    let mut keep_original = false;
    let strict_strings = o.loose && !r.test_options().loose;
    for (i, (v, raw)) in sorted.iter().enumerate() {
        let included = if strict_strings && let VersionInput::Text(text) = (*raw).into() {
            match SemVer::parse(text) {
                Ok(version) => r.try_test(&version)?,
                Err(_) => false,
            }
        } else {
            r.try_test(v)?
        };
        // Even when the original range is already shorter, a later
        // candidate can reach a comparator that fails revalidation.
        if keep_original {
            continue;
        }
        if included {
            first.get_or_insert(i);
        } else if let Some(j) = first.take() {
            if !result.is_empty() {
                result.push_str(" || ");
            }
            let start = sorted[j].1.into();
            let end = sorted[i - 1].1.into();
            let same = match (start, end) {
                (VersionInput::Text(a), VersionInput::Text(b)) => a == b,
                (VersionInput::Parsed(a), VersionInput::Parsed(b)) => std::ptr::eq(a, b),
                _ => false,
            };
            if same {
                result.push_str(&start.strict_text());
            } else {
                if j == 0 {
                    result.push_str("<=");
                } else {
                    result.push_str(&start.strict_text());
                    result.push_str(" - ");
                }
                result.push_str(&end.strict_text());
            }
            // The result can only grow. Each UTF-16 unit uses at most
            // three UTF-8 bytes, so this bound also covers Unicode spaces
            // in raw inputs without repeatedly scanning the output.
            keep_original = result.len() >= range.len().saturating_mul(3);
            // ordered() has already constructed all versions with o.
            // Only direct comparators and rechecked bounds can fail now.
            if keep_original
                && !matches!(input, RangeInput::Comparator(_))
                && !Range::recheck_bounds(&r.raw, o)
            {
                return Ok(range.to_owned());
            }
        }
    }
    if keep_original {
        return Ok(range.to_owned());
    }
    if let Some(j) = first {
        if j == 0 {
            result.push('*');
        } else {
            if !result.is_empty() {
                result.push_str(" || ");
            }
            result.push_str(">=");
            result.push_str(&sorted[j].1.into().strict_text());
        }
    }
    if result.encode_utf16().count() < range.encode_utf16().count() {
        Ok(result)
    } else {
        Ok(range.to_string())
    }
}

// npm/node-semver 10745038 ranges/simplify.js tests every candidate
// before choosing between the original and the simplified expression.
#[test]
fn keeping_the_shorter_range_does_not_hide_late_comparator_errors() {
    let options = Options {
        loose: true,
        include_prerelease: true,
    };
    // Adding the missing prerelease separator exceeds MAX_LENGTH.
    // Only the final version reaches this bound after the >4.1.0 guard.
    let bound = format!("1.2.3{}bbb", "a.".repeat(124));
    let range = format!("1.0.0 || 2.0.0 || 3.0.0 || 4.0.0 || >4.1.0 >={bound}");
    let build = "a".repeat(240);
    let raw: Vec<_> = (1..=4)
        .flat_map(|n| [format!("{n}.0.0+{build}"), format!("{n}.0.1")])
        .collect();
    let mut versions: Vec<_> = raw.iter().map(String::as_str).collect();
    assert_eq!(simplify_with(&versions, &range, options).unwrap(), range);
    versions.push("5.0.0");
    let error = simplify_with(&versions, &range, options).unwrap_err();
    assert_eq!(error, Error::InvalidVersion);
}

// npm/node-semver 10745038 ranges/simplify.js calls satisfies even
// when sort skips the only item and never reconstructs a parsed object.
#[test]
fn simplify_checks_singleton_versions_at_the_first_non_wildcard_comparator() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let version = SemVer::parse_with("1.2.3-09007199254740991", loose).unwrap();
    let run = |range: &str, options| simplify_input_in_place(&mut [&version], range, options);
    let strict = Options::default();
    assert_eq!(run(">=1.2.3-0", strict), Err(Error::InvalidVersion));
    assert_eq!(run(">=1.2.3-0", loose).unwrap(), "*");
    assert_eq!(run("invalid", strict).unwrap(), "");
    assert_eq!(run("*", strict).unwrap(), "");
    let pre = Options {
        include_prerelease: true,
        ..strict
    };
    assert_eq!(run("*", pre).unwrap(), "*");
}

// npm/node-semver 10745038 test/ranges/simplify.js, extended to
// ranges/simplify.js min === max on references with equal precedence.
#[test]
fn parsed_simplification_keeps_identity_and_stable_build_ties() {
    let a = SemVer::parse("1.2.3+one").unwrap();
    let b = SemVer::parse("1.2.3+two").unwrap();
    let end = SemVer::parse("2.0.0").unwrap();
    let spec = ">=1.2.3 <1.3.0 || 3.0.0";
    let opts = Options::default();
    for (second, expected) in [(&a, "1.2.3"), (&b, "<=1.2.3")] {
        let mut versions = [&end, &a, second];
        let result = simplify_input_in_place(&mut versions, spec, opts).unwrap();
        assert_eq!(result, expected);
        assert!(std::ptr::eq(versions[0], &a));
        assert!(std::ptr::eq(versions[1], second));
    }
    let mut mixed = [
        VersionInput::Text("0.1.0"),
        VersionInput::Parsed(&a),
        VersionInput::Text("1.2.3"),
        VersionInput::Parsed(&end),
    ];
    let result = simplify_input_in_place(&mut mixed, spec, opts).unwrap();
    assert_eq!(result, "1.2.3 - 1.2.3");
}

// npm/node-semver 10745038 ranges/simplify.js returns the original
// expression on long results, after sorting even the unmatched versions.
#[test]
fn alternating_prereleases_keep_short_expressions_and_sort_the_entire_input() {
    let mut versions = [
        "1.0.3", "1.0.0", "1.0.1-rc", "1.0.1", "1.0.2-rc", "1.0.2", "1.0.0-rc",
    ];
    let result = simplify_in_place(&mut versions, "1", Options::default()).unwrap();
    assert_eq!(result, "1");
    assert_eq!(versions[0], "1.0.0-rc");
    assert_eq!(versions[6], "1.0.3");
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
