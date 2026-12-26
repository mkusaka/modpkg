use crate::{Error, Range, SemVer};
pub fn simplify(versions: &[&str], range: &str) -> Result<String, Error> {
    let r = Range::parse(range)?;
    let mut sorted = versions
        .iter()
        .map(|s| SemVer::parse(s).map(|v| (v, *s)))
        .collect::<Result<Vec<_>, _>>()?;
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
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
    Ok(if result.len() < range.len() {
        result
    } else {
        range.to_string()
    })
}
