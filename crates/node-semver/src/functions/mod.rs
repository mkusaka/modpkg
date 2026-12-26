use crate::{Error, Range, SemVer};
pub fn valid(s: &str) -> Option<String> {
    SemVer::parse(s).ok().map(|v| v.to_string())
}
pub fn compare(a: &str, b: &str) -> Result<std::cmp::Ordering, Error> {
    Ok(SemVer::parse(a)?.cmp(&SemVer::parse(b)?))
}
pub fn satisfies(s: &str, r: &str) -> bool {
    match (SemVer::parse(s), Range::parse(r)) {
        (Ok(v), Ok(range)) => range.test(&v),
        _ => false,
    }
}

mod diff;
mod inc;
mod truncate;
pub use diff::diff;
pub use inc::{inc, inc_with};
pub use truncate::truncate;
mod coerce;
pub use coerce::{coerce, coerce_with};
