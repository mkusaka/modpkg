use crate::{Comparator, Error, Options, Range, SemVer};

pub fn subset(sub: &str, dom: &str) -> Result<bool, Error> {
    subset_with(sub, dom, Options::default())
}
pub fn subset_with(sub: &str, dom: &str, o: Options) -> Result<bool, Error> {
    if sub == dom {
        return Ok(true);
    }
    let sub = Range::parse_with(sub, o)?;
    let dom = Range::parse_with(dom, o)?;
    let min = [Comparator::parse_with(
        if o.include_prerelease {
            ">=0.0.0-0"
        } else {
            ">=0.0.0"
        },
        o,
    )?];
    let mut saw_non_null = false;
    'outer: for a in &sub.set {
        for b in &dom.set {
            let result = simple_subset(a, b, o, &min);
            saw_non_null |= result.is_some();
            if result == Some(true) {
                continue 'outer;
            }
        }
        if saw_non_null {
            return Ok(false);
        }
    }
    Ok(true)
}

fn tighter(curr: &Comparator, other: &Comparator, lower: bool) -> bool {
    let cmp = other.semver.cmp(&curr.semver);
    if cmp.is_eq() {
        other.operator.len() < curr.operator.len()
    } else {
        cmp.is_gt() == lower
    }
}

// None represents an unsatisfiable conjunction, not a failed comparison.
fn simple_subset(
    sub: &[Comparator],
    dom: &[Comparator],
    o: Options,
    min: &[Comparator],
) -> Option<bool> {
    let any = |x: &[Comparator]| x.len() == 1 && x[0].semver.is_none();
    if any(dom) && (o.include_prerelease || any(sub)) {
        return Some(true);
    }
    let sub = if any(sub) { min } else { sub };
    let dom = if any(dom) { min } else { dom };
    let (mut eq, mut gt, mut lt) = (None, None, None);
    for c in sub {
        let lower = c.operator.starts_with('>');
        if c.operator.is_empty() {
            if eq.is_some() {
                return None;
            }
            eq = c.semver.as_ref();
        } else {
            let bound = if lower { &mut gt } else { &mut lt };
            if bound.is_none_or(|prev| tighter(prev, c, lower)) {
                *bound = Some(c);
            }
        }
    }
    let mut same = false;
    if let (Some(g), Some(l)) = (gt, lt) {
        same = g.semver == l.semver;
        if g.semver > l.semver || (same && (g.operator != ">=" || l.operator != "<=")) {
            return None;
        }
    }
    if let Some(v) = eq {
        let passes = |c: &Comparator| {
            c.test(v)
                && (o.include_prerelease
                    || v.prerelease.is_empty()
                    || c.semver
                        .as_ref()
                        .is_some_and(|x| x.core() == v.core() && !x.prerelease.is_empty()))
        };
        if !gt.into_iter().chain(lt).all(passes) {
            return None;
        }
        return Some(dom.iter().all(passes));
    }
    let prerelease_allowed = |v: &SemVer| {
        o.include_prerelease
            || v.prerelease.is_empty()
            || dom
                .iter()
                .filter_map(|c| c.semver.as_ref())
                .any(|s| !s.prerelease.is_empty() && s.core() == v.core())
    };
    for c in dom {
        if c.operator.is_empty() && !same {
            return Some(false);
        }
        for bound in [gt, lt].into_iter().flatten() {
            let v = bound.semver.as_ref()?;
            if !(prerelease_allowed(v) || (bound.operator == "<" && v.prerelease == ["0"])) {
                return Some(false);
            }
            let lower = bound.operator.starts_with('>');
            if !c.operator.is_empty() && c.operator.starts_with('>') == lower {
                if tighter(bound, c, lower) {
                    return Some(false);
                }
            } else if (bound.operator.ends_with('=') && !c.test(v)) || gt.is_none() || lt.is_none()
            {
                return Some(false);
            }
        }
    }
    Some(true)
}
