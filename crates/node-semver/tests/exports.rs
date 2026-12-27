//! node-semver test/classes/index.js, test/index.js and test/preload.js.
use modpkg_node_semver::{self as semver, classes, preload};
use std::any::TypeId;

#[test]
fn class_exports() {
    assert_eq!(
        TypeId::of::<classes::SemVer>(),
        TypeId::of::<classes::semver::SemVer>()
    );
    assert_eq!(
        TypeId::of::<classes::Range>(),
        TypeId::of::<classes::range::Range>()
    );
    assert_eq!(
        TypeId::of::<classes::Comparator>(),
        TypeId::of::<classes::comparator::Comparator>()
    );
}

#[test]
fn spec_version() {
    const SPEC: &str = semver::SEMVER_SPEC_VERSION;
    assert_eq!(SPEC, "2.0.0");
}

#[test]
fn preload_alias() {
    let version: semver::SemVer = preload::SemVer::parse("1.2.3").unwrap();
    let range: semver::Range = preload::Range::parse("^1").unwrap();
    assert!(range.test(&version));
    assert_eq!(
        TypeId::of::<preload::Comparator>(),
        TypeId::of::<semver::Comparator>()
    );
}
