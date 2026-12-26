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
    let min = r
        .set
        .iter()
        .filter_map(|set| {
            set.iter()
                .filter_map(|c| {
                    let mut v = c.semver.clone()?;
                    // Upstream clones comparator.semver.version, without build metadata.
                    v.build.clear();
                    match c.operator {
                        ">" => {
                            if v.prerelease.is_empty() {
                                v.patch += 1;
                            } else {
                                v.prerelease.push("0".into());
                            }
                        }
                        "<" | "<=" => return None,
                        _ => {}
                    }
                    Some(v)
                })
                .max()
        })
        .min();
    Ok(min.filter(|v| r.test(v)))
}
