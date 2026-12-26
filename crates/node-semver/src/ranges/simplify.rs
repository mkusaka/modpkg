use crate::{Error, Options, Range, RangeInput, SemVer};
pub fn simplify<'a>(versions: &[&str], range: impl Into<RangeInput<'a>>) -> Result<String, Error> {
    simplify_with(versions, range, Options::default())
}
pub fn simplify_with<'a>(
    versions: &[&str],
    range: impl Into<RangeInput<'a>>,
    o: Options,
) -> Result<String, Error> {
    // JavaScript's sort never calls compare for a single element. An invalid
    // singleton is then rejected by satisfies, leaving no matching versions.
    if let [s] = versions
        && SemVer::parse_with(s, o).is_err()
    {
        return Ok(String::new());
    }
    let mut sorted = versions
        .iter()
        .map(|s| SemVer::parse_with(s, o).map(|v| (v, *s)))
        .collect::<Result<Vec<_>, _>>()?;
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let input = range.into();
    // satisfies returns false on invalid ranges.
    let Ok(r) = Range::from_input(input, o) else {
        return Ok(String::new());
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
    Ok(
        if result.encode_utf16().count() < range.encode_utf16().count() {
            result
        } else {
            range.to_string()
        },
    )
}
