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
    let loose_operand = [sub, dom].iter().any(|input| match input {
        RangeInput::Comparator(c) => c
            .semver
            .as_ref()
            .is_some_and(|v| v.options.loose && !v.prerelease.is_empty()),
        _ => false,
    });
    let sub = Range::from_input(sub, o)?;
    let dom = Range::from_input(dom, o)?;
    // A loose comparator may normalize to a spelling that cannot be
    // reparsed. In particular an added hyphen can exceed MAX_LENGTH.
    let longest = sub.raw.len().max(dom.raw.len());
    let loose_operand = loose_operand || o.loose && longest >= crate::MAX_LENGTH;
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
            let result = simple_subset(a, b, o, &min, loose_operand)?;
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

// Direct Comparator inputs bypass the Range parser. For an exact subset,
// satisfies(eq, String(c), options) treats an invalid domain as a miss,
// but a non-wildcard comparison can throw when converting the version.
fn exact_subset<'a>(
    v: &SemVer,
    bounds: impl IntoIterator<Item = &'a Comparator>,
    o: Options,
) -> Result<bool, Error> {
    for c in bounds {
        let Ok(range) = Range::parse_with(&c.to_string(), o) else {
            return Ok(false);
        };
        if !range.try_test(v)? {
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
    loose_operand: bool,
) -> Result<Option<bool>, Error> {
    let any = |x: &[Comparator]| x.len() == 1 && x[0].semver.is_none();
    if any(dom) && (o.include_prerelease || any(sub)) {
        return Ok(Some(true));
    }
    let sub = if any(sub) { min } else { sub };
    let dom = if any(dom) { min } else { dom };
    let validate = |a: &Comparator, b: &Comparator| -> Result<(), Error> {
        if loose_operand {
            for bound in [a, b] {
                let version = bound.semver.as_ref().ok_or(Error::InvalidVersion)?;
                let _ = SemVer::from_version(version, o)?;
            }
        }
        Ok(())
    };
    let (mut eq, mut gt, mut lt) = (None, None, None);
    for c in sub {
        let lower = c.operator.starts_with('>');
        if c.operator.is_empty() {
            if eq.is_some() {
                return Ok(None);
            }
            eq = c.semver.as_ref();
        } else {
            let bound = if lower { &mut gt } else { &mut lt };
            if let Some(prev) = *bound {
                validate(prev, c)?;
                if !tighter(prev, c, lower) {
                    continue;
                }
            }
            *bound = Some(c);
        }
    }
    let mut same = false;
    if let (Some(g), Some(l)) = (gt, lt) {
        validate(g, l)?;
        let low = g.semver.as_ref().ok_or(Error::InvalidVersion)?;
        let high = l.semver.as_ref().ok_or(Error::InvalidVersion)?;
        let order = low.compare_npm(high);
        same = order.is_eq();
        if order.is_gt() || (same && (g.operator != ">=" || l.operator != "<=")) {
            return Ok(None);
        }
    }
    if let Some(v) = eq {
        if loose_operand {
            if !exact_subset(v, gt.into_iter().chain(lt), o)? {
                return Ok(None);
            }
            return exact_subset(v, dom, o).map(Some);
        }
        let passes = |c: &Comparator| {
            c.test(v)
                && (o.include_prerelease
                    || v.prerelease.is_empty()
                    || c.semver
                        .as_ref()
                        .is_some_and(|x| x.core() == v.core() && !x.prerelease.is_empty()))
        };
        if !gt.into_iter().chain(lt).all(passes) {
            return Ok(None);
        }
        return Ok(Some(dom.iter().all(passes)));
    }
    // As in higherGT and lowerLT, compare matching bounds before
    // rejecting an unmatched prerelease tuple. An inclusive bound on
    // the opposite side instead calls the domain comparator's test.
    let mut missing_direction = false;
    for c in dom {
        missing_direction |= (gt.is_none() && c.operator.starts_with('>'))
            || (lt.is_none() && c.operator.starts_with('<'));
        for bound in [gt, lt].into_iter().flatten() {
            let v = bound.semver.as_ref().ok_or(Error::InvalidVersion)?;
            let lower = bound.operator.starts_with('>');
            if !c.operator.is_empty() && c.operator.starts_with('>') == lower {
                validate(bound, c)?;
                if tighter(bound, c, lower) {
                    return Ok(Some(false));
                }
            } else if bound.operator.ends_with('=') {
                if loose_operand && let Some(target) = &c.semver {
                    // Comparator.test uses its own loose flag. Ordinary
                    // range bounds were constructed with includePrerelease
                    // disabled even when the comparator enables it.
                    let options = Options {
                        include_prerelease: o.include_prerelease,
                        ..target.options
                    };
                    let _ = SemVer::from_version(v, options)?;
                    let _ = SemVer::from_version(target, options)?;
                }
                if !c.test(v) {
                    return Ok(Some(false));
                }
            }
        }
        if c.operator.is_empty() && !same {
            return Ok(Some(false));
        }
    }
    if missing_direction {
        return Ok(Some(false));
    }
    // The matching prerelease tuple may occur anywhere in the domain.
    for bound in [gt, lt].into_iter().flatten() {
        let v = bound.semver.as_ref().ok_or(Error::InvalidVersion)?;
        if o.include_prerelease
            || v.prerelease.is_empty()
            || (bound.operator == "<" && v.prerelease == ["0"])
        {
            continue;
        }
        let matched = dom
            .iter()
            .filter_map(|c| c.semver.as_ref())
            .any(|s| !s.prerelease.is_empty() && s.core() == v.core());
        if !matched {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

// npm/node-semver 10745038 ranges/subset.js calls satisfies(eq, String(c))
// for both the subset's own bounds and the enclosing domain.
#[test]
fn exact_subsets_reparse_long_loose_comparators() {
    let raw = format!("1.2.3{}bbb", "a.".repeat(124));
    for include_prerelease in [false, true] {
        let opts = Options {
            loose: true,
            include_prerelease,
        };
        let check = |a: &str, b: &str| subset_with(a, b, opts);
        assert_eq!(check("1.2.3-z", &format!(">={raw}")), Ok(false));
        assert_eq!(check(&format!("1.2.3-z >={raw}"), ">=2.0.0"), Ok(true));
        let expected = if include_prerelease {
            Err(Error::InvalidVersion)
        } else {
            Ok(true)
        };
        assert_eq!(check(&raw, ">=1.2.3-0"), expected);
    }
}

// npm/node-semver 10745038 ranges/subset.js calls compare in higherGT,
// lowerLT and the interval check, and Comparator.test across directions.
#[test]
fn subset_orders_normalized_bounds_with_the_requested_options() {
    let raw = format!("1.2.3{}bbb", "a.".repeat(124));
    let opts = Options {
        loose: true,
        include_prerelease: true,
    };
    for (sub, dom) in [
        (format!(">={raw}"), ">=1.2.3-0"),
        (format!(">={raw}"), "<3.0.0"),
        (format!(">={raw} <3.0.0"), "<3.0.0"),
        (format!(">={raw} >=1.0.0"), ">=1.2.3-0"),
    ] {
        let result = subset_with(sub.as_str(), dom, opts);
        assert_eq!(result, Err(Error::InvalidVersion));
        assert_eq!(subset_with(sub.as_str(), "*", opts), Ok(true));
    }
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

// npm/node-semver 10745038 test/ranges/subset.js object cases, extended
// to direct loose comparators in the simpleSubset equality branch.
#[test]
fn exact_subset_distinguishes_version_errors_from_invalid_domains() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let exact = Comparator::parse_with("1.2.3-09007199254740991", loose).unwrap();
    let normalized = "1.2.3-9007199254740991";
    assert_eq!(subset(&exact, &exact), Ok(true));
    assert_eq!(subset(&exact, ">=1.2.3-0"), Err(Error::InvalidVersion));
    assert_eq!(subset_with(&exact, ">=1.2.3-0", loose), Ok(true));
    assert_eq!(subset(&exact, "*"), Ok(false));
    let pre = Options {
        include_prerelease: true,
        ..Options::default()
    };
    assert_eq!(subset_with(&exact, "*", pre), Ok(true));
    let lower = Comparator::parse_with(">=1.2.3-09007199254740991", loose).unwrap();
    for domain in [&exact, &lower] {
        assert_eq!(subset(normalized, domain), Ok(false));
        assert_eq!(subset_with(normalized, domain, loose), Ok(true));
    }
}

// npm/node-semver 10745038 ranges/subset.js higherGT, lowerLT and the
// opposite-side Comparator.test calls for inclusive bounds only.
#[test]
fn direct_bounds_convert_versions_only_for_evaluated_comparisons() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let bound = |op: &str| {
        let raw = format!("{op}1.2.3-09007199254740991");
        Comparator::parse_with(&raw, loose).unwrap()
    };
    for (op, same, opposite) in [
        (">", ">=1.2.3-0", "<=1.2.3-0"),
        ("<", "<=1.2.3-0", ">=1.2.3-0"),
    ] {
        let exclusive = bound(op);
        let inclusive = bound(&format!("{op}="));
        assert_eq!(subset(&exclusive, same), Err(Error::InvalidVersion));
        assert_eq!(subset(same, &inclusive), Err(Error::InvalidVersion));
        assert_eq!(subset(&exclusive, opposite), Ok(false));
        assert_eq!(subset(&inclusive, opposite), Err(Error::InvalidVersion));
        assert_eq!(subset(opposite, &inclusive), Ok(false));
    }
}
