//! Port of test/internal/trim-comparator-whitespace.js. Expected strings
//! were evaluated by the pinned upstream safeRe COMPARATORTRIM expression.
use modpkg_node_semver::trim_comparator_whitespace as trim;

#[test]
fn ranges() {
    for (input, want) in include!("fixtures/trim-ranges.in") {
        assert_eq!(trim(input), want, "{input}")
    }
}
#[test]
fn boundaries() {
    for (input, want) in include!("fixtures/trim-boundary.in") {
        assert_eq!(trim(input), want, "{input}")
    }
}
#[test]
fn fragments() {
    for (input, want) in include!("fixtures/trim-fragments.in") {
        assert_eq!(trim(input), want, "{input}")
    }
}
#[test]
fn operators() {
    for (input, want) in [
        (" > 1", " >1"),
        (">= vvv1", ">=vvv1"),
        (">= v = 1", ">=v = 1"),
        ("v = 1", "v = 1"),
        ("= = 1", "== 1"),
        ("> = 1", ">= 1"),
        ("> invalid", "> invalid"),
    ] {
        assert_eq!(trim(input), want)
    }
}
#[test]
fn whitespace_matrix() {
    let long = format!("1.2.3-{}a", "9".repeat(249));
    let mut count = 0;
    for ws in "\t\n\u{b}\u{c}\r \u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}".chars(){
        for (prefix,expected,leading) in include!("fixtures/trim-prefixes.in"){
            for version in ["0","1","1.2","1.2.3","x","X","*","0.0.0-928490632884417731e7af463c92b034d6a78268fc993bcb88a57944",&long]{
                let ws=ws.to_string();
                let raw=format!("{prefix}{version}").replace(' ',&ws);
                let expected=format!("{expected}{version}").replace(' ',&ws);
                let leading=format!("{leading}{version}").replace(' ',&ws);
                assert_eq!(trim(&raw),expected);
                assert_eq!(trim(&format!("{ws}{raw}")),leading);
                assert_eq!(trim(&format!("1.2.3{ws}{raw}")),format!("1.2.3{leading}"));
                assert_eq!(trim(&format!("{raw}{ws}<{ws}2.0.0")),format!("{expected}{ws}<2.0.0"));
                count+=4;
            }
        }
    }
    assert_eq!(count, 100800);
}
#[test]
fn long_prefix() {
    let prefix = "v= ".repeat(100000);
    for op in ["", "<", ">"] {
        let input = format!("{op} {prefix}invalid");
        assert_eq!(trim(&input), input);
    }
    assert_eq!(trim(&format!("> {prefix}1")), format!(">{prefix}1"));
    assert_eq!(trim(&format!("{prefix}< 1.2.3")), format!("{prefix}<1.2.3"));
}

#[test]
fn comparator_range_options() {
    use modpkg_node_semver::{Options, Range, satisfies_with};
    assert_eq!(trim("> 1.2.3"), ">1.2.3");
    let raw = ">= 1.2.3 < 2.0.0";
    for loose in [false, true] {
        for include_prerelease in [false, true] {
            let opts = Options {
                loose,
                include_prerelease,
            };
            let range = Range::parse_with(raw, opts).unwrap();
            assert_eq!(range.format(), ">=1.2.3 <2.0.0");
            assert!(satisfies_with("1.5.0", raw, opts));
            let matches = satisfies_with("1.5.0-beta.1", raw, opts);
            assert_eq!(matches, include_prerelease);
        }
    }
}
