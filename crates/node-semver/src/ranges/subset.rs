use crate::{Comparator, Error, Options, Range, RangeInput, SemVer};

pub fn subset<'a>(
    sub: impl Into<RangeInput<'a>>,
    dom: impl Into<RangeInput<'a>>,
) -> Result<bool, Error> {
    subset_with(sub, dom, Options::default())
}
pub fn subset_with<'a>(
    sub: impl Into<RangeInput<'a>>,
    dom: impl Into<RangeInput<'a>>,
    o: Options,
) -> Result<bool, Error> {
    let (sub, dom) = (sub.into(), dom.into());
    if match (sub, dom) {
        (RangeInput::Raw(a), RangeInput::Raw(b)) => a == b,
        (RangeInput::Parsed(a), RangeInput::Parsed(b)) => std::ptr::eq(a, b),
        (RangeInput::Comparator(a), RangeInput::Comparator(b)) => std::ptr::eq(a, b),
        _ => false,
    } {
        return Ok(true);
    }
    let sub = Range::from_input(sub, o)?;
    let dom = Range::from_input(dom, o)?;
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
            if std::sync::Arc::ptr_eq(a, b) {
                saw_non_null = true;
                continue 'outer;
            }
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
    let cmp = match (&other.semver, &curr.semver) {
        (Some(a), Some(b)) => a.compare_npm(b),
        _ => other.semver.cmp(&curr.semver),
    };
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
        let order = g.semver.as_ref()?.compare_npm(l.semver.as_ref()?);
        same = order.is_eq();
        if order.is_gt() || (same && (g.operator != ">=" || l.operator != "<=")) {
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
    // The matching prerelease tuple may occur anywhere in the domain.
    // Scan for it once per bound instead of once per domain comparator.
    for bound in [gt, lt].into_iter().flatten() {
        let v = bound.semver.as_ref()?;
        if !(prerelease_allowed(v) || (bound.operator == "<" && v.prerelease == ["0"])) {
            return Some(false);
        }
        let lower = bound.operator.starts_with('>');
        for c in dom {
            if c.operator.is_empty() && !same {
                return Some(false);
            }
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

// npm/node-semver 10745038 ranges/subset.js uses compare for both
// tighter bounds and the empty interval check in simpleSubset.
#[test]
fn rounded_prerelease_numbers_use_operator_ties_for_subsets() {
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    for (sub, dom, expected) in [
        (format!(">={a}"), format!(">={b}"), true),
        (format!(">{a}"), format!(">={b}"), true),
        (format!(">={a}"), format!(">{b}"), false),
        (format!("<={b}"), format!("<={a}"), true),
        (format!(">{a} <{b}"), "2.x".to_owned(), true),
        (format!(">={a} <={b}"), a.to_owned(), true),
    ] {
        assert_eq!(subset(sub.as_str(), dom.as_str()), Ok(expected));
    }
}

// npm/node-semver 10745038 ranges/subset.js, needDomGTPre and
// needDomLTPre, including the exclusive less-than zero exception.
#[test]
fn prerelease_tuples_can_be_supplied_by_late_domain_comparators() {
    let lower = ">=1.2.3-pre";
    let ordinary = ">=1.0.0 <2.0.0";
    for (upper, last, expected) in [
        ("<2.0.0", ">=1.2.3-alpha", true),
        ("<2.0.0", ">=1.2.2-alpha", false),
        ("<2.0.0-0", ">=1.2.3-alpha", true),
        ("<2.0.0-beta", ">=1.2.3-alpha", false),
        ("<2.0.0-beta", ">=1.2.3-alpha <2.0.0-rc", true),
    ] {
        let sub = format!("{lower} {upper}");
        let dom = format!("{ordinary} {last}");
        assert_eq!(subset(&sub, &dom), Ok(expected));
        let options = Options {
            include_prerelease: true,
            ..Options::default()
        };
        assert_eq!(subset_with(&sub, &dom, options), Ok(true));
    }
}
