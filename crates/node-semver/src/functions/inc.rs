use crate::{Options, SemVer};

pub fn inc(version: &str, release: &str) -> Option<String> {
    inc_with(version, release, Options::default(), "", Some(false))
}

/// `base` distinguishes an omitted suffix (None) from numbering starting at zero or one.
pub fn inc_with(
    version: &str,
    release: &str,
    options: Options,
    id: &str,
    base: Option<bool>,
) -> Option<String> {
    let mut v = SemVer::parse_with(version, options).ok()?;
    v.inc(release, id, base, options).ok()?;
    Some(v.to_string())
}
