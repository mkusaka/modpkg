use crate::{Options, SemVer};
pub fn coerce(text: &str) -> Option<SemVer> {
    coerce_with(text, Options::default(), false)
}
fn identifier_len(s: &str, prerelease: bool) -> usize {
    let mut len = 0;
    for part in s.split('.') {
        let n = part
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
            .count();
        if n == 0 {
            break;
        }
        // COERCEFULL requires strict numeric prerelease tokens even in loose mode.
        if prerelease
            && n > 1
            && part.starts_with('0')
            && part[..n].bytes().all(|b| b.is_ascii_digit())
        {
            break;
        }
        len += n + usize::from(len > 0);
        if n < part.len() {
            break;
        }
    }
    len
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
            let n = text[pos..].bytes().take_while(u8::is_ascii_digit).count();
            if !(1..=16).contains(&n) {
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
                    let n = identifier_len(rest, sign == '-');
                    if n > 0 {
                        end += 1 + n;
                    }
                }
            }
        }
        // Overlapping RTL candidates may end earlier inside a suffix.
        // Skip only candidates sharing the previous terminus.
        if end != prev_end {
            result =
                SemVer::parse_with(&format!("{}{}", core.join("."), &text[suffix..end]), o).ok();
            prev_end = end;
        }
        // COERCERTLFULL consumes one trailing non-digit UTF-16 code unit.
        if !rtl || text[end..].encode_utf16().nth(1).is_none() {
            break;
        }
    }
    result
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
                n.to_string()
            };
            if n.abs() >= 1e21 {
                text = text.replace('e', "e+");
            }
            coerce_with(&text, options, rtl).map(Cow::Owned)
        }
        _ => None,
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
