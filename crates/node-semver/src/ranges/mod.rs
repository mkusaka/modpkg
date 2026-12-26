use crate::{Range, SemVer};
pub fn valid_range(s: &str) -> Option<String> {
    let normalized = Range::parse(s).ok()?.to_string();
    Some(if normalized.is_empty() {
        "*".to_string()
    } else {
        normalized
    })
}
fn select<'a>(versions: &[&'a str], r: &str, max: bool) -> Option<&'a str> {
    let range = Range::parse(r).ok()?;
    let mut best: Option<(SemVer, &str)> = None;
    for &s in versions {
        let Ok(v) = SemVer::parse(s) else { continue };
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
pub fn max_satisfying<'a>(versions: &[&'a str], r: &str) -> Option<&'a str> {
    select(versions, r, true)
}
pub fn min_satisfying<'a>(versions: &[&'a str], r: &str) -> Option<&'a str> {
    select(versions, r, false)
}
mod min_version;
mod outside;
pub use min_version::min_version;
pub use outside::{gtr, ltr, outside};
mod simplify;
mod subset;
pub use simplify::simplify;
pub use subset::{subset, subset_with};
