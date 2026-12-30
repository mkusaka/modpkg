//! Port of npm/node-semver/internal/identifiers.js.
use std::cmp::Ordering;

// Match the identifier prefix shared by COERCEFULL and BUILDSTRIPRE.
pub(crate) fn identifier_len(s: &str, prerelease: bool) -> usize {
    identifier_prefix(s, prerelease, usize::MAX)
}

// Only COERCEFULL and COERCERTLFULL use the bounded build token.
// Range's BUILDSTRIPRE is compiled from the original, unbounded source.
pub(crate) fn coerce_build_len(s: &str) -> usize {
    identifier_prefix(s, false, crate::MAX_SAFE_BUILD_LENGTH)
}

fn identifier_prefix(s: &str, prerelease: bool, limit: usize) -> usize {
    let mut len = 0;
    for part in s.split('.') {
        // safeRe permits up to MAX_LENGTH digits before the mandatory
        // letter or hyphen, then up to MAX_SAFE_BUILD_LENGTH characters.
        // Its numeric alternative uses one leading digit and MAX_LENGTH more.
        let limit = if prerelease {
            let digits = part
                .bytes()
                .take(crate::MAX_LENGTH + 1)
                .take_while(u8::is_ascii_digit)
                .count();
            if digits > crate::MAX_LENGTH {
                crate::MAX_LENGTH + 1
            } else {
                digits + 1 + crate::MAX_SAFE_BUILD_LENGTH
            }
        } else {
            limit
        };
        let mut n = part
            .bytes()
            .take(limit)
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
            .count();
        // Coercion requires a non-digit or end of input after the match.
        // If the bounded capture stops before a digit, back up to the
        // nearest matching terminator or drop this component entirely.
        while n > 0 && part.as_bytes().get(n).is_some_and(u8::is_ascii_digit) {
            n -= 1;
        }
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

pub fn compare_identifiers(a: &str, b: &str) -> Ordering {
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (numeric(a), numeric(b)) {
        // Up to 15 digits every integer is exactly representable in JS.
        // Compare significant widths and then digits for ordinary build
        // and prerelease fields. Keep Number rounding for longer strings.
        (true, true) if a.len().max(b.len()) < crate::MAX_SAFE_COMPONENT_LENGTH => {
            let a = a.trim_start_matches('0');
            let b = b.trim_start_matches('0');
            a.len().cmp(&b.len()).then_with(|| a.cmp(b))
        }
        (true, true) => a
            .parse::<f64>()
            .unwrap()
            .total_cmp(&b.parse::<f64>().unwrap()),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) if a.is_ascii() || b.is_ascii() => a.cmp(b),
        (false, false) => a.encode_utf16().cmp(b.encode_utf16()),
    }
}
pub fn rcompare_identifiers(a: &str, b: &str) -> Ordering {
    compare_identifiers(b, a)
}
#[cfg(test)]
mod tests {
    use super::*;
    // npm/node-semver 10745038 internal/re.js BUILD and PRERELEASE.
    #[test]
    fn identifier_prefix_stops_before_unmatched_separators() {
        for (text, build, prerelease) in [
            ("a.01.b+next", "a.01.b", "a"),
            ("01-beta..next", "01-beta", "01-beta"),
            ("foo.bar.β", "foo.bar", "foo.bar"),
            ("0.01", "0.01", "0"),
            (".foo", "", ""),
        ] {
            assert_eq!(&text[..identifier_len(text, false)], build);
            assert_eq!(&text[..identifier_len(text, true)], prerelease);
        }
    }

    // node-semver v7.8.6 test/internal/identifiers.js:
    // "rcompareIdentifiers and compareIdentifiers", extended to UTF-16 ordering.
    #[test]
    fn compare_and_reverse() {
        for (a, b) in [
            ("1", "2"),
            ("0009", "10"),
            ("999999999999999", "1000000000000000"),
            ("alpha", "beta"),
            ("0", "beta"),
            ("\u{10000}", "\u{e000}"),
        ] {
            assert_eq!(compare_identifiers(a, b), Ordering::Less);
            assert_eq!(rcompare_identifiers(a, b), Ordering::Greater);
        }
        for (a, b) in [
            ("0", "0"),
            ("1", "1"),
            ("000", "0"),
            ("01", "1"),
            ("9007199254740992", "9007199254740993"),
            ("9999999999999999", "10000000000000000"),
        ] {
            assert_eq!(compare_identifiers(a, b), Ordering::Equal);
            assert_eq!(rcompare_identifiers(a, b), Ordering::Equal);
        }
    }
}
