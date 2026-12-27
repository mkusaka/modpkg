//! Projections of npm/node-semver 10745038 (ISC), checked with valid, parse,
//! validRange and new Comparator(input, loose).value in both modes.
use modpkg_node_semver::{Comparator, Options, parse_with, valid_range_with, valid_with};

#[test]
fn javascript_whitespace_in_versions_ranges_and_comparators() {
    // ECMAScript WhiteSpace and LineTerminator, plus NEXT LINE as a control.
    let codes = (9..=13)
        .chain([32, 160, 5760])
        .chain(8192..=8202)
        .chain([8232, 8233, 8239, 8287, 12288, 65279, 133]);
    for code in codes {
        let space = char::from_u32(code).unwrap();
        let js_space = code != 133;
        for loose in [false, true] {
            let options = Options {
                loose,
                ..Options::default()
            };
            for count in [1, 257] {
                let gap = space.to_string().repeat(count);
                for prefix in ["v", "=", ""] {
                    let plain = prefix.is_empty();
                    let input = if plain {
                        format!("{gap}1.2.3{gap}")
                    } else {
                        format!("{prefix}{gap}1.2.3")
                    };
                    let case = format!("U+{code:04X} x{count}, prefix={prefix:?}, loose={loose}");
                    // SemVer limits the raw input. Comparator and Range first
                    // normalize whitespace and treat = as an operator.
                    let accepted = loose || plain;
                    let version = (js_space && count == 1 && accepted).then_some("1.2.3");
                    let selector = (js_space && (accepted || prefix == "=")).then_some("1.2.3");
                    let valid = valid_with(input.as_str(), options);
                    let parsed = parse_with(input.as_str(), options).map(|v| v.to_string());
                    let range = valid_range_with(&input, options);
                    let comparator = Comparator::parse_with(&input, options)
                        .ok()
                        .map(|c| c.to_string());
                    assert_eq!(valid.as_deref(), version, "valid: {case}");
                    assert_eq!(parsed.as_deref(), version, "parse: {case}");
                    assert_eq!(range.as_deref(), selector, "validRange: {case}");
                    assert_eq!(comparator.as_deref(), selector, "Comparator: {case}");
                }
            }
        }
    }
}
