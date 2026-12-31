use crate::{Error, Range, RangeInput, SemVer};
pub fn min_version<'a>(s: impl Into<RangeInput<'a>>) -> Result<Option<SemVer>, Error> {
    min_version_with(s, crate::Options::default())
}
pub fn min_version_with<'a>(
    s: impl Into<RangeInput<'a>>,
    o: crate::Options,
) -> Result<Option<SemVer>, Error> {
    let r = Range::from_input(s, o)?;
    for start in ["0.0.0", "0.0.0-0"] {
        let v = SemVer::parse(start)?;
        if r.try_test(&v)? {
            return Ok(Some(v));
        }
    }
    let mut min = None;
    for set in &r.set {
        let mut lower = None;
        for c in set.iter() {
            let Some(bound) = &c.semver else {
                continue;
            };
            // npm constructs a strict SemVer from comparator.semver.version
            // before checking the operator, including for upper bounds.
            let parsed = SemVer::from_version(bound, Default::default())?;
            if matches!(c.operator, "<" | "<=") {
                continue;
            }
            let mut v = parsed.into_owned();
            v.build.clear();
            match c.operator {
                ">" if v.prerelease.is_empty() => v.patch += 1,
                ">" => v.prerelease.push("0".into()),
                _ => {}
            }
            if lower.as_ref().is_none_or(|c| v.compare_npm(c).is_gt()) {
                lower = Some(v);
            }
        }
        if let Some(v) = lower
            && min.as_ref().is_none_or(|c| v.compare_npm(c).is_lt())
        {
            min = Some(v);
        }
    }
    match min {
        Some(version) if r.try_test(&version)? => Ok(Some(version)),
        _ => Ok(None),
    }
}

// npm/node-semver 10745038 ranges/min-version.js tests both the
// initial 0.0.0-0 candidate and the calculated lower bound.
#[test]
fn minimum_propagates_missing_direct_comparator_options() {
    for raw in ["<0.0.0", ">=1.0.0-0", ">1.2.3-beta.0"] {
        let cmp = crate::Comparator::parse_with(raw, Default::default()).unwrap();
        assert_eq!(min_version(&cmp), Err(Error::MissingRangeOptions));
        assert_eq!(min_version(raw).unwrap().is_none(), raw == "<0.0.0");
    }
}

// npm/node-semver 10745038 ranges/min-version.js uses gt within a
// conjunction and lt between alternatives. Equal bounds keep their order.
#[test]
fn minimum_keeps_the_first_bound_when_prerelease_numbers_round_equal() {
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    for (first, second) in [(a, b), (b, a)] {
        for join in [" ", " || "] {
            let raw = format!(">={first}{join}>={second}");
            let minimum = min_version(raw.as_str()).unwrap().unwrap();
            assert_eq!(minimum.to_string(), first);
        }
    }
}

// npm/node-semver 10745038 ranges/min-version.js clones bounds before
// incrementing. Reusing a parsed range must leave its comparators intact.
#[test]
fn minimum_of_a_parsed_range_respects_options_and_preserves_the_input() {
    let range = Range::parse("1.2").unwrap();
    let pre = crate::Options {
        include_prerelease: true,
        ..Default::default()
    };
    let first = min_version_with(&range, pre).unwrap().unwrap();
    assert_eq!(first.to_string(), "1.2.0-0");
    let stable = min_version(&range).unwrap().unwrap();
    assert_eq!(stable.to_string(), "1.2.0");

    let cmp = crate::Comparator::parse_with(">1.2.3+abc", Default::default()).unwrap();
    for _ in 0..2 {
        let next = min_version(&cmp).unwrap().unwrap();
        assert_eq!(next.to_string(), "1.2.4");
        assert_eq!(cmp.to_string(), ">1.2.3");
    }
}

// npm/node-semver 10745038 test/ranges/min-version.js "minimum version
// in range tests", extended to the strict clone of a loose comparator.
#[test]
fn loose_minimum_reparses_the_normalized_bound() {
    let options = crate::Options {
        loose: true,
        include_prerelease: true,
    };
    for (range, expected) in [
        (">=01.02.03+abc", "1.2.3"),
        (">1.2.3-01", "1.2.3-1.0"),
        ("<2 || >4", "0.0.0"),
    ] {
        let version = min_version_with(range, options).unwrap().unwrap();
        assert_eq!(version.to_string(), expected);
        assert_eq!(version.options, crate::Options::default());
        assert!(version.build.is_empty());
    }
    // Numbers at MAX_SAFE_INTEGER retain their leading zero as strings
    // in loose mode. That spelling remains invalid under strict parsing.
    for range in [
        ">1.2.3-09007199254740991",
        "<2.0.0-09007199254740991 >=1.2.3",
    ] {
        assert!(min_version_with(range, options).is_err());
    }
}
