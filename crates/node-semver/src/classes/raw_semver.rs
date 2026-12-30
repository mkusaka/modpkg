//! Optional source-preserving representation of npm's SemVer class.
use crate::{Error, Options, SemVer};
use std::fmt;

/// Keep the exact constructor input alongside the normalized version.
/// Range parsing can continue to use the smaller [`SemVer`] directly.
#[derive(Clone, Debug)]
pub struct RawSemVer {
    parsed: SemVer,
    version: String,
    raw: String,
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

    /// Update the parsed and textual forms together, preserving build identifiers.
    pub fn inc(&mut self, release: &str, id: &str, base: Option<bool>) -> Result<(), Error> {
        let mut next = self.parsed.clone();
        next.inc(release, id, base, self.parsed.options)?;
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
