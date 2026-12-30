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
    if let [s] = versions
        && SemVer::parse_with(s, o).is_err()
    {
        return Ok(Vec::new());
    }
    let mut sorted = versions
        .iter()
        .map(|s| SemVer::parse_with(s, o).map(|v| (v, *s)))
        .collect::<Result<Vec<_>, _>>()?;
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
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
    let mut groups = vec![];
    for (i, (v, _)) in sorted.iter().enumerate() {
        if r.test(v) {
            first.get_or_insert(i);
        } else if let Some(j) = first.take() {
            let start = sorted[j].1;
            let end = sorted[i - 1].1;
            groups.push(if start == end {
                start.to_string()
            } else if j == 0 {
                format!("<={end}")
            } else {
                format!("{start} - {end}")
            });
        }
    }
    if let Some(j) = first {
        groups.push(if j == 0 {
            "*".into()
        } else {
            format!(">={}", sorted[j].1)
        });
    }
    let result = groups.join(" || ");
    if result.encode_utf16().count() < range.encode_utf16().count() {
        result
    } else {
        range.to_string()
    }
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
