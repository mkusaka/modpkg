use crate::{Comparator, Error, Options, Range, SemVer};

pub fn gtr(v: &str, r: &str) -> Result<bool, Error> {
    gtr_with(v, r, Options::default())
}
pub fn gtr_with(v: &str, r: &str, o: Options) -> Result<bool, Error> {
    outside(v, r, ">", o)
}
pub fn ltr(v: &str, r: &str) -> Result<bool, Error> {
    ltr_with(v, r, Options::default())
}
pub fn ltr_with(v: &str, r: &str, o: Options) -> Result<bool, Error> {
    outside(v, r, "<", o)
}
pub fn outside(v: &str, r: &str, direction: &str, o: Options) -> Result<bool, Error> {
    let version = SemVer::parse_with(v, o)?;
    let range = Range::parse_with(r, o)?;
    let inclusive = match direction {
        ">" => ">=",
        "<" => "<=",
        _ => return Err(Error::InvalidDirection),
    };
    if range.test(&version) {
        return Ok(false);
    }
    let any = Comparator::parse_with(">=0.0.0", o)?;
    for set in &range.set {
        let mut iter = set
            .iter()
            .map(|c| if c.semver.is_none() { &any } else { c });
        let mut high = iter.next().ok_or(Error::InvalidRange)?;
        let mut low = high;
        for c in iter {
            if c.semver > high.semver {
                high = c;
            }
            if c.semver < low.semver {
                low = c;
            }
        }
        if direction == "<" {
            std::mem::swap(&mut low, &mut high);
        }
        if high.operator == direction || high.operator == inclusive {
            return Ok(false);
        }
        // The final lte/lt calls in ranges/outside.js omit options.
        // Reparse loose operands only if this edge needs a comparison.
        if !low.operator.is_empty() && low.operator != direction && low.operator != inclusive {
            continue;
        }
        let edge = low.semver.as_ref().ok_or(Error::InvalidRange)?;
        let version = SemVer::from_version(&version, Options::default())?;
        let edge = SemVer::from_version(edge, Options::default())?;
        let ord = if direction == ">" {
            version.cmp(&edge)
        } else {
            edge.cmp(&version)
        };
        if ((low.operator.is_empty() || low.operator == direction) && !ord.is_gt())
            || (low.operator == inclusive && ord.is_lt())
        {
            return Ok(false);
        }
    }
    Ok(true)
}
