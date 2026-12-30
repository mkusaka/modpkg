use crate::{MAX_SAFE_COMPONENT_LENGTH, Options, SemVer};
pub fn coerce(text: &str) -> Option<SemVer> {
    coerce_with(text, Options::default(), false)
}
pub fn coerce_with(text: &str, o: Options, rtl: bool) -> Option<SemVer> {
    let mut result = None;
    let mut prev_end = 0;
    for (i, b) in text.bytes().enumerate() {
        if !b.is_ascii_digit() || (i > 0 && text.as_bytes()[i - 1].is_ascii_digit()) {
            continue;
        }
        let mut end = i;
        let mut core = ["0"; 3];
        for (j, value) in core.iter_mut().enumerate() {
            let pos = if j == 0 {
                end
            } else if text[end..].starts_with('.') {
                end + 1
            } else {
                break;
            };
            // One extra digit suffices to reject the entire component.
            // The outer scan already skips positions within a digit run.
            let digits = text[pos..].bytes().take(MAX_SAFE_COMPONENT_LENGTH + 1);
            let n = digits.take_while(u8::is_ascii_digit).count();
            if !(1..=MAX_SAFE_COMPONENT_LENGTH).contains(&n) {
                break;
            }
            end = pos + n;
            *value = &text[pos..end];
        }
        if end == i {
            continue;
        }
        let suffix = end;
        if o.include_prerelease {
            for sign in ['-', '+'] {
                if let Some(rest) = text[end..].strip_prefix(sign) {
                    let n = if sign == '+' {
                        crate::internal::identifiers::coerce_build_len(rest)
                    } else {
                        crate::internal::identifiers::identifier_len(rest, true)
                    };
                    if n > 0 {
                        end += 1 + n;
                    }
                }
            }
        }
        // Overlapping RTL candidates may end earlier inside a suffix.
        // Skip only candidates sharing the previous terminus.
        if end != prev_end {
            result = Some((core, &text[suffix..end]));
            prev_end = end;
        }
        // COERCERTLFULL consumes one trailing non-digit UTF-16 code unit.
        if !rtl || text[end..].encode_utf16().nth(1).is_none() {
            break;
        }
    }
    // npm parses only the winning capture. An invalid rightmost version
    // must not fall back to a valid earlier match. Every capture is ASCII.
    let ([major, minor, patch], suffix) = result?;
    if major.len() + minor.len() + patch.len() + 2 + suffix.len() > crate::MAX_LENGTH {
        return None;
    }
    SemVer::parse_with(&format!("{major}.{minor}.{patch}{suffix}"), o).ok()
}

/// JavaScript inputs for coerce. Objects other than an already parsed
/// SemVer and non-numeric primitives are rejected without stringification.
#[derive(Clone, Copy, Debug)]
pub enum CoerceInput<'a> {
    Version(&'a SemVer),
    Number(f64),
    Text(&'a str),
    Null,
    Object,
    Function,
}
pub fn coerce_input(
    input: CoerceInput<'_>,
    options: Options,
    rtl: bool,
) -> Option<std::borrow::Cow<'_, SemVer>> {
    use std::borrow::Cow;
    match input {
        CoerceInput::Version(version) => Some(Cow::Borrowed(version)),
        CoerceInput::Text(text) => coerce_with(text, options, rtl).map(Cow::Owned),
        CoerceInput::Number(n) => {
            let mut text = if n.abs() >= 1e21 || (n != 0.0 && n.abs() < 1e-6) {
                format!("{n:e}")
            } else {
                // String(number) chooses the even last digit when two
                // shortest decimals are equally close. Rust's shortest
                // display can round up instead. Request its digit count
                // explicitly to round the same fixed precision to even.
                let shortest = n.to_string();
                if let Some((_, fraction)) = shortest.split_once('.') {
                    let precision = fraction.len();
                    let rounded = format!("{n:.precision$}");
                    if rounded.parse::<f64>() == Ok(n) {
                        rounded
                    } else {
                        shortest
                    }
                } else {
                    shortest
                }
            };
            if n.abs() >= 1e21 {
                text = text.replace('e', "e+");
            }
            coerce_with(&text, options, rtl).map(Cow::Owned)
        }
        _ => None,
    }
}

// npm/node-semver 10745038 internal/re.js COERCEPLAIN and
// test/functions/coerce.js: a long run is never split into new captures.
#[test]
fn oversized_components_leave_adjacent_candidates_intact() {
    for len in [17, 8192] {
        let digits = "1".repeat(len);
        for (raw, left, right) in [
            (format!("2.{digits}.3.4"), "2.0.0", "3.4.0"),
            (format!("2.3.{digits}.4.5"), "2.3.0", "4.5.0"),
            (format!("{digits}.2.3.4"), "2.3.4", "2.3.4"),
        ] {
            assert_eq!(coerce(&raw).unwrap().to_string(), left);
            let rtl = coerce_with(&raw, Options::default(), true).unwrap();
            assert_eq!(rtl.to_string(), right);
        }
    }
}

// npm/node-semver 10745038 functions/coerce.js and test/functions/coerce.js,
// extending overlapping RTL candidates to invalid captures at either end.
#[test]
fn coerce_parses_only_the_selected_capture() {
    let options = Options {
        include_prerelease: true,
        ..Options::default()
    };
    let pick = |s: &str, rtl| coerce_with(s, options, rtl).map(|v| v.to_string());
    for text in ["1.2.3 + 02", "1.2.3 + 9007199254740992"] {
        assert_eq!(pick(text, false).as_deref(), Some("1.2.3"));
        assert_eq!(pick(text, true), None);
    }
    assert_eq!(pick("01.2.3 4.5.6", false), None);
    assert_eq!(pick("01.2.3 4.5.6", true).as_deref(), Some("4.5.6"));
    let text = format!("{}1.2.3.4-rc+build", "01.2.3 ".repeat(1000));
    let last = coerce_with(&text, options, true).unwrap();
    assert_eq!(last.to_string(), "2.3.4-rc");
    assert_eq!(last.build, ["build"]);
}

// npm/node-semver 10745038 functions/coerce.js and internal/re.js
// COERCEFULL bound the build capture before SemVer validates total length.
#[test]
fn coerce_bounds_build_components_before_checking_the_terminator() {
    let options = Options {
        include_prerelease: true,
        ..Options::default()
    };
    let build = "a".repeat(crate::MAX_SAFE_BUILD_LENGTH);
    let text = format!("1.2.3+{build}extra");
    for rtl in [false, true] {
        let version = coerce_with(&text, options, rtl).unwrap();
        assert_eq!(version.build, [build.as_str()]);
    }
    let text = format!("1.2.3+{build}1");
    let first = coerce_with(&text, options, false).unwrap();
    assert_eq!(first.build, [&build[..249]]);
    let last = coerce_with(&text, options, true).unwrap();
    assert_eq!(last.to_string(), "1.0.0");
    assert!(last.build.is_empty());
    let text = format!("1.2.3+{}", "1".repeat(251));
    assert!(coerce_with(&text, options, false).unwrap().build.is_empty());
    assert_eq!(crate::valid_range(&text).as_deref(), Some("1.2.3"));
}

// npm/node-semver 10745038 internal/re.js NONNUMERICIDENTIFIER has
// a separate bounded digit prefix before the letter/dash and its suffix.
#[test]
fn coerce_bounds_prerelease_digits_and_suffix_separately() {
    let options = Options {
        include_prerelease: true,
        ..Options::default()
    };
    let text = format!("1.2.3-{}1", "a".repeat(251));
    let first = coerce_with(&text, options, false).unwrap();
    assert_eq!(first.prerelease, ["a".repeat(250)]);
    let last = coerce_with(&text, options, true).unwrap();
    assert_eq!(last.to_string(), "1.0.0");
    let text = format!("1.2.3-{}1", "a".repeat(252));
    assert!(coerce_with(&text, options, false).is_none());
    let text = format!("1.2.3-{}a", "1".repeat(300));
    for rtl in [false, true] {
        let version = coerce_with(&text, options, rtl).unwrap();
        assert_eq!(version.to_string(), "1.2.3");
    }
}

// npm/node-semver 10745038 functions/coerce.js, String(version) for numbers.
#[test]
fn numeric_coercion_keeps_the_even_shortest_decimal_digit() {
    let base = 2_f64.powi(50);
    for (number, expected) in [
        (base + 0.25, "1125899906842624.2.0"),
        (base + 0.75, "1125899906842624.8.0"),
        (-base - 0.25, "1125899906842624.2.0"),
        (1.2, "1.2.0"),
    ] {
        for rtl in [false, true] {
            let input = CoerceInput::Number(number);
            let parsed = coerce_input(input, Options::default(), rtl).unwrap();
            assert_eq!(parsed.to_string(), expected);
        }
    }
}

// Extend npm/node-semver 10745038 test/functions/coerce.js:116-137.
#[test]
fn coerce_stops_before_padded_numeric_prerelease_parts() {
    for loose in [false, true] {
        let options = Options {
            loose,
            include_prerelease: true,
        };
        for (input, expected) in [
            ("1.2.3-rc.5", "1.2.3-rc.5"),
            ("1.2.3-01", "1.2.3"),
            ("1.2.3-rc.01", "1.2.3-rc"),
            ("1.2.3-01alpha", "1.2.3-01alpha"),
        ] {
            let version = coerce_with(input, options, false).unwrap();
            assert_eq!(version.to_string(), expected);
        }
        let version = coerce_with("1.2.3-rc.0+01", options, false).unwrap();
        assert_eq!(version.to_string(), "1.2.3-rc.0");
        assert_eq!(version.build, ["01"]);
    }
}

// Extend npm/node-semver 10745038 test/functions/coerce.js:142-149.
#[test]
fn rtl_coercion_compares_overlapping_match_termini() {
    let options = Options {
        loose: false,
        include_prerelease: true,
    };
    for (input, expected) in [
        ("1.2.3.4-rc.5", "2.3.4-rc.5"),
        ("1.2.3-alpha.4.beta!", "1.2.3-alpha.4.beta"),
        ("1.2.3-alpha.4.beta!!", "4.0.0"),
        ("1.2.3-alpha.4.beta\u{672b}", "1.2.3-alpha.4.beta"),
        ("1.2.3-alpha.4.beta\u{1f980}", "4.0.0"),
        ("1.2.3+build.4.foo.5.b!!!", "5.0.0"),
    ] {
        let version = coerce_with(input, options, true).unwrap();
        assert_eq!(version.to_string(), expected, "{input}");
    }
}
