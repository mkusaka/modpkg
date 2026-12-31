//! Optional source-preserving representation of npm's SemVer class.
use super::semver::IncState;
use crate::{Error, Options, SemVer};
use std::{borrow::Cow, cmp::Ordering, fmt};

/// Keep the exact constructor input alongside the normalized version.
/// Range parsing can continue to use the smaller [`SemVer`] directly.
#[derive(Clone, Debug)]
pub struct RawSemVer {
    parsed: SemVer,
    version: String,
    raw: String,
    state: IncState,
}

impl RawSemVer {
    pub fn parse(input: &str) -> Result<Self, Error> {
        Self::parse_with(input, Options::default())
    }

    pub fn parse_with(input: &str, options: Options) -> Result<Self, Error> {
        let parsed = SemVer::parse_with(input, options)?;
        Ok(Self {
            version: parsed.to_string(),
            parsed,
            raw: input.to_owned(),
            state: IncState::default(),
        })
    }

    pub fn parsed(&self) -> &SemVer {
        &self.parsed
    }

    /// Normalized version without build metadata.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Original input until the first increment, then the full updated version.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    // inc assigns an identifier as a single string, even when it looks
    // numeric or contains dots. Keep parsed() canonical for range APIs.
    fn identifiers(&self) -> impl Iterator<Item = (Cow<'_, str>, bool)> {
        let pre = &self.parsed.prerelease;
        let grouped = self.state.grouped_parts;
        let id = match grouped {
            0 => None,
            1 => Some((Cow::Borrowed(pre[0].as_str()), false)),
            _ => Some((Cow::Owned(pre[..grouped].join(".")), false)),
        };
        let rest = pre.iter().enumerate().skip(grouped).map(|(i, part)| {
            let numeric = self.state.numeric == Some(i)
                || super::semver::number(part, true).is_ok_and(|n| n < crate::MAX_SAFE_INTEGER);
            (Cow::Borrowed(part.as_str()), numeric)
        });
        id.into_iter().chain(rest)
    }

    /// SemVer.comparePre on class instances, including the JS types
    /// retained after an increment. A numeric tie need not advance.
    pub fn compare_pre(&self, other: &Self) -> Ordering {
        let a = self.parsed.prerelease.is_empty();
        let b = other.parsed.prerelease.is_empty();
        if a || b {
            return a.cmp(&b);
        }
        let mut left = self.identifiers();
        let mut right = other.identifiers();
        loop {
            match (left.next(), right.next()) {
                (Some(a), Some(b)) if a == b => {}
                (Some(a), Some(b)) => return crate::compare_identifiers(&a.0, &b.0),
                (a, b) => return a.is_some().cmp(&b.is_some()),
            }
        }
    }

    /// SemVer.compare checks the formatted version before comparePre.
    pub fn compare(&self, other: &Self) -> Ordering {
        if self.version == other.version {
            return Ordering::Equal;
        }
        self.parsed
            .compare_main(&other.parsed)
            .then_with(|| self.compare_pre(other))
    }

    /// SemVer.compare accepts the instance's current version verbatim
    /// even if an increment made it too long for the constructor.
    pub fn compare_str(&self, raw: &str) -> Result<Ordering, Error> {
        if raw == self.version {
            return Ok(Ordering::Equal);
        }
        Ok(self.compare(&Self::parse_with(raw, self.parsed.options)?))
    }

    /// comparePre always constructs the other operand using this
    /// instance's options, even for the same version string.
    pub fn compare_pre_str(&self, raw: &str) -> Result<Ordering, Error> {
        Ok(self.compare_pre(&Self::parse_with(raw, self.parsed.options)?))
    }

    /// Update the parsed and textual forms together, preserving build identifiers.
    pub fn inc(&mut self, release: &str, id: &str, base: Option<bool>) -> Result<(), Error> {
        let mut next = self.parsed.clone();
        // Preserve the class identifier boundary separately from the
        // parsed fields so comparison and formatting stay canonical.
        let mut state = self.state;
        next.inc_inner(release, id, base, self.parsed.options, Some(&mut state))?;
        self.state = if next.prerelease.is_empty() {
            IncState::default()
        } else {
            state
        };
        self.version = next.to_string();
        self.raw.clone_from(&self.version);
        if !next.build.is_empty() {
            self.raw.push('+');
            self.raw.push_str(&next.build.join("."));
        }
        self.parsed = next;
        Ok(())
    }
}

impl<'a> From<&'a RawSemVer> for crate::VersionInput<'a> {
    fn from(value: &'a RawSemVer) -> Self {
        Self::Parsed(value.parsed())
    }
}

impl fmt::Display for RawSemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.version())
    }
}

// npm/node-semver@10745038 test/classes/semver.js "incrementing",
// extended to successive calls around Number.MAX_SAFE_INTEGER.
#[test]
fn repeated_core_increments_follow_javascript_number_precision() {
    for (release, input, expected) in [
        ("major", "9007199254740991.0.0", "9007199254740992.0.0"),
        ("minor", "0.9007199254740991.0", "0.9007199254740992.0"),
        ("patch", "0.0.9007199254740991", "0.0.9007199254740992"),
    ] {
        let mut version = RawSemVer::parse(input).unwrap();
        for _ in 0..3 {
            version.inc(release, "", Some(false)).unwrap();
            assert_eq!(version.version(), expected);
            assert_eq!(version.raw(), expected);
        }
        assert!(RawSemVer::parse(expected).is_err());
    }
}

// npm/node-semver@10745038 classes/semver.js parses large identifiers
// as strings but keeps an incremented number numeric on the same instance.
#[test]
fn successive_prereleases_preserve_the_numeric_identifier_type() {
    let mut version = RawSemVer::parse("1.0.0-rc.9007199254740990").unwrap();
    version.inc("pre", "", Some(false)).unwrap();
    assert_eq!(version.version(), "1.0.0-rc.9007199254740991");
    let mut reparsed = RawSemVer::parse(version.version()).unwrap();
    reparsed.inc("pre", "", Some(false)).unwrap();
    assert_eq!(reparsed.version(), "1.0.0-rc.9007199254740991.0");
    for _ in 0..2 {
        version.inc("pre", "", Some(false)).unwrap();
        assert_eq!(version.version(), "1.0.0-rc.9007199254740992");
    }
    version.inc("pre", "beta", Some(false)).unwrap();
    assert_eq!(version.version(), "1.0.0-beta.0");
}

// npm/node-semver@10745038 classes/semver.js "pre" checks typeof before
// bumping a number. The constructor and inc assign different JS types.
#[test]
fn a_new_numeric_identifier_is_a_string_until_reparsed() {
    let mut v = RawSemVer::parse("1.2.3").unwrap();
    v.inc("prerelease", "12", None).unwrap();
    assert_eq!(v.version(), "1.2.4-12");
    assert!(v.inc("prerelease", "12", None).is_err());
    assert_eq!(v.raw(), "1.2.4-12");
    v.inc("prerelease", "", Some(false)).unwrap();
    assert_eq!(v.version(), "1.2.4-12.0");
    v.inc("preminor", "", Some(false)).unwrap();
    v.inc("pre", "", Some(false)).unwrap();
    assert_eq!(v.version(), "1.3.0-1");
}

// npm/node-semver@10745038 test/classes/semver.js "increment side-effects"
// and test/fixtures/increments.js, applied twice to the same instance.
#[test]
fn repeated_dotted_prereleases_differ_from_reparsed_increments() {
    let mut v = RawSemVer::parse("1.2.3+build.4").unwrap();
    let options = Options::default();
    for _ in 0..2 {
        v.inc("prerelease", "alpha.beta", Some(false)).unwrap();
        assert_eq!(v.raw(), "1.2.4-alpha.beta.0+build.4");
        let parsed = SemVer::parse(v.version()).unwrap();
        assert_eq!(v.parsed(), &parsed);
        let next = crate::inc_input(&v, "prerelease", options, "alpha.beta", Some(false));
        assert_eq!(next.as_deref(), Some("1.2.4-alpha.beta.1"));
    }
    v.inc("prerelease", "rc", Some(false)).unwrap();
    v.inc("prerelease", "rc", Some(false)).unwrap();
    assert_eq!(v.version(), "1.2.4-rc.1");
}

// npm/node-semver@10745038 classes/semver.js comparePre and compare,
// extending test/classes/semver.js "increment side-effects".
#[test]
fn compare_preserves_identifier_boundaries_and_types_after_inc() {
    let mut v = RawSemVer::parse("1.2.3+build.4").unwrap();
    v.inc("prerelease", "alpha.beta", Some(false)).unwrap();
    let same = RawSemVer::parse(v.version()).unwrap();
    assert!(v.compare_pre(&same).is_gt());
    assert!(v.compare(&same).is_eq());

    let next = RawSemVer::parse("1.2.4-alpha.beta.1").unwrap();
    assert!(v.compare(&next).is_gt());
    assert!(next.compare(&v).is_lt());
    assert!(same.compare(&next).is_lt());

    let mut numeric = RawSemVer::parse("1.2.3").unwrap();
    numeric.inc("prerelease", "12", Some(false)).unwrap();
    let later = RawSemVer::parse("1.2.4-12.1").unwrap();
    assert!(numeric.compare_pre(&later).is_eq());
    assert!(numeric.compare(&later).is_eq());
}

// npm/node-semver@10745038 classes/semver.js compare and comparePre
// differ when the current version is passed as a constructor input.
#[test]
fn compare_string_after_inc_uses_receiver_options_and_the_exact_version_shortcut() {
    let options = Options {
        loose: true,
        ..Default::default()
    };
    let mut v = RawSemVer::parse_with("1.2.3", options).unwrap();
    v.inc("prerelease", "alpha.beta", Some(false)).unwrap();
    assert!(v.compare_str("01.2.4-alpha.beta.1").unwrap().is_gt());
    assert!(v.compare_pre_str(v.version()).unwrap().is_gt());
    assert!(v.compare_str(v.version()).unwrap().is_eq());

    let mut long = RawSemVer::parse("1.2.3").unwrap();
    long.inc("pre", &"x".repeat(251), Some(false)).unwrap();
    assert!(long.version().len() > crate::MAX_LENGTH);
    assert!(long.compare_str(long.version()).unwrap().is_eq());
    let pre = long.compare_pre_str(long.version());
    assert_eq!(pre, Err(Error::InvalidVersion));
}

// npm/node-semver@10745038 test/classes/semver.js "increment side-effects"
// and test/functions/cmp.js "equality tests" with the original raw input.
#[test]
fn comparisons_use_the_current_version_and_leave_the_source_intact() {
    let source = " v1.2.3-beta+build.4 ";
    let options = Options::default();
    let mut v = RawSemVer::parse(source).unwrap();
    let parsed = crate::parse(&v).unwrap();
    assert!(std::ptr::eq(parsed.as_ref(), v.parsed()));
    assert!(crate::cmp_input(&v, "===", "1.2.3-beta", options).unwrap());
    assert!(crate::satisfies_input(&v, "^1.2.3-beta", options));
    assert!(!crate::satisfies_input(&v, "^1.2.3", options));
    assert_eq!(crate::diff_input(&v, "1.2.3"), Ok(Some("patch")));
    let patch = crate::inc_input(&v, "patch", options, "", Some(false));
    assert_eq!(patch.as_deref(), Some("1.2.3"));
    assert_eq!(crate::truncate(&v, "minor").as_deref(), Some("1.2.0"));
    assert_eq!(v.raw(), source);
    assert_eq!(v.version(), "1.2.3-beta");

    v.inc("patch", "", Some(false)).unwrap();
    assert_eq!(v.raw(), "1.2.3+build.4");
    assert!(crate::satisfies_input(&v, "^1.2.3", options));
    let order = crate::compare_build_input(&v, "1.2.3+build.3", options).unwrap();
    assert!(order.is_gt());
}
