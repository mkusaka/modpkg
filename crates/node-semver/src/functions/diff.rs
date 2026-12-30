use crate::{Error, VersionInput, parse};

pub fn diff(a: &str, b: &str) -> Result<Option<&'static str>, Error> {
    diff_input(a, b)
}

/// npm's diff uses parse(), preserving already parsed versions even if
/// their original spelling required loose mode.
pub fn diff_input<'a>(
    a: impl Into<VersionInput<'a>>,
    b: impl Into<VersionInput<'a>>,
) -> Result<Option<&'static str>, Error> {
    let a = parse(a).ok_or(Error::InvalidVersion)?;
    let b = parse(b).ok_or(Error::InvalidVersion)?;
    let order = a.compare_npm(&b);
    if order.is_eq() {
        return Ok(None);
    }
    let (hi, lo) = if order.is_gt() { (a, b) } else { (b, a) };
    let pre = !hi.prerelease.is_empty();
    if !lo.prerelease.is_empty() && !pre {
        if lo.minor == 0 && lo.patch == 0 {
            return Ok(Some("major"));
        }
        if lo.core() == hi.core() {
            return Ok(Some(if lo.patch == 0 { "minor" } else { "patch" }));
        }
    }
    Ok(Some(if hi.major != lo.major {
        if pre { "premajor" } else { "major" }
    } else if hi.minor != lo.minor {
        if pre { "preminor" } else { "minor" }
    } else if hi.patch != lo.patch {
        if pre { "prepatch" } else { "patch" }
    } else {
        "prerelease"
    }))
}
