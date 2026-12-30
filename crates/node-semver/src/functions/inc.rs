use super::VersionInput;
use crate::{Options, SemVer};

pub fn inc(version: &str, release: &str) -> Option<String> {
    inc_with(version, release, Options::default(), "", Some(false))
}

/// `base` distinguishes an omitted suffix (None) from numbering starting at zero or one.
pub fn inc_with(
    version: &str,
    release: &str,
    options: Options,
    id: &str,
    base: Option<bool>,
) -> Option<String> {
    inc_input(version, release, options, id, base)
}

/// As in node-semver, reparse the normalized version without changing the caller's object.
pub fn inc_input<'a>(
    version: impl Into<VersionInput<'a>>,
    release: &str,
    options: Options,
    id: &str,
    base: Option<bool>,
) -> Option<String> {
    let mut v = match version.into() {
        VersionInput::Text(raw) => SemVer::parse_with(raw, options),
        VersionInput::Parsed(v) => SemVer::parse_with(&v.to_string(), options),
    }
    .ok()?;
    v.inc(release, id, base, options).ok()?;
    Some(v.to_string())
}

// npm/node-semver 10745038 test/functions/inc.js and test/fixtures/increments.js.
// Extend the dotted identifier case to numeric equivalence in loose mode.
#[test]
fn numeric_prerelease_prefix_matches_by_value() {
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let dotted = "3.0.0-alpha.beta.5.4";
    let next = "3.0.0-alpha.beta.5.5";
    for (version, id, expected) in [
        (dotted, "alpha.beta.5", next),
        (dotted, "alpha.beta.05", next),
        ("1.0.0-rc.1.2", "rc.01", "1.0.0-rc.1.3"),
        ("1.0.0-rc.1.2", "rc.02", "1.0.0-rc.02.0"),
        ("1.0.0-rc.1", "rc.01", "1.0.0-rc.01.0"),
        ("1.0.0-1.2", "01", "1.0.0-1.3"),
    ] {
        let result = inc_with(version, "prerelease", loose, id, Some(false));
        assert_eq!(result.as_deref(), Some(expected));
        let mut parsed = SemVer::parse_with(version, loose).unwrap();
        parsed.inc("prerelease", id, Some(false), loose).unwrap();
        assert_eq!(parsed.to_string(), expected);
    }
    let strict = Options::default();
    assert!(inc_with("1.0.0-rc.1.2", "prerelease", strict, "rc.01", Some(false)).is_none());
}

// Extend npm/node-semver 10745038 test/fixtures/increments.js:34-36.
#[test]
fn dotted_prerelease_base_uses_javascript_number_coercion() {
    let bump = |part: &str| {
        inc_with(
            &format!("3.0.0-alpha.beta.{part}"),
            "prerelease",
            Options::default(),
            "alpha.beta",
            Some(false),
        )
        .unwrap()
    };
    assert_eq!(bump("5.4"), "3.0.0-alpha.beta.5.5");
    for part in [
        "40404040404040404040404",
        "-1",
        "1E-20",
        "0x1f",
        "0b11",
        "0o17",
        "Infinity",
        "-Infinity",
    ] {
        assert_eq!(bump(part), format!("3.0.0-alpha.beta.{part}.0"));
    }
    for part in ["gamma", "1e", "0x", "0b2", "-0x1", "inf", "-infinity"] {
        assert_eq!(bump(part), "3.0.0-alpha.beta.0", "{part}");
    }
}

// npm/node-semver 10745038 test/functions/inc.js, "increment versions test".
#[test]
fn increment_does_not_mutate_parsed_input_or_keep_its_build() {
    let parsed = SemVer::parse("1.0.0-rc.1+build.4").unwrap();
    let next = inc_input(&parsed, "prerelease", Options::default(), "rc", None);
    assert_eq!(next.as_deref(), Some("1.0.0-rc.2"));
    assert_eq!(parsed.to_string(), "1.0.0-rc.1");
    assert_eq!(parsed.build, ["build", "4"]);
}
