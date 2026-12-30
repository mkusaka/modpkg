use super::VersionInput;
use crate::{Options, SemVer};

pub fn truncate<'a>(s: impl Into<VersionInput<'a>>, release: &str) -> Option<String> {
    truncate_with(s, release, Options::default())
}

pub fn truncate_with<'a>(
    s: impl Into<VersionInput<'a>>,
    release: &str,
    options: Options,
) -> Option<String> {
    // npm checks the release before cloning a parsed version. Reparse
    // the normalized text without the original build metadata.
    if !crate::RELEASE_TYPES.contains(&release) {
        return None;
    }
    let mut v = SemVer::parse_with(&s.into().strict_text(), options).ok()?;
    if release.starts_with("pre") {
        return Some(v.to_string());
    }
    v.prerelease.clear();
    if release == "major" {
        v.minor = 0;
    }
    if release != "patch" {
        v.patch = 0;
    }
    Some(v.to_string())
}

// npm/node-semver 10745038 test/fixtures/truncations.js invalid inputs.
// functions/truncate.js rejects unknown releases before reading version.
#[test]
fn invalid_release_skips_input_conversion() {
    struct Unread;
    impl From<Unread> for VersionInput<'static> {
        fn from(_: Unread) -> Self {
            panic!("invalid release must not read the version")
        }
    }
    assert_eq!(truncate(Unread, "fake"), None);
    assert_eq!(truncate("fake", "major"), None);
}

// npm/node-semver 10745038 test/functions/truncate.js, "truncate fixture
// versions test" and "truncate pre* only removes build info", with loose input.
#[test]
fn truncate_respects_loose_parsing_without_mutating_input() {
    let raw = "04.05.06rc2+dadb0d";
    let loose = Options {
        loose: true,
        ..Options::default()
    };
    let parsed = SemVer::parse_with(raw, loose).unwrap();
    for (release, expected) in [
        ("major", "4.0.0"),
        ("minor", "4.5.0"),
        ("patch", "4.5.6"),
        ("premajor", "4.5.6-rc2"),
        ("preminor", "4.5.6-rc2"),
        ("prepatch", "4.5.6-rc2"),
        ("prerelease", "4.5.6-rc2"),
    ] {
        assert_eq!(truncate(raw, release), None);
        let result = truncate_with(raw, release, loose);
        assert_eq!(result.as_deref(), Some(expected));
        assert_eq!(truncate(&parsed, release), result);
    }
    assert_eq!(parsed.to_string(), "4.5.6-rc2");
    assert_eq!(parsed.build, ["dadb0d"]);
}
