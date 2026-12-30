//! Ordering of getContents().files in npm/cli lib/utils/tar.js.
//! This is independent of the order of entries inside the tar stream.
use icu_collator::{
    Collator, CollatorPreferences,
    options::{CaseLevel, CollatorOptions, Strength},
    preferences::CollationNumericOrdering,
};
use serde_json::Value;
use std::sync::LazyLock;

fn path(file: &Value) -> &str {
    file["path"].as_str().unwrap_or_default()
}
fn lower(s: &str) -> bool {
    // getContents tests charAt(0), a single UTF-16 code unit. A leading
    // surrogate has no case mapping, even for a lowercase astral letter.
    if let Some(first) = s.as_bytes().first()
        && first.is_ascii()
    {
        return first.is_ascii_lowercase();
    }
    s.chars()
        .next()
        .is_some_and(|c| c.len_utf16() == 1 && c.to_uppercase().ne(std::iter::once(c)))
}

// npm creates its locale comparator once per module, not per tarball.
static FILE_ORDER: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
    let mut prefs: CollatorPreferences = icu_locale_core::locale!("en").into();
    prefs.numeric_ordering = Some(CollationNumericOrdering::True);
    let mut options = CollatorOptions::default();
    options.strength = Some(Strength::Primary);
    options.case_level = Some(CaseLevel::On);
    Collator::try_new(prefs, options).expect("compiled English collation data")
});

pub(super) fn sort(files: &mut [Value]) {
    if files.len() < 2 {
        return;
    }
    let collator = LazyLock::force(&FILE_ORDER);
    if files.len() < 32 {
        files.sort_by(|a, b| {
            let (a, b) = (path(a), path(b));
            lower(a).cmp(&lower(b)).then_with(|| collator.compare(a, b))
        });
        return;
    }

    // Read each JSON path and its first UTF-16 unit once for larger archives.
    let mut keys: Vec<_> = files
        .iter()
        .map(path)
        .enumerate()
        .map(|(i, name)| (lower(name), name, i))
        .collect();
    keys.sort_unstable_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| collator.compare(a.1, b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let mut destination = vec![0; files.len()];
    for (to, (_, _, from)) in keys.into_iter().enumerate() {
        destination[from] = to;
    }
    for i in 0..files.len() {
        while destination[i] != i {
            let j = destination[i];
            files.swap(i, j);
            destination.swap(i, j);
        }
    }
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

// npm/cli 7acc3775 lib/utils/tar.js getContents uses numeric sorting
// and sensitivity "case". Accent and leading-zero ties retain archive order.
#[test]
fn consecutive_tarballs_keep_independent_stable_ties() {
    for [a, b] in [["a002", "á2"], ["á2", "a002"]] {
        let paths = [a, "A20", b, "A3", "A03", "02", "2", "a10"];
        let mut files = paths.map(|s| serde_json::json!({"path":s}));
        sort(&mut files);
        let expected = ["02", "2", "A3", "A03", "A20", a, b, "a10"];
        assert_eq!(files.each_ref().map(path), expected);
    }
}

// npm/cli 7acc3775 lib/utils/tar.js getContents preserves tied entries.
#[test]
fn large_tarballs_keep_metadata_with_each_path() {
    let mut files = Vec::new();
    for i in (0..20).rev() {
        for prefix in ["á0", "A", "a"] {
            files.push(serde_json::json!({"path":format!("{prefix}{i}"), "size":i}));
        }
    }
    sort(&mut files);
    for i in 0..20 {
        for (offset, prefix) in [(i, "A"), (20 + 2 * i, "á0"), (21 + 2 * i, "a")] {
            assert_eq!(path(&files[offset]), format!("{prefix}{i}"));
            assert_eq!(files[offset]["size"], i);
        }
    }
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
