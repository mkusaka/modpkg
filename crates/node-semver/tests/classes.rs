//! Translation of npm/node-semver test/classes/{semver,comparator,range}.js.
use modpkg_node_semver::*;
use std::cmp::Ordering::*;
fn loose() -> Options {
    Options {
        loose: true,
        ..Default::default()
    }
}
#[test]
fn parse_modes() {
    let mut groups: [Vec<&str>; 4] = Default::default();
    for (raw, _, m) in include!("fixtures/range-parse.in") {
        groups[m].push(raw);
    }
    assert_eq!(groups[0].len(), 348);
    assert_eq!(
        groups[0]
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        335
    );
    for group in &groups[1..] {
        assert_eq!(group, &groups[0]);
    }
}
#[test]
fn ranges() {
    for (input, expected) in [
        (">01.02.03", ">1.2.3"),
        (">=01.02.03", ">=1.2.3"),
        ("~1.02.03beta", ">=1.2.3-beta <1.3.0-0"),
    ] {
        assert!(Range::parse(input).is_err());
        assert_eq!(
            Range::parse_with(input, loose()).unwrap().to_string(),
            expected
        );
    }
    assert!(Range::parse_with("sadf||asdf", loose()).is_err());
    assert_eq!(Range::parse(">= v1.2.3").unwrap().to_string(), ">=1.2.3");
}
#[test]
fn comparator() {
    let parse = |s| Comparator::parse_with(s, Options::default()).unwrap();
    let c = parse(">=1.2.3");
    assert!(c.test(&SemVer::parse("1.2.4").unwrap()));
    assert_eq!(parse(">= v1.2.3").to_string(), ">=1.2.3");
    assert!(parse("").test(&SemVer::parse("1.2.3").unwrap()));
    assert!(Comparator::parse_with("foo bar baz", Options::default()).is_err());
    assert_eq!(parse("=1.2.3"), parse("1.2.3"));
}
#[test]
fn compare_main_vs_pre() {
    let parse = |s| SemVer::parse(s).unwrap();
    let s = parse("1.2.3");
    for (target, expected) in [
        ("2.3.4", Less),
        ("1.2.4", Less),
        ("0.1.2", Greater),
        ("1.2.2", Greater),
        ("1.2.3-pre", Equal),
    ] {
        assert_eq!(s.compare_main(&parse(target)), expected);
    }
    let p = parse("1.2.3-alpha.0.pr.1");
    for (target, expected) in [
        ("9.9.9-alpha.0.pr.1", Equal),
        ("1.2.3", Less),
        ("1.2.3-alpha.0.pr.2", Less),
        ("1.2.3-alpha.0.2", Greater),
    ] {
        assert_eq!(p.compare_pre(&parse(target)), expected);
    }
}
#[test]
fn version_and_increment() {
    assert_eq!(SemVer::parse("v1.2.3").unwrap().to_string(), "1.2.3");
    assert_eq!(
        SemVer::parse("1.2.3-beta.90071992547409910")
            .unwrap()
            .prerelease,
        ["beta", "90071992547409910"]
    );
    let mut v = SemVer::parse("1.0.0").unwrap();
    assert!(
        v.inc("prerelease", "hot/mess", Some(false), Options::default())
            .is_err()
    );
    assert_eq!(v.to_string(), "1.0.0");
}

#[test]
fn cached_comparators_are_shared_and_option_scoped() {
    use std::sync::Arc;
    let first = Range::parse("1.0.0").unwrap();
    let second = Range::parse("1.0.0").unwrap();
    assert!(Arc::ptr_eq(&first.set[0], &second.set[0]));
    let other = Range::parse_with("1.0.0", loose()).unwrap();
    assert!(!Arc::ptr_eq(&first.set[0], &other.set[0]));
    let union = Range::parse("1.0.0 || ^2").unwrap();
    assert!(Arc::ptr_eq(&first.set[0], &union.set[0]));
}

#[test]
fn invalid_increments_leave_version_intact() {
    for (raw, id, base) in [
        ("1.2.3", "", None),
        ("1.2.3-dev", "dev", None),
        ("1.2.3", "invalid/preid", Some(false)),
    ] {
        let mut version = SemVer::parse(raw).unwrap();
        assert!(
            version
                .inc("prerelease", id, base, Options::default())
                .is_err()
        );
        assert_eq!(version.to_string(), raw);
    }
}

#[test]
fn class_build_order() {
    let version = |s| SemVer::parse(s).unwrap();
    let no_build = version("1.0.0");
    let build0 = version("1.0.0+0");
    let build1 = version("1.0.0+1");
    let build10 = version("1.0.0+1.0");
    assert_eq!(no_build.compare_build(&build0), Less);
    assert_eq!(build0.compare_build(&build0), Equal);
    assert_eq!(build0.compare_build(&no_build), Greater);
    assert_eq!(build0.compare_build(&version("1.0.0+0.0")), Less);
    assert_eq!(build0.compare_build(&build1), Less);
    assert_eq!(build1.compare_build(&build0), Greater);
    assert_eq!(build10.compare_build(&build1), Greater);
}
