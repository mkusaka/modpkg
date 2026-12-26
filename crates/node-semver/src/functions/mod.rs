use crate::{Error, Options, Range, SemVer};
pub fn valid(s: &str) -> Option<String> {
    SemVer::parse(s).ok().map(|v| v.to_string())
}
pub fn compare(a: &str, b: &str) -> Result<std::cmp::Ordering, Error> {
    Ok(SemVer::parse(a)?.cmp(&SemVer::parse(b)?))
}
pub fn satisfies(s: &str, r: &str) -> bool {
    satisfies_with(s, r, Options::default())
}
pub fn satisfies_with(s: &str, r: &str, o: Options) -> bool {
    match (SemVer::parse_with(s, o), Range::parse_with(r, o)) {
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
mod cmp;
pub use cmp::*;
pub fn clean(s: &str) -> Option<String> {
    valid(s.trim().trim_start_matches(['=', 'v']))
}
pub fn major(s: &str) -> Result<u64, Error> {
    Ok(SemVer::parse(s)?.major)
}
pub fn minor(s: &str) -> Result<u64, Error> {
    Ok(SemVer::parse(s)?.minor)
}
pub fn patch(s: &str) -> Result<u64, Error> {
    Ok(SemVer::parse(s)?.patch)
}
pub fn prerelease(s: &str) -> Option<Vec<String>> {
    let pre = SemVer::parse(s).ok()?.prerelease;
    (!pre.is_empty()).then_some(pre)
}
