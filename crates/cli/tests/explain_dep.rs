//! Pinned npm/cli test/lib/utils/explain-dep.js and its TAP snapshots
//! (Artistic-2.0). Workspace fixture paths use /project as the test root.
use modpkg_cli::error_report::explain_eresolve::explain_node;
use serde_json::Value;

#[test]
fn dependency_snapshots() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/explain-dep.json")).unwrap();
    let cases = fixture.as_object().unwrap();
    assert_eq!(cases.len(), 11);
    for (name, case) in cases {
        for (label, color, depth) in [
            ("print color", true, 0),
            ("print nocolor", false, 0),
            ("explain color deep", true, usize::MAX),
            ("explain nocolor shallow", false, 2),
        ] {
            assert_eq!(
                explain_node(&case["input"], color, depth),
                case[label].as_str().unwrap(),
                "{name} {label}"
            );
        }
    }
}
