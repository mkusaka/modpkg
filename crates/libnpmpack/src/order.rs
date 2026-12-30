//! Ordering of getContents().files in npm/cli lib/utils/tar.js.
//! This is independent of the order of entries inside the tar stream.
use icu_collator::{
    Collator, CollatorPreferences,
    options::{CaseLevel, CollatorOptions, Strength},
    preferences::CollationNumericOrdering,
};
use serde_json::Value;
fn path(file: &Value) -> &str {
    file["path"].as_str().unwrap_or_default()
}
fn lower(s: &str) -> bool {
    // getContents tests charAt(0), a single UTF-16 code unit. A leading
    // surrogate has no case mapping, even for a lowercase astral letter.
    s.chars()
        .next()
        .is_some_and(|c| c.len_utf16() == 1 && c.to_uppercase().ne(std::iter::once(c)))
}
pub(super) fn sort(files: &mut [Value]) {
    let mut prefs: CollatorPreferences = icu_locale_core::locale!("en").into();
    prefs.numeric_ordering = Some(CollationNumericOrdering::True);
    let mut options = CollatorOptions::default();
    options.strength = Some(Strength::Primary);
    options.case_level = Some(CaseLevel::On);
    let collator = Collator::try_new(prefs, options).expect("compiled English collation data");
    files.sort_by(|a, b| {
        let (a, b) = (path(a), path(b));
        lower(a).cmp(&lower(b)).then_with(|| collator.compare(a, b))
    });
}
#[test]
fn upper_group_and_numeric_collation() {
    let mut files = ["a12", "é", "A10", "a3", "e", "A2"].map(|s| serde_json::json!({"path":s}));
    sort(&mut files);
    assert_eq!(
        files.each_ref().map(path),
        ["A2", "A10", "a3", "a12", "é", "e"]
    );
}

// npm/cli 7acc3775 test/lib/utils/tar.js getContents and lib/utils/tar.js isUpper.
#[test]
fn supplementary_letters_are_grouped_by_the_first_code_unit() {
    let paths = ["a2", "Z", "\u{10428}.js", "a10", "é"];
    let mut files = paths.map(|s| serde_json::json!({"path":s}));
    sort(&mut files);
    let expected = ["Z", "\u{10428}.js", "a2", "a10", "é"];
    assert_eq!(files.each_ref().map(path), expected);
}
