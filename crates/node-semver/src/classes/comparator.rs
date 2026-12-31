use crate::internal::constants::{MAX_LENGTH, whitespace};
use crate::{Error, Options, SemVer};
use std::{borrow::Cow, fmt};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparator {
    pub operator: &'static str,
    pub semver: Option<SemVer>,
}

pub(crate) fn split_operator(s: &str) -> (&'static str, &str) {
    for op in ["<=", ">=", "<", ">", "="] {
        if let Some(tail) = s.strip_prefix(op) {
            return (if op == "=" { "" } else { op }, tail);
        }
    }
    ("", s)
}
impl Comparator {
    /// Reuse a parsed bound when loose mode agrees. ANY has no bound
    /// or parser state to rebuild. The enclosing range owns prerelease policy.
    pub fn from_comparator(value: &Self, options: Options) -> Result<Cow<'_, Self>, Error> {
        if let Some(bound) = &value.semver
            && bound.options.loose != options.loose
        {
            return Self::parse_with(&value.to_string(), options).map(Cow::Owned);
        }
        Ok(Cow::Borrowed(value))
    }

    pub fn parse_with(s: &str, o: Options) -> Result<Self, Error> {
        let s = s.trim_matches(whitespace);
        let (operator, v) = split_operator(s);
        let semver = if s.is_empty() {
            None
        } else {
            // Comparator collapses whitespace before SemVer checks length.
            // Short loose prefixes already consume the same whitespace.
            let v = v.trim_matches(whitespace);
            let version = if o.loose && v.len() > MAX_LENGTH {
                super::range::normalize(v)
            } else {
                Cow::Borrowed(v)
            };
            // Comparator.parse passes only the loose flag to the bound's
            // SemVer constructor. The range retains its prerelease policy.
            let options = Options {
                loose: o.loose,
                include_prerelease: false,
            };
            Some(SemVer::parse_with(&version, options)?)
        };
        Ok(Self { operator, semver })
    }
    pub fn test_str(&self, value: &str, options: Options) -> bool {
        self.semver.is_none() || SemVer::parse_with(value, options).is_ok_and(|v| self.test(&v))
    }
    /// An absent comparator version represents node-semver's ANY sentinel.
    pub fn test_version(&self, value: Option<&SemVer>) -> bool {
        value.is_none_or(|v| self.test(v))
    }
    pub fn test(&self, v: &SemVer) -> bool {
        let Some(target) = &self.semver else {
            return true;
        };
        let order = v.compare_npm(target);
        match self.operator {
            "<" => order.is_lt(),
            ">" => order.is_gt(),
            "<=" => order.is_le(),
            ">=" => order.is_ge(),
            _ => order.is_eq(),
        }
    }
    // node-semver compares normalized version strings here. Distinct large
    // prerelease numbers can have equal precedence after JS Number conversion.
    pub(super) fn same_version(&self, other: &Self) -> bool {
        match (&self.semver, &other.semver) {
            (Some(a), Some(b)) => a.core() == b.core() && a.prerelease == b.prerelease,
            (None, None) => true,
            _ => false,
        }
    }
    pub fn try_intersects(&self, other: Option<&Self>, options: Options) -> Result<bool, Error> {
        let other = other.ok_or(Error::MissingComparator)?;
        // Exact comparisons rebuild the opposite range from its normalized
        // spelling. Loose input can keep a leading zero on a large numeric
        // identifier, or gain a hyphen beyond the version length limit.
        let loose = |c: &Self| {
            c.semver
                .as_ref()
                .is_some_and(|v| v.options.loose && !v.prerelease.is_empty())
        };
        if loose(self) || loose(other) {
            if self.operator.is_empty() && self.semver.is_some() {
                let range = crate::Range::parse_with(&other.to_string(), options)?;
                return Ok(range.test_str(&self.to_string()));
            }
            if other.operator.is_empty()
                && let Some(version) = &other.semver
                && self.semver.is_some()
            {
                let range = crate::Range::parse_with(&self.to_string(), options)?;
                // On the right the version is passed as an object. Only
                // a non-wildcard comparator calls cmp and reconstructs it.
                if range.set[0][0].semver.is_some() {
                    let _ = SemVer::from_version(version, options)?;
                }
                return Ok(range.test(version));
            }
        }
        self.intersects_parsed(other, options)
    }
    pub fn intersects(&self, other: &Self, o: Options) -> bool {
        self.try_intersects(Some(other), o).unwrap_or(false)
    }
    fn intersects_parsed(&self, other: &Self, o: Options) -> Result<bool, Error> {
        let Some(a) = &self.semver else {
            return Ok(true);
        };
        let Some(b) = &other.semver else {
            // node-semver tests an exact left operand against Range("")
            // before checking the right-hand ANY sentinel. That range
            // excludes prereleases unless explicitly requested.
            let any = !self.operator.is_empty() || o.include_prerelease;
            return Ok(any || a.prerelease.is_empty());
        };
        for (lhs, rhs, v) in [(self, other, a), (other, self, b)] {
            if lhs.operator.is_empty() {
                return Ok(rhs.test(v)
                    && (o.include_prerelease
                        || v.prerelease.is_empty()
                        || rhs
                            .semver
                            .as_ref()
                            .is_some_and(|r| !r.prerelease.is_empty() && r.core() == v.core())));
            }
        }
        // Compare the parsed components directly. Formatting both operands
        // here would allocate for every pair in a range intersection.
        let empty = |op: &str, v: &SemVer| {
            op == "<" && v.core() == [0, 0, 0] && (!o.include_prerelease || v.prerelease == ["0"])
        };
        if empty(self.operator, a) || empty(other.operator, b) {
            return Ok(false);
        }
        let increasing = self.operator.starts_with('>');
        if increasing == other.operator.starts_with('>')
            || (self.operator.ends_with('=')
                && other.operator.ends_with('=')
                && self.same_version(other))
        {
            return Ok(true);
        }
        // Only opposite bounds reach cmp, which reconstructs both
        // SemVer instances with the intersection options.
        for v in [a, b] {
            if v.options.loose && !v.prerelease.is_empty() {
                let _ = SemVer::from_version(v, o)?;
            }
        }
        let (low, high) = if increasing { (a, b) } else { (b, a) };
        Ok(low.compare_npm(high).is_lt())
    }
}
impl fmt::Display for Comparator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(v) = &self.semver {
            write!(f, "{}{v}", self.operator)?;
        }
        Ok(())
    }
}

// npm/node-semver 10745038 test/ranges/intersects.js "intersect comparators"
// with an overlength normalized prerelease at the final cmp call.
#[test]
fn opposite_intersections_convert_only_after_shortcuts() {
    let opts = Options {
        loose: true,
        include_prerelease: true,
    };
    let raw = format!("1.2.3{}bbb", "a.".repeat(124));
    let left = format!(">={raw}");
    let check = |right: &str| crate::intersects_with(left.as_str(), right, opts);
    assert_eq!(check("<3.0.0"), Err(Error::InvalidVersion));
    assert_eq!(check(">1.0.0"), Ok(true));
    assert_eq!(check(&format!("<={raw}")), Ok(true));
    assert_eq!(check("<0.0.0-0"), Ok(false));

    let bad = Comparator::parse_with(">=1.2.3-09007199254740991", opts).unwrap();
    let strict = Options::default();
    let upper = Comparator::parse_with("<=2.0.0", strict).unwrap();
    let result = bad.try_intersects(Some(&upper), strict);
    assert_eq!(result, Err(Error::InvalidVersion));
}

// npm/node-semver 10745038 test/ranges/intersects.js "intersect comparators"
// extended to exact loose comparators tested with strict options.
#[test]
fn loose_exact_intersections_reparse_the_left_string_and_right_range() {
    let loose = Options {
        loose: true,
        include_prerelease: true,
    };
    let strict = Options {
        loose: false,
        ..loose
    };
    let parse = |s: &str| Comparator::parse_with(s, loose).unwrap();
    let exact = parse("1.2.3-09007199254740991");
    let lower = parse(">=1.2.3-0");
    let any = parse("");
    for other in [&any, &lower] {
        assert_eq!(exact.try_intersects(Some(other), strict), Ok(false));
        assert!(exact.intersects(other, loose));
        assert!(other.intersects(&exact, loose));
    }
    assert!(any.intersects(&exact, strict));
    assert_eq!(
        lower.try_intersects(Some(&exact), strict),
        Err(Error::InvalidVersion)
    );
    assert_eq!(
        exact.try_intersects(Some(&exact), strict),
        Err(Error::InvalidComparator(exact.to_string()))
    );
    let long = parse(&format!("1.2.3{}", "a".repeat(251)));
    assert!(!long.intersects(&lower, loose));
    assert!(any.intersects(&long, loose));
    assert!(parse("1.2.3-00001").intersects(&lower, strict));
}

// npm/node-semver@10745038 test/ranges/intersects.js "intersect comparators".
// Opposite inclusive bounds compare the normalized text for equality,
// but strict inequality uses JS Number precedence.
#[test]
fn rounded_prerelease_ties_do_not_open_an_interval() {
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    let options = Options::default();
    for (left, right, expected) in [
        (">", "<", false),
        (">=", "<=", false),
        ("", "<=", true),
        ("", "", true),
    ] {
        let l = Comparator::parse_with(&format!("{left}{a}"), options).unwrap();
        let r = Comparator::parse_with(&format!("{right}{b}"), options).unwrap();
        assert_eq!(l.intersects(&r, options), expected);
        assert_eq!(r.intersects(&l, options), expected);
    }
}

// npm/node-semver@10745038 classes/comparator.js intersects, extending
// test/ranges/intersects.js "intersect comparators" at the zero boundary.
#[test]
fn zero_bound_intersections_distinguish_the_lowest_prerelease() {
    for include_prerelease in [false, true] {
        let options = Options {
            include_prerelease,
            ..Options::default()
        };
        let upper = Comparator::parse_with("<2.0.0", options).unwrap();
        for (spec, expected) in [
            ("<0.0.0", include_prerelease),
            ("<0.0.0-0", false),
            ("<0.0.0-0.1", include_prerelease),
            ("<0.0.0-alpha", include_prerelease),
            ("<=0.0.0", true),
            ("<0.0.1", true),
            ("<0.1.0", true),
            (">0.0.0", true),
            (">=0.0.0-0", true),
        ] {
            let cmp = Comparator::parse_with(spec, options).unwrap();
            assert_eq!(cmp.intersects(&upper, options), expected, "{spec}");
            assert_eq!(upper.intersects(&cmp, options), expected, "{spec}");
        }
    }
}

// npm/node-semver 10745038 test/classes/comparator.js "comparator testing".
#[test]
fn parsed_comparators_rebuild_only_when_loose_mode_changes() {
    let strict = Options::default();
    let loose = Options {
        loose: true,
        ..strict
    };
    let cmp = Comparator::parse_with(">=1.2.3", strict).unwrap();
    for opts in [strict, loose] {
        let copy = Comparator::from_comparator(&cmp, opts).unwrap();
        assert!(copy.test_str("1.2.4", opts));
        assert!(!copy.test_str("not a version string", opts));
        assert_eq!(std::ptr::eq(copy.as_ref(), &cmp), !opts.loose);
    }
    let cmp = Comparator::parse_with(">=01.02.03+build", loose).unwrap();
    let pre = Options {
        include_prerelease: true,
        ..loose
    };
    let same = Comparator::from_comparator(&cmp, pre).unwrap();
    assert!(std::ptr::eq(same.as_ref(), &cmp));
    assert_eq!(same.semver.as_ref().unwrap().build, ["build"]);
    let rebuilt = Comparator::from_comparator(&cmp, strict).unwrap();
    assert_eq!(rebuilt.to_string(), ">=1.2.3");
    assert!(rebuilt.semver.as_ref().unwrap().build.is_empty());
}

// npm/node-semver 10745038 test/ranges/intersects.js "intersect comparators"
// and "ranges intersect", extended to the order of exact and ANY operands.
#[test]
fn exact_prerelease_on_the_left_observes_the_wildcard_range_policy() {
    for loose in [false, true] {
        for include_prerelease in [false, true] {
            let options = Options {
                loose,
                include_prerelease,
            };
            let intersects = |a: &str, b: &str| crate::intersects_with(a, b, options).unwrap();
            for spec in ["1.2.3-alpha", "=1.2.3-rc.1", "1.2.3-alpha || 2.0.0-rc"] {
                assert_eq!(intersects(spec, "*"), include_prerelease, "{spec}");
                assert!(intersects("*", spec), "{spec}");
            }
            let stable = "1.2.3-rc || 2.0.0";
            for spec in ["1.2.3", ">=1.2.3-alpha", "~1.2.3-alpha", stable] {
                assert!(intersects(spec, "*"), "{spec}");
                assert!(intersects("*", spec), "{spec}");
            }
        }
    }
}
