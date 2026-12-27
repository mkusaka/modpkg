//! Pattern metadata from npm/node-semver/internal/re.js. The ECMAScript
//! sources are for inspection and interoperability. Native parsing uses the
//! bounded scanner and does not compile or interpret user-supplied regexes.
use super::constants::MAX_LENGTH;
use std::{borrow::Cow, collections::BTreeMap, sync::LazyLock};

pub const COMPARATOR_TRIM_REPLACE: &str = "$1$2$3";
pub const TILDE_TRIM_REPLACE: &str = "$1~";
pub const CARET_TRIM_REPLACE: &str = "$1^";

// Keep the public numeric order. @NAME@ includes an earlier token's source.
const DEFINITIONS: &[(&str, &str, bool)] = &[
    ("NUMERICIDENTIFIER", r"0|[1-9]\d*", false),
    ("NUMERICIDENTIFIERLOOSE", r"\d+", false),
    ("NONNUMERICIDENTIFIER", r"\d*[a-zA-Z-][a-zA-Z0-9-]*", false),
    (
        "MAINVERSION",
        r"(@NUMERICIDENTIFIER@)\.(@NUMERICIDENTIFIER@)\.(@NUMERICIDENTIFIER@)",
        false,
    ),
    (
        "MAINVERSIONLOOSE",
        r"(@NUMERICIDENTIFIERLOOSE@)\.(@NUMERICIDENTIFIERLOOSE@)\.(@NUMERICIDENTIFIERLOOSE@)",
        false,
    ),
    (
        "PRERELEASEIDENTIFIER",
        r"(?:@NONNUMERICIDENTIFIER@|@NUMERICIDENTIFIER@)",
        false,
    ),
    (
        "PRERELEASEIDENTIFIERLOOSE",
        r"(?:@NONNUMERICIDENTIFIER@|@NUMERICIDENTIFIERLOOSE@)",
        false,
    ),
    (
        "PRERELEASE",
        r"(?:-(@PRERELEASEIDENTIFIER@(?:\.@PRERELEASEIDENTIFIER@)*))",
        false,
    ),
    (
        "PRERELEASELOOSE",
        r"(?:-?(@PRERELEASEIDENTIFIERLOOSE@(?:\.@PRERELEASEIDENTIFIERLOOSE@)*))",
        false,
    ),
    ("BUILDIDENTIFIER", r"[a-zA-Z0-9-]+", false),
    (
        "BUILD",
        r"(?:\+(@BUILDIDENTIFIER@(?:\.@BUILDIDENTIFIER@)*))",
        false,
    ),
    ("FULLPLAIN", r"v?@MAINVERSION@@PRERELEASE@?@BUILD@?", false),
    ("FULL", r"^@FULLPLAIN@$", false),
    (
        "LOOSEPLAIN",
        r"[v=\s]*@MAINVERSIONLOOSE@@PRERELEASELOOSE@?@BUILD@?",
        false,
    ),
    ("LOOSE", r"^@LOOSEPLAIN@$", false),
    ("GTLT", r"((?:<|>)?=?)", false),
    (
        "XRANGEIDENTIFIERLOOSE",
        r"@NUMERICIDENTIFIERLOOSE@|x|X|\*",
        false,
    ),
    ("XRANGEIDENTIFIER", r"@NUMERICIDENTIFIER@|x|X|\*", false),
    (
        "XRANGEPLAIN",
        r"[v=\s]*(@XRANGEIDENTIFIER@)(?:\.(@XRANGEIDENTIFIER@)(?:\.(@XRANGEIDENTIFIER@)(?:@PRERELEASE@)?@BUILD@?)?)?",
        false,
    ),
    (
        "XRANGEPLAINLOOSE",
        r"[v=\s]*(@XRANGEIDENTIFIERLOOSE@)(?:\.(@XRANGEIDENTIFIERLOOSE@)(?:\.(@XRANGEIDENTIFIERLOOSE@)(?:@PRERELEASELOOSE@)?@BUILD@?)?)?",
        false,
    ),
    ("XRANGE", r"^@GTLT@\s*@XRANGEPLAIN@$", false),
    ("XRANGELOOSE", r"^@GTLT@\s*@XRANGEPLAINLOOSE@$", false),
    (
        "COERCEPLAIN",
        r"(^|[^\d])(\d{1,16})(?:\.(\d{1,16}))?(?:\.(\d{1,16}))?",
        false,
    ),
    ("COERCE", r"@COERCEPLAIN@(?:$|[^\d])", false),
    (
        "COERCEFULL",
        r"@COERCEPLAIN@(?:@PRERELEASE@)?(?:@BUILD@)?(?:$|[^\d])",
        false,
    ),
    ("COERCERTL", r"@COERCE@", true),
    ("COERCERTLFULL", r"@COERCEFULL@", true),
    ("LONETILDE", r"(?:~>?)", false),
    ("TILDETRIM", r"(\s*)@LONETILDE@\s+", true),
    ("TILDE", r"^@LONETILDE@@XRANGEPLAIN@$", false),
    ("TILDELOOSE", r"^@LONETILDE@@XRANGEPLAINLOOSE@$", false),
    ("LONECARET", r"(?:\^)", false),
    ("CARETTRIM", r"(\s*)@LONECARET@\s+", true),
    ("CARET", r"^@LONECARET@@XRANGEPLAIN@$", false),
    ("CARETLOOSE", r"^@LONECARET@@XRANGEPLAINLOOSE@$", false),
    ("COMPARATORLOOSE", r"^@GTLT@\s*(@LOOSEPLAIN@)$|^$", false),
    ("COMPARATOR", r"^@GTLT@\s*(@FULLPLAIN@)$|^$", false),
    (
        "COMPARATORTRIM",
        r"(\s*)@GTLT@\s*(@LOOSEPLAIN@|@XRANGEPLAIN@)",
        true,
    ),
    (
        "HYPHENRANGE",
        r"^\s*(@XRANGEPLAIN@)\s+-\s+(@XRANGEPLAIN@)\s*$",
        false,
    ),
    (
        "HYPHENRANGELOOSE",
        r"^\s*(@XRANGEPLAINLOOSE@)\s+-\s+(@XRANGEPLAINLOOSE@)\s*$",
        false,
    ),
    ("STAR", r"(<|>)?=?\s*\*", false),
    ("GTE0", r"^\s*>=\s*0\.0\.0\s*$", false),
    ("GTE0PRE", r"^\s*>=\s*0\.0\.0-0\s*$", false),
];

pub static TOKENS: LazyLock<BTreeMap<&str, usize>> = LazyLock::new(|| {
    DEFINITIONS
        .iter()
        .enumerate()
        .map(|(index, &(name, _, _))| (name, index))
        .collect()
});

pub static SRC: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut sources: Vec<String> = Vec::with_capacity(DEFINITIONS.len());
    for &(_, template, _) in DEFINITIONS {
        let mut source = String::new();
        for (i, part) in template.split('@').enumerate() {
            if i % 2 == 0 {
                source.push_str(part);
            } else {
                source.push_str(&sources[TOKENS[part]]);
            }
        }
        sources.push(source);
    }
    sources
});

pub static SAFE_SRC: LazyLock<Vec<String>> = LazyLock::new(|| {
    SRC.iter()
        .map(|source| {
            let mut safe = source.clone();
            for (token, max) in [
                (r"\s", 1),
                (r"\d", MAX_LENGTH),
                ("[a-zA-Z0-9-]", MAX_LENGTH - 6),
            ] {
                safe = safe
                    .replace(&format!("{token}*"), &format!("{token}{{0,{max}}}"))
                    .replace(&format!("{token}+"), &format!("{token}{{1,{max}}}"));
            }
            safe
        })
        .collect()
});

#[derive(Debug)]
pub struct Pattern {
    pub source: &'static str,
    pub global: bool,
    index: usize,
}

fn patterns(sources: &'static [String]) -> Vec<Pattern> {
    sources
        .iter()
        .enumerate()
        .map(|(index, source)| Pattern {
            source,
            global: DEFINITIONS[index].2,
            index,
        })
        .collect()
}

pub static RE: LazyLock<Vec<Pattern>> = LazyLock::new(|| patterns(&SRC));
pub static SAFE_RE: LazyLock<Vec<Pattern>> = LazyLock::new(|| patterns(&SAFE_SRC));

#[cfg(test)]
thread_local! {
    static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Pattern {
    /// Apply COMPARATORTRIM to normalized range text with its standard replacement.
    /// Other tokens expose source and flags only.
    pub fn trim_comparator<'a>(&self, input: &'a str) -> Option<Cow<'a, str>> {
        if self.index != TOKENS["COMPARATORTRIM"] {
            return None;
        }
        #[cfg(test)]
        CALLS.set(CALLS.get() + 1);
        Some(crate::trim_comparator_whitespace(input))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Range, satisfies_with};

    #[test]
    fn pattern_tables() {
        assert_eq!(crate::TOKENS.len(), 43);
        assert_eq!(crate::SRC.len(), TOKENS.len());
        assert_eq!(crate::SAFE_SRC.len(), TOKENS.len());
        assert_eq!(crate::RE.len(), TOKENS.len());
        assert_eq!(crate::SAFE_RE.len(), TOKENS.len());
        for (&name, &i) in crate::TOKENS.iter() {
            assert_eq!(DEFINITIONS[i].0, name);
            assert_eq!(crate::RE[i].source, SRC[i]);
            assert_eq!(crate::SAFE_RE[i].source, SAFE_SRC[i]);
            assert!(!SRC[i].is_empty());
            assert!(!SRC[i].contains('@'));
            assert!(!SAFE_SRC[i].contains(r"\s+"));
            assert!(!SAFE_SRC[i].contains(r"\s*"));
        }
        assert_eq!(SRC[TOKENS["NUMERICIDENTIFIER"]], r"0|[1-9]\d*");
        assert_eq!(SAFE_SRC[TOKENS["NUMERICIDENTIFIER"]], r"0|[1-9]\d{0,256}");
        assert_eq!(SRC[TOKENS["COERCERTLFULL"]], SRC[TOKENS["COERCEFULL"]]);
        assert!(RE[TOKENS["COERCERTLFULL"]].global);
        assert!(!RE[TOKENS["COERCEFULL"]].global);
    }

    #[test]
    fn comparator_trim_exports() {
        let token = TOKENS["COMPARATORTRIM"];
        assert_eq!(token, 37);
        assert_eq!(crate::TOKENS["COMPARATORTRIM"], token);
        assert!(std::ptr::eq(&crate::RE[token], &RE[token]));
        assert!(std::ptr::eq(&crate::SRC[token], &SRC[token]));
        assert_eq!(crate::COMPARATOR_TRIM_REPLACE, "$1$2$3");
        CALLS.set(0);
        for pattern in [&RE[token], &SAFE_RE[token]] {
            assert!(pattern.global);
            assert_eq!(pattern.trim_comparator("> 1.2.3").unwrap(), ">1.2.3");
        }
        assert_eq!(CALLS.get(), 2);
        let input = ">= 1.2.3 < 2.0.0";
        for loose in [false, true] {
            for include_prerelease in [false, true] {
                let options = Options {
                    loose,
                    include_prerelease,
                };
                let range = Range::parse_with(input, options).unwrap();
                assert_eq!(range.format(), ">=1.2.3 <2.0.0");
                assert!(satisfies_with("1.5.0", input, options));
            }
        }
        assert_eq!(CALLS.get(), 2, "range parsing used the exported pattern");
    }
}
