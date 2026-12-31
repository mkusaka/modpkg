use crate::{
    Error::{self, InvalidVersion},
    Options,
};
use std::{cmp::Ordering, fmt};

use crate::internal::constants::{MAX_LENGTH, MAX_SAFE_INTEGER, whitespace};
#[derive(Debug, Clone)]
pub struct SemVer {
    pub options: Options,
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<String>,
    pub build: Vec<String>,
}
pub(crate) fn number(s: &str, loose: bool) -> Result<u64, Error> {
    if !s.bytes().all(|b| b.is_ascii_digit()) || (!loose && s.len() > 1 && s.starts_with('0')) {
        return Err(InvalidVersion);
    }
    s.parse()
        .ok()
        .filter(|n| *n <= MAX_SAFE_INTEGER)
        .ok_or(InvalidVersion)
}
fn check_identifier(part: &str, pre: bool, loose: bool) -> Result<(), Error> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(InvalidVersion);
    }
    if pre && part.bytes().all(|b| b.is_ascii_digit()) {
        // SemVer.inc validates each component with safeRe. The strict
        // numeric form has one initial digit before \d*.
        if part.len() > MAX_LENGTH + usize::from(!loose)
            || (!loose && part.len() > 1 && part.starts_with('0'))
        {
            return Err(InvalidVersion);
        }
    } else if pre
        && part.len() > crate::MAX_SAFE_BUILD_LENGTH
        && crate::internal::identifiers::identifier_len(part, true) != part.len()
    {
        return Err(InvalidVersion);
    }
    Ok(())
}

fn identifiers(s: &str, pre: bool, loose: bool) -> Result<Vec<String>, Error> {
    s.split('.')
        .map(|part| {
            check_identifier(part, pre, loose)?;
            // Only zero-padded loose identifiers can change spelling.
            // Larger values remain strings, retaining their padding.
            if pre
                && loose
                && part.len() > 1
                && part.starts_with('0')
                && let Ok(n) = number(part, true)
                && n < MAX_SAFE_INTEGER
            {
                return Ok(n.to_string());
            }
            Ok(part.to_owned())
        })
        .collect()
}

pub(super) fn patch_width(tail: &str, loose: bool) -> usize {
    // In a loose wildcard range any digits past the numeric capture
    // are part of a hyphenless prerelease, even before a letter.
    let limit = if loose { MAX_LENGTH } else { usize::MAX };
    let digits = tail.bytes().take(limit);
    let mut width = digits.take_while(u8::is_ascii_digit).count();
    // LOOSEPLAIN allows a prerelease without a separator. A dot after
    // multiple digits makes the final digit its first identifier.
    if loose && width > 1 && tail[width..].starts_with('.') {
        width -= 1;
    }
    width
}

pub(super) fn split_patch(tail: &str, loose: bool) -> Result<(&str, Option<&str>), Error> {
    let (patch, pre) = tail.split_at(patch_width(tail, loose));
    if pre.is_empty() {
        return Ok((patch, None));
    }
    Ok((patch, Some(prerelease_text(pre, loose)?)))
}

fn prerelease_text(pre: &str, loose: bool) -> Result<&str, Error> {
    pre.strip_prefix('-')
        // In loose mode a hyphen alone can be an identifier.
        .filter(|rest| !loose || !rest.is_empty() && !rest.starts_with('.'))
        .or(loose.then_some(pre))
        .ok_or(InvalidVersion)
}

// XRANGEPLAIN validates each identifier before expansion discards it.
// Only the resulting comparators are subject to the full version limit.
pub(super) fn check_range_suffix(pre: &str, loose: bool) -> Result<(), Error> {
    for part in prerelease_text(pre, loose)?.split('.') {
        check_identifier(part, true, loose)?;
    }
    Ok(())
}

impl SemVer {
    /// npm's constructor preserves identity only for equal parser options.
    pub fn from_version(
        value: &Self,
        options: Options,
    ) -> Result<std::borrow::Cow<'_, Self>, Error> {
        if value.options == options {
            Ok(std::borrow::Cow::Borrowed(value))
        } else {
            Self::parse_with(&value.to_string(), options).map(std::borrow::Cow::Owned)
        }
    }
    pub fn parse(s: &str) -> Result<Self, Error> {
        Self::parse_with(s, Options::default())
    }
    pub fn parse_with(s: &str, o: Options) -> Result<Self, Error> {
        if s.len() > MAX_LENGTH
            && (s.len() > 3 * MAX_LENGTH || s.encode_utf16().count() > MAX_LENGTH)
        {
            return Err(InvalidVersion);
        }
        let s = s.trim_matches(whitespace);
        let s = if o.loose {
            s.trim_start_matches(|c| matches!(c, 'v' | '=') || whitespace(c))
        } else {
            s.strip_prefix('v').unwrap_or(s)
        };
        let (s, build) = match s.split_once('+') {
            Some((v, b)) => (v, identifiers(b, false, o.loose)?),
            None => (s, vec![]),
        };
        let mut parts = s.splitn(3, '.');
        let major = number(parts.next().ok_or(InvalidVersion)?, o.loose)?;
        let minor = number(parts.next().ok_or(InvalidVersion)?, o.loose)?;
        let tail = parts.next().ok_or(InvalidVersion)?;
        let (patch, pre) = split_patch(tail, o.loose)?;
        let patch = number(patch, o.loose)?;
        let prerelease = match pre {
            Some(value) => identifiers(value, true, o.loose)?,
            None => vec![],
        };
        Ok(Self {
            options: o,
            major,
            minor,
            patch,
            prerelease,
            build,
        })
    }
    pub fn core(&self) -> [u64; 3] {
        [self.major, self.minor, self.patch]
    }
    /// SemVer.compare accepts its own normalized version even if loose
    /// parsing added a separator and pushed it over the input length limit.
    pub fn compare_str(&self, raw: &str) -> Result<Ordering, Error> {
        match Self::parse_with(raw, self.options) {
            Ok(other) => Ok(self.compare_npm(&other)),
            Err(_) if raw == self.to_string() => Ok(Ordering::Equal),
            Err(error) => Err(error),
        }
    }
    pub fn compare_main_str(&self, raw: &str) -> Result<Ordering, Error> {
        Ok(self.compare_main(&Self::parse_with(raw, self.options)?))
    }
    pub fn compare_pre_str(&self, raw: &str) -> Result<Ordering, Error> {
        Ok(self.compare_pre(&Self::parse_with(raw, self.options)?))
    }
    pub fn compare_build_str(&self, raw: &str) -> Result<Ordering, Error> {
        Ok(self.compare_build(&Self::parse_with(raw, self.options)?))
    }

    pub fn compare_main(&self, other: &Self) -> Ordering {
        self.core().cmp(&other.core())
    }
    pub fn compare_pre(&self, other: &Self) -> Ordering {
        let a = &self.prerelease;
        let b = &other.prerelease;
        a.is_empty()
            .cmp(&b.is_empty())
            .then_with(|| compare_parts(a, b))
    }
    pub(crate) fn compare_npm(&self, other: &Self) -> Ordering {
        self.compare_main(other)
            .then_with(|| self.compare_pre(other))
    }
    /// SemVer.prototype.compareBuild compares only build identifiers.
    /// The top-level compare_build function checks version precedence first.
    pub fn compare_build(&self, other: &Self) -> Ordering {
        compare_parts(&self.build, &other.build)
    }
}
impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some((first, rest)) = self.prerelease.split_first() {
            write!(f, "-{first}")?;
            for part in rest {
                write!(f, ".{part}")?;
            }
        }
        Ok(())
    }
}
// Both npm comparisons stop at the first different spelling even when
// conversion to Number ties. Keep this non-transitive equality out of Ord.
fn compare_parts(a: &[String], b: &[String]) -> Ordering {
    for (l, r) in a.iter().zip(b) {
        if l != r {
            return crate::compare_identifiers(l, r);
        }
    }
    a.len().cmp(&b.len())
}

fn cmp_ids(a: &[String], b: &[String]) -> Ordering {
    for (l, r) in a.iter().zip(b) {
        let ord = crate::compare_identifiers(l, r);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}
impl PartialEq for SemVer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for SemVer {}
impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        let a = &self.prerelease;
        let b = &other.prerelease;
        self.compare_main(other)
            .then_with(|| a.is_empty().cmp(&b.is_empty()))
            .then_with(|| cmp_ids(a, b))
    }
}

// npm/node-semver 10745038 classes/semver.js constructor and format:
// numeric prerelease identifiers convert only below MAX_SAFE_INTEGER.
#[test]
fn formatting_prerelease_parts_preserves_large_numeric_strings() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let large = "1.0.0-09007199254740990.09007199254740991.9007199254740992";
    let normalized = "1.0.0-9007199254740990.09007199254740991.9007199254740992";
    for (raw, expected) in [
        ("1.0.0-0.000.01.1a", "1.0.0-0.0.1.1a"),
        ("1.0.0-000alpha.002+001.foo", "1.0.0-000alpha.2"),
        (large, normalized),
    ] {
        assert!(SemVer::parse(raw).is_err());
        let parsed = SemVer::parse_with(raw, loose).unwrap();
        assert_eq!(parsed.to_string(), expected);
    }
}

// SemVer.inc uses global isNaN on the part following a matching identifier.
// This is Number coercion of a validated prerelease part, distinct from
// deciding which safe integer to increment.
// The JS class distinguishes newly assigned string identifiers from
// numbers, even after an increment exceeds the constructor's numeric limit.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct IncState {
    pub(super) grouped_parts: usize,
    pub(super) numeric: Option<usize>,
}

// A class instance can outlive the constructor's safe-integer limit.
// In binary64, 2^53 + 1 rounds back to 2^53 on the next increment.
fn increment_number(value: u64) -> Result<u64, Error> {
    if value == MAX_SAFE_INTEGER + 1 {
        return Ok(value);
    }
    value.checked_add(1).ok_or(InvalidVersion)
}

fn numeric_base(s: &str) -> bool {
    let radix = match s.as_bytes() {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'o' | b'O', ..] => 8,
        [b'0', b'b' | b'B', ..] => 2,
        _ => {
            let decimal = |b: u8| b.is_ascii_digit() || matches!(b, b'-' | b'e' | b'E');
            return matches!(s, "Infinity" | "-Infinity")
                || (s.bytes().all(decimal) && s.parse::<f64>().is_ok());
        }
    };
    s.len() > 2 && s[2..].chars().all(|c| c.is_digit(radix))
}

impl SemVer {
    pub fn inc(
        &mut self,
        release: &str,
        id: &str,
        base: Option<bool>,
        options: Options,
    ) -> Result<(), Error> {
        self.inc_inner(release, id, base, options, None)
    }

    pub(super) fn inc_inner(
        &mut self,
        release: &str,
        id: &str,
        base: Option<bool>,
        options: Options,
        class_state: Option<&mut IncState>,
    ) -> Result<(), Error> {
        if release.starts_with("pre") {
            if id.is_empty() && base.is_none() {
                return Err(InvalidVersion);
            }
            if !id.is_empty() {
                for part in id.split('.') {
                    check_identifier(part, true, options.loose)?;
                }
            }
        }
        match release {
            "premajor" | "preminor" | "prepatch" => {
                self.prerelease.clear();
                self.inc(&release[3..], id, base, options)?;
                self.inc_inner("pre", id, base, options, class_state)?;
            }
            "prerelease" => {
                if self.prerelease.is_empty() {
                    self.inc("patch", id, base, options)?;
                }
                self.inc_inner("pre", id, base, options, class_state)?;
            }
            "release" if !self.prerelease.is_empty() => self.prerelease.clear(),
            "major" | "minor" | "patch" => {
                if release == "major" {
                    if self.minor != 0 || self.patch != 0 || self.prerelease.is_empty() {
                        self.major = increment_number(self.major)?;
                    }
                    self.minor = 0;
                    self.patch = 0;
                } else if release == "minor" {
                    if self.patch != 0 || self.prerelease.is_empty() {
                        self.minor = increment_number(self.minor)?;
                    }
                    self.patch = 0;
                } else if self.prerelease.is_empty() {
                    self.patch = increment_number(self.patch)?;
                }
                self.prerelease.clear();
            }
            "pre" => {
                let start = if base == Some(true) { "1" } else { "0" };
                let pre = &mut self.prerelease;
                // An identifier just assigned by SemVer.inc is one string,
                // even if numeric or dotted. Only bump subsequent numbers.
                let mut state = if pre.is_empty() {
                    IncState::default()
                } else {
                    class_state.as_deref().copied().unwrap_or_default()
                };
                let skip = state.grouped_parts;
                let mut suffix = pre.iter_mut().enumerate().skip(skip).rev();
                if let Some((index, item, value)) = suffix.find_map(|(i, s)| {
                    let value = if state.numeric == Some(i) {
                        s.parse::<u64>().ok()?
                    } else {
                        number(s, true).ok().filter(|n| *n < MAX_SAFE_INTEGER)?
                    };
                    Some((i, s, value))
                }) {
                    *item = increment_number(value)?.to_string();
                    state.numeric = Some(index);
                } else {
                    // The no-number form rejects the exact existing
                    // identifier. Compare each spelling without joining.
                    let parts = pre.iter().flat_map(|part| part.split('.'));
                    if base.is_none() && parts.eq(id.split('.')) {
                        return Err(InvalidVersion);
                    }
                    pre.push(start.into());
                }
                if !id.is_empty() {
                    // Compare borrowed components numerically. A matching
                    // sequence keeps its spelling and needs no new strings.
                    let parts = id.split('.');
                    let count = parts.clone().count();
                    let matches = pre.get(..count).is_some_and(|prefix| {
                        prefix
                            .iter()
                            .zip(parts.clone())
                            .all(|(a, b)| crate::compare_identifiers(a, b).is_eq())
                    });
                    let numeric = pre.get(count).is_some_and(|s| numeric_base(s));
                    if skip > 1 || !matches || !numeric {
                        state.grouped_parts = count;
                        state.numeric = None;
                        *pre = parts.map(String::from).collect();
                        if base.is_some() {
                            pre.push(start.into());
                        }
                    }
                }
                if let Some(saved) = class_state {
                    *saved = state;
                }
            }
            _ => return Err(InvalidVersion),
        }
        Ok(())
    }
}

// npm/node-semver 10745038 test/functions/inc.js "increment versions test"
// and classes/semver.js isPrereleaseIdentifier, including a loose numeric part.
#[test]
fn dotted_identifiers_keep_matching_spelling_and_reset_different_sequences() {
    let options = Options {
        loose: true,
        ..Default::default()
    };
    for (raw, expected) in [
        ("1.2.3-dev.1.4", "1.2.3-dev.1.5"),
        ("1.2.3-dev.1.foo", "1.2.3-dev.01.0"),
        ("1.2.3-dev.1.2.foo", "1.2.3-dev.1.3.foo"),
        ("1.2.3-dev.1.9007199254740991", "1.2.3-dev.01.0"),
    ] {
        let next = crate::inc_with(raw, "prerelease", options, "dev.01", Some(false));
        assert_eq!(next.as_deref(), Some(expected));
    }
}

// npm/node-semver 10745038 classes/semver.js case 'pre':
// identifierBase false tests the exact joined identifier for equality.
#[test]
fn numberless_increment_rejects_only_the_full_existing_identifier() {
    let raw = "1.0.0-alpha.beta";
    let bump = |id| crate::inc_with(raw, "prerelease", Options::default(), id, None);
    assert_eq!(bump("alpha.beta"), None);
    assert_eq!(bump("alpha").as_deref(), Some("1.0.0-alpha"));
    assert_eq!(bump("alpha.x").as_deref(), Some("1.0.0-alpha.x"));
    assert_eq!(bump("alpha.beta.x").as_deref(), Some("1.0.0-alpha.beta.x"));
}

// npm/node-semver@10745038 test/functions/inc.js "increment versions test",
// extended to safeRe's numeric and nonnumeric prerelease token limits.
#[test]
fn increments_bound_individual_prerelease_parts() {
    use crate::inc_with;

    let letters = "a".repeat(251);
    let digits = "1".repeat(256);
    for loose in [false, true] {
        let options = Options {
            loose,
            ..Options::default()
        };
        let accepts = |id: &str| inc_with("1.2.3", "prepatch", options, id, Some(false)).is_some();
        assert!(accepts(&letters));
        assert!(accepts(&digits));
        assert!(accepts(&format!("{letters}.{letters}")));
        assert!(accepts(&format!("{digits}{letters}")));
        assert_eq!(accepts(&format!("{digits}1")), !loose);
        assert!(!accepts(&format!("{digits}11")));
        assert!(!accepts(&format!("{letters}b")));
        assert!(!accepts(&format!("{digits}{letters}b")));
    }
}

// npm/node-semver@10745038 internal/re.js PRERELEASELOOSE and
// test/classes/semver.js "comparisons", extended to optional separators.
#[test]
fn loose_prerelease_can_start_with_a_digit_or_a_lone_hyphen() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    for (raw, expected) in [
        ("1.2.3-", "1.2.3--"),
        ("1.2.3-.1", "1.2.3--.1"),
        ("1.2.3-.rc.02", "1.2.3--.rc.2"),
        ("1.2.34.5", "1.2.3-4.5"),
        ("1.2.345.beta.1+build", "1.2.34-5.beta.1"),
    ] {
        assert!(SemVer::parse(raw).is_err());
        let parsed = SemVer::parse_with(raw, loose).unwrap();
        assert_eq!(parsed.to_string(), expected);
        assert_eq!(parsed, SemVer::parse(expected).unwrap());
        assert!(crate::satisfies_with(expected, raw, loose));
    }
    for raw in ["1.2.3.4", "1.2.34..5", "1.2.3-."] {
        assert!(SemVer::parse_with(raw, loose).is_err());
    }
}
