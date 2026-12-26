use crate::{Error, SemVer};

pub fn diff(a: &str, b: &str) -> Result<Option<&'static str>, Error> {
    let (a, b) = (SemVer::parse(a)?, SemVer::parse(b)?);
    if a == b {
        return Ok(None);
    }
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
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
