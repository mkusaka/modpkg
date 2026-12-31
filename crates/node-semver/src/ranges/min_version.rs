use crate::{Error, Range, SemVer};
pub fn min_version(s: &str) -> Result<Option<SemVer>, Error> {
    min_version_with(s, crate::Options::default())
}
pub fn min_version_with(s: &str, o: crate::Options) -> Result<Option<SemVer>, Error> {
    let r = Range::parse_with(s, o)?;
    for start in ["0.0.0", "0.0.0-0"] {
        let v = SemVer::parse(start)?;
        if r.test(&v) {
            return Ok(Some(v));
        }
    }
    let mut min = None;
    for set in &r.set {
        let mut set_min = None;
        for c in set.iter() {
            let Some(bound) = &c.semver else { continue };
            // Upstream constructs a strict SemVer from comparator.semver.version
            // before inspecting the operator. This can reject a loose upper bound.
            let mut v = SemVer::parse(&bound.to_string())?;
            match c.operator {
                ">" if v.prerelease.is_empty() => v.patch += 1,
                ">" => v.prerelease.push("0".into()),
                "<" | "<=" => continue,
                _ => {}
            }
            if set_min.as_ref().is_none_or(|current| v > *current) {
                set_min = Some(v);
            }
        }
        if let Some(candidate) = set_min
            && min.as_ref().is_none_or(|current| candidate < *current)
        {
            min = Some(candidate);
        }
    }
    let Some(candidate) = min else {
        return Ok(None);
    };
    // Range.test compares using the range options. Only changed options
    // reconstruct the candidate, which matters after incrementing a bound.
    let comparable = SemVer::from_version(&candidate, o)?;
    let passes = r.test(&comparable);
    Ok(passes.then_some(candidate))
}
