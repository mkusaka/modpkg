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
    s.chars()
        .next()
        .is_some_and(|c| c.to_uppercase().ne(std::iter::once(c)))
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
