//! npm/node-semver test/classes/semver.js, valid versions and incrementing.
use modpkg_node_semver::{Options, RawSemVer};

#[test]
fn valid_versions() {
    for (input, core, prerelease, build) in include!("fixtures/valid-versions.in") {
        let version = RawSemVer::parse(input).unwrap();
        let parsed = version.parsed();
        assert_eq!(parsed.core(), core);
        assert_eq!(parsed.prerelease.join("."), prerelease);
        assert_eq!(parsed.build.join("."), build);
        assert_eq!(version.raw(), input);
    }
}

#[test]
fn incrementing() {
    for (input, kind, expected, loose, id, base) in include!("fixtures/increments.in") {
        // Two rows pass a string as the fourth argument. Unlike functions/inc,
        // the class treats it as a truthy loose flag, not a shifted identifier.
        let (loose, id, base) = match (input, kind, id) {
            ("1.0.0-1", "major", "dev") | ("1.0.0-rc.1+build.4", "prerelease", "rc") => {
                (true, "", Some(false))
            }
            _ => (loose, id, base),
        };
        let opts = Options {
            loose,
            ..Options::default()
        };
        let result = RawSemVer::parse_with(input, opts).and_then(|mut version| {
            assert_eq!(version.raw(), input);
            version.inc(kind, id, base)?;
            Ok(version)
        });
        let Some(expected) = expected else {
            assert!(result.is_err(), "{input} {kind} {id}");
            continue;
        };
        let version = result.unwrap();
        assert_eq!(version.version(), expected, "{input} {kind} {id}");
        let raw = match input.split_once('+') {
            Some((_, build)) => format!("{expected}+{build}"),
            None => expected.to_owned(),
        };
        assert_eq!(version.raw(), raw);
    }
}

#[test]
fn raw_changes_only_on_success() {
    let input = "  v1.2.3-beta.1+build.004  ";
    let mut version = RawSemVer::parse(input).unwrap();
    assert_eq!(version.raw(), input);
    assert_eq!(version.to_string(), "1.2.3-beta.1");
    assert!(version.inc("unknown", "", Some(false)).is_err());
    assert_eq!(version.raw(), input);
    version.inc("prerelease", "beta", Some(false)).unwrap();
    assert_eq!(version.raw(), "1.2.3-beta.2+build.004");
    version.inc("release", "", Some(false)).unwrap();
    assert_eq!(version.raw(), "1.2.3+build.004");
    assert_eq!(version.version(), "1.2.3");
    assert_eq!(version.parsed().build, ["build", "004"]);
}
