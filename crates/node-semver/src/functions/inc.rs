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
    let mut v = SemVer::parse_with(version, options).ok()?;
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
