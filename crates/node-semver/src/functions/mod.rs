use crate::{Error, Options, Range, RangeInput, SemVer};
mod parse;
pub use parse::{VersionInput, parse, parse_with, valid_with};
pub fn valid(s: &str) -> Option<String> {
    valid_with(s, Options::default())
}
pub fn compare(a: &str, b: &str) -> Result<std::cmp::Ordering, Error> {
    compare_with(a, b, Options::default())
}
pub fn compare_with(a: &str, b: &str, options: Options) -> Result<std::cmp::Ordering, Error> {
    compare_input(a, b, options)
}
pub fn compare_input<'a>(
    a: impl Into<VersionInput<'a>>,
    b: impl Into<VersionInput<'a>>,
    options: Options,
) -> Result<std::cmp::Ordering, Error> {
    let left = a.into().construct(options)?;
    let right = b.into().construct(options)?;
    Ok(left.compare_npm(&right))
}
pub fn satisfies(s: &str, r: &str) -> bool {
    satisfies_with(s, r, Options::default())
}
pub fn satisfies_with(s: &str, r: &str, o: Options) -> bool {
    satisfies_input(s, r, o)
}

/// Range.test reuses parsed versions. A range constructed with different
/// options must be reparsed from its original expression.
pub fn satisfies_input<'a>(
    version: impl Into<VersionInput<'a>>,
    range: impl Into<RangeInput<'a>>,
    options: Options,
) -> bool {
    try_satisfies_input(version, range, options).unwrap_or(false)
}

/// Like functions/satisfies.js, catch invalid range construction but
/// preserve an error raised by Comparator.test on a parsed version.
pub fn try_satisfies_input<'a>(
    version: impl Into<VersionInput<'a>>,
    range: impl Into<RangeInput<'a>>,
    options: Options,
) -> Result<bool, Error> {
    let (version, range) = (version.into(), range.into());
    if let (VersionInput::Text(raw), RangeInput::Raw(spec)) = (version, range)
        && !Range::recheck_bounds(spec, options)
    {
        let Some(version) = parse_with(raw, options) else {
            return Ok(false);
        };
        return Ok(Range::test_spec(spec, &version, options));
    }
    let Ok(range) = Range::from_input(range, options) else {
        return Ok(false);
    };
    let Some(version) = parse_with(version, range.test_options()) else {
        return Ok(false);
    };
    range.try_test(&version)
}

mod diff;
mod inc;
mod truncate;
pub use diff::{diff, diff_input};
pub use inc::{inc, inc_input, inc_with};
pub use truncate::{truncate, truncate_with};
mod coerce;
pub use coerce::{CoerceInput, coerce, coerce_input, coerce_with};
mod cmp;
pub use cmp::*;
pub fn clean(s: &str) -> Option<String> {
    clean_with(s, Options::default())
}
pub fn clean_with(s: &str, options: Options) -> Option<String> {
    let raw = s
        .trim_matches(crate::internal::constants::whitespace)
        .trim_start_matches(['=', 'v']);
    valid_with(raw, options)
}
pub fn major(s: &str) -> Result<u64, Error> {
    major_with(s, Options::default())
}
pub fn major_with(s: &str, o: Options) -> Result<u64, Error> {
    major_input(s, o)
}
pub fn major_input<'a>(s: impl Into<VersionInput<'a>>, o: Options) -> Result<u64, Error> {
    Ok(s.into().construct(o)?.major)
}
pub fn minor(s: &str) -> Result<u64, Error> {
    minor_with(s, Options::default())
}
pub fn minor_with(s: &str, o: Options) -> Result<u64, Error> {
    minor_input(s, o)
}
pub fn minor_input<'a>(s: impl Into<VersionInput<'a>>, o: Options) -> Result<u64, Error> {
    Ok(s.into().construct(o)?.minor)
}
pub fn patch(s: &str) -> Result<u64, Error> {
    patch_with(s, Options::default())
}
pub fn patch_with(s: &str, o: Options) -> Result<u64, Error> {
    patch_input(s, o)
}
pub fn patch_input<'a>(s: impl Into<VersionInput<'a>>, o: Options) -> Result<u64, Error> {
    Ok(s.into().construct(o)?.patch)
}
pub fn prerelease(s: &str) -> Option<Vec<String>> {
    prerelease_with(s, Options::default())
}
pub fn prerelease_with(s: &str, o: Options) -> Option<Vec<String>> {
    prerelease_input(s, o)
}

/// Unlike the component accessors, functions/prerelease.js calls parse()
/// and keeps a previously parsed object regardless of the supplied options.
pub fn prerelease_input<'a>(s: impl Into<VersionInput<'a>>, o: Options) -> Option<Vec<String>> {
    let pre = match s.into() {
        VersionInput::Text(raw) => SemVer::parse_with(raw, o).ok()?.prerelease,
        VersionInput::Parsed(v) => v.prerelease.clone(),
    };
    (!pre.is_empty()).then_some(pre)
}

// npm/node-semver@10745038 test/functions/{major,minor,patch,prerelease}.js,
// extended to pass SemVer objects across loose and strict modes.
#[test]
fn parsed_components_reconstruct_but_prerelease_reuses_the_object() {
    let strict = Options::default();
    let loose = Options {
        loose: true,
        ..strict
    };
    let version = SemVer::parse_with("v=34.21.13-beta.2", loose).unwrap();
    assert_eq!(major_input(&version, strict), Ok(34));
    assert_eq!(minor_input(&version, strict), Ok(21));
    assert_eq!(patch_input(&version, strict), Ok(13));
    assert_eq!(prerelease_input(&version, strict).unwrap(), ["beta", "2"]);

    let version = SemVer::parse_with("1.2.3-09007199254740993", loose).unwrap();
    assert_eq!(major_input(&version, loose), Ok(1));
    assert!(major_input(&version, strict).is_err());
    assert!(minor_input(&version, strict).is_err());
    assert!(patch_input(&version, strict).is_err());
    let pre = prerelease_input(&version, strict).unwrap();
    assert_eq!(pre, ["09007199254740993"]);
}

// npm/node-semver@10745038 test/functions/satisfies.js, range tests and
// negative range tests, extended to parsed operands and changed options.
#[test]
fn satisfies_preserves_parsed_versions_and_rebuilds_ranges() {
    let options = Options::default();
    for (spec, raw, expected) in [
        ("1.0.0 - 2.0.0", "1.2.3", true),
        ("1.0.0 - 2.0.0", "2.2.3", false),
        ("^1.2.3+build", "1.3.0", true),
        ("^1.2.3+build", "2.0.0", false),
        ("=0.7.x", "0.7.0-asdf", false),
        ("1.2.3-pre+asdf - 2.4.3-pre+asdf", "2.4.3-alpha", true),
    ] {
        let v = SemVer::parse(raw).unwrap();
        let r = Range::parse(spec).unwrap();
        assert_eq!(satisfies_input(&v, &r, options), expected);
        assert_eq!(satisfies_input(raw, &r, options), expected);
        assert_eq!(satisfies_input(&v, spec, options), expected);
    }

    let loose = Options {
        loose: true,
        ..options
    };
    let v = SemVer::parse_with("01.02.03", loose).unwrap();
    let r = Range::parse_with("01.2", loose).unwrap();
    assert!(satisfies_input(&v, &r, loose));
    assert!(!satisfies_input(&v, &r, options));
    assert!(satisfies_input(&v, "1.2", options));
    assert!(!satisfies_input(&v, "blerg", options));
    assert!(!satisfies_input("bad", &r, loose));
}

// npm/node-semver 10745038 functions/satisfies.js catches only the
// Range constructor. A wildcard bypasses cmp, even for a loose SemVer.
#[test]
fn checked_satisfaction_keeps_comparison_errors_separate_from_parse_misses() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let v = SemVer::parse_with("1.2.3-09007199254740991", loose).unwrap();
    let strict = Options::default();
    let spec = ">=1.2.3-0";
    let range = Range::parse(spec).unwrap();
    let error = Err(Error::InvalidVersion);
    assert_eq!(try_satisfies_input(&v, spec, strict), error);
    assert_eq!(try_satisfies_input(&v, &range, strict), error);
    assert!(!satisfies_input(&v, &range, strict));
    assert_eq!(try_satisfies_input(&v, spec, loose), Ok(true));
    assert_eq!(try_satisfies_input(&v, "invalid", strict), Ok(false));
    assert_eq!(try_satisfies_input("invalid", &range, strict), Ok(false));
    assert_eq!(try_satisfies_input(&v, "*", strict), Ok(false));
    let pre = Options {
        include_prerelease: true,
        ..strict
    };
    assert_eq!(try_satisfies_input(&v, "*", pre), Ok(true));
}

// npm/node-semver 10745038 test/functions/clean.js, "clean tests".
#[test]
fn clean_applies_options_after_removing_the_prefix() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let raw = "  =v01.02.03rc2+build  ";
    assert_eq!(clean(raw), None);
    assert_eq!(clean_with(raw, loose).as_deref(), Some("1.2.3-rc2"));
    assert_eq!(clean_with("=v1.2.x", loose), None);
    assert_eq!(clean("  =v1.2.3   ").as_deref(), Some("1.2.3"));
}
