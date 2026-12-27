//! ECMAScript WhiteSpace and LineTerminator from npm/node-semver/internal/constants.js.
pub const SEMVER_SPEC_VERSION: &str = "2.0.0";
pub const MAX_LENGTH: usize = 256;
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
pub fn whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whitespace_matches_javascript() {
        let actual: String = (0..=0xffff)
            .filter_map(char::from_u32)
            .filter(|&c| whitespace(c))
            .collect();
        assert_eq!(
            actual,
            "\t\n\x0b\x0c\r \u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}"
        );
    }
}
