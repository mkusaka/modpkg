use crate::{Comparator, Error, Options, Range, RangeInput, SemVer, VersionInput};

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
    outside_input(v, r, direction, o)
}

/// Apply outside.js to raw or parsed operands, rebuilding ranges from their
/// original expression when the caller changes the prerelease policy.
pub fn outside_input<'a>(
    v: impl Into<VersionInput<'a>>,
    r: impl Into<RangeInput<'a>>,
    direction: &str,
    o: Options,
) -> Result<bool, Error> {
    let version = v.into().construct(o)?;
    let input = r.into();
    let range = Range::from_input(input, o)?;
    let inclusive = match direction {
        ">" => ">=",
        "<" => "<=",
        _ => return Err(Error::InvalidDirection),
    };
    // outside calls satisfies on the constructed Range. A range made
    // directly from a Comparator is rebuilt from its normalized spelling.
    if crate::try_satisfies_input(version.as_ref(), range.as_ref(), o)? {
        return Ok(false);
    }
    // gtfn compares the first bound with itself before checking direction.
    // Only a direct Comparator can retain a different loose flag here.
    if let RangeInput::Comparator(c) = input
        && let Some(bound) = &c.semver
    {
        let _ = SemVer::from_version(bound, o)?;
    }
    let compare = |a: &SemVer, b: &SemVer| {
        if direction == ">" {
            a.compare_npm(b)
        } else {
            b.compare_npm(a)
        }
    };
    static ANY: std::sync::LazyLock<Comparator> = std::sync::LazyLock::new(|| {
        Comparator::parse_with(">=0.0.0", Options::default()).expect("valid wildcard bound")
    });
    let strict = std::cell::LazyCell::new(|| SemVer::from_version(&version, Options::default()));
    for set in &range.set {
        // outside.js compares every bound in the current group before
        // checking the high edge, even if satisfies stopped at an earlier
        // comparator. IncludePrerelease forces SemVer to reparse the bound.
        if Range::recheck_bounds(&range.raw, o) {
            for bound in set.iter().filter_map(|c| c.semver.as_ref()) {
                if !bound.prerelease.is_empty() {
                    let _ = SemVer::from_version(bound, o)?;
                }
            }
        }
        let mut iter = set
            .iter()
            .map(|c| if c.semver.is_none() { &ANY } else { c });
        let mut high = iter.next().ok_or(Error::InvalidRange)?;
        let mut low = high;
        for c in iter {
            let current = c.semver.as_ref().ok_or(Error::InvalidRange)?;
            let upper = high.semver.as_ref().ok_or(Error::InvalidRange)?;
            let lower = low.semver.as_ref().ok_or(Error::InvalidRange)?;
            if compare(current, upper).is_gt() {
                high = c;
            } else if compare(current, lower).is_lt() {
                low = c;
            }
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
        let version = strict.as_ref().map_err(Clone::clone)?;
        let edge = SemVer::from_version(edge, Options::default())?;
        let ord = compare(version, &edge);
        if ((low.operator.is_empty() || low.operator == direction) && !ord.is_gt())
            || (low.operator == inclusive && ord.is_lt())
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// npm/node-semver 10745038 test/ranges/outside.js "ltr tests" and
// "gtr tests", extending both to the normalized loose length boundary.
#[test]
fn outside_checks_reached_groups_even_after_failed_conjunctions() {
    let raw = format!("1.2.3{}bbb", "a.".repeat(124));
    let opts = Options {
        loose: true,
        include_prerelease: true,
    };
    for direction in ["<", ">"] {
        let check = |spec: &str| outside("2.0.0", spec, direction, opts);
        let error = Err(Error::InvalidVersion);
        assert_eq!(check(&format!(">={raw} || 2.0.0")), error);
        assert_eq!(check(&format!(">3.0.0 >={raw}")), error);
        assert_eq!(check(&format!("2.0.0 || >={raw}")), Ok(false));
        assert_eq!(check(&format!(">={raw} || *")), Ok(false));
    }
}

// npm/node-semver 10745038 test/ranges/outside.js "ltr tests" and
// "gtr tests", extended to Comparator operands in ranges/outside.js.
#[test]
fn direct_comparators_recheck_satisfaction_and_validate_the_first_edge() {
    let strict = Options::default();
    let loose = Options {
        loose: true,
        ..strict
    };
    let edge = Comparator::parse_with(">=01.02.03-09007199254740991", loose).unwrap();
    for direction in ["<", ">"] {
        let result = outside_input("2.0.0", &edge, direction, strict);
        assert_eq!(result, Err(Error::InvalidVersion));
        assert_eq!(outside_input("2.0.0", &edge, direction, loose), Ok(false));
    }
    let raw = format!(">=1.2.3{}bbb", "a.".repeat(124));
    let edge = Comparator::parse_with(&raw, loose).unwrap();
    assert_eq!(outside_input("2.0.0", &edge, "<", loose), Ok(true));
    assert_eq!(outside_input("2.0.0", &edge, ">", loose), Ok(false));
}

// npm/node-semver 10745038 ranges/outside.js, wildcard and strict edge checks.
#[test]
fn loose_outside_only_converts_the_version_at_a_strict_edge() {
    let o = Options {
        loose: true,
        ..Default::default()
    };
    let loose = "01.02.03-09007199254740991";
    assert_eq!(gtr_with(loose, "*", o), Ok(false));
    assert_eq!(ltr_with(loose, "*", o), Ok(true));
    assert_eq!(gtr_with(loose, "<1.0.0", o), Ok(true));
    let either = "1.2.3 || 1.4.0";
    assert_eq!(gtr_with(loose, either, o), Err(Error::InvalidVersion));
    assert_eq!(gtr_with("02.00.03-beta", either, o), Ok(true));
    assert_eq!(ltr_with("02.00.03-beta", either, o), Ok(false));
}

// npm/node-semver 10745038 ranges/outside.js retains the first
// comparator as both edges if gtfn and ltfn see a numeric tie.
#[test]
fn outside_keeps_the_first_operator_on_a_rounded_prerelease_tie() {
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    for value in [a, b] {
        let first = format!(">{a} <{b}");
        assert_eq!(gtr(value, &first), Ok(false));
        assert_eq!(ltr(value, &first), Ok(true));
        let second = format!("<{a} >{b}");
        assert_eq!(gtr(value, &second), Ok(true));
        assert_eq!(ltr(value, &second), Ok(false));
    }
}

// npm/node-semver 10745038 test/ranges/outside.js, "gtr tests", "ltr tests"
// and the corresponding negative cases, extended to parsed operands.
#[test]
fn outside_accepts_version_and_range_objects() {
    let opts = Options::default();
    for (spec, low, high) in [
        ("~1.2.2", "1.2.1", "1.3.0"),
        ("~0.6.1-1", "0.6.1-0", "0.7.1-1"),
        ("1.0.0 - 2.0.0", "0.0.1", "2.0.1"),
        ("1.2.x || 2.x", "1.0.0", "3.0.0"),
        ("0.1.20 || 1.2.4", "0.1.5", "1.2.5"),
    ] {
        let range = Range::parse(spec).unwrap();
        for (text, less) in [(low, true), (high, false)] {
            let version = SemVer::parse(text).unwrap();
            assert_eq!(outside_input(&version, &range, "<", opts), Ok(less));
            assert_eq!(outside_input(&version, &range, ">", opts), Ok(!less));
            assert_eq!(ltr(text, spec), Ok(less));
            assert_eq!(gtr(text, spec), Ok(!less));
        }
    }
    let range = Range::parse("1.2").unwrap();
    let v = SemVer::parse("1.2.0-alpha").unwrap();
    let pre = Options {
        include_prerelease: true,
        ..opts
    };
    assert_eq!(outside_input(&v, &range, "<", pre), Ok(false));
    assert_eq!(outside_input(&v, &range, "<", opts), Ok(true));
    let bad = outside_input(&v, &range, "blerg", opts);
    assert_eq!(bad, Err(Error::InvalidDirection));
}
