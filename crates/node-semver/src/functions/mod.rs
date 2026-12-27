use crate::{Error, Options, Range, SemVer};
mod parse;
pub use parse::{VersionInput, parse, parse_with, valid_with};
pub fn valid(s: &str) -> Option<String> {
    valid_with(s, Options::default())
}
pub fn compare(a: &str, b: &str) -> Result<std::cmp::Ordering, Error> {
    compare_with(a, b, Options::default())
}
pub fn compare_with(a: &str, b: &str, options: Options) -> Result<std::cmp::Ordering, Error> {
    Ok(SemVer::parse_with(a, options)?.cmp(&SemVer::parse_with(b, options)?))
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
pub use coerce::{CoerceInput, coerce, coerce_input, coerce_with};
mod cmp;
pub use cmp::*;
pub fn clean(s: &str) -> Option<String> {
    valid(
        s.trim_matches(crate::internal::constants::whitespace)
            .trim_start_matches(['=', 'v']),
    )
}
pub fn major(s: &str) -> Result<u64, Error> {
    major_with(s, Options::default())
}
pub fn major_with(s: &str, o: Options) -> Result<u64, Error> {
    Ok(SemVer::parse_with(s, o)?.major)
}
pub fn minor(s: &str) -> Result<u64, Error> {
    minor_with(s, Options::default())
}
pub fn minor_with(s: &str, o: Options) -> Result<u64, Error> {
    Ok(SemVer::parse_with(s, o)?.minor)
}
pub fn patch(s: &str) -> Result<u64, Error> {
    patch_with(s, Options::default())
}
pub fn patch_with(s: &str, o: Options) -> Result<u64, Error> {
    Ok(SemVer::parse_with(s, o)?.patch)
}
pub fn prerelease(s: &str) -> Option<Vec<String>> {
    prerelease_with(s, Options::default())
}
pub fn prerelease_with(s: &str, o: Options) -> Option<Vec<String>> {
    let pre = SemVer::parse_with(s, o).ok()?.prerelease;
    (!pre.is_empty()).then_some(pre)
}
