//! npm/node-semver test/map.js. The port inventory checks this fixture
//! against the upstream Git tree, so normal Rust tests need no checkout.
use std::{collections::BTreeSet, path::Path};

fn map(test: &str) -> String {
    test.replacen("test/", "", 1)
}

#[test]
fn tests_cover_published_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = BTreeSet::new();
    let mut tests = BTreeSet::new();
    for row in include_str!("fixtures/map.in").lines() {
        let mut fields = row.split_ascii_whitespace();
        let test = fields.next().unwrap().strip_prefix("test/").unwrap();
        let source = fields.next().unwrap();
        let native = fields.next().unwrap();
        assert!(fields.next().is_none());
        assert!(sources.insert(source), "duplicate source {source}");
        assert!(tests.insert(test), "duplicate test {test}");
        assert!(
            root.join(native).is_file(),
            "missing Rust file for {source}"
        );
        assert_eq!(map(&format!("test/{test}")), source);
    }
    assert_eq!(tests, sources);
    assert_eq!(tests.len(), 51);
    for test in tests {
        assert!(sources.contains(map(test).as_str()), "no source for {test}");
    }
}
