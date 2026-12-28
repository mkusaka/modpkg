//! Pinned npm/cli test/lib/utils/explain-dep.js and its TAP snapshots
//! (Artistic-2.0). Workspace fixture paths use /project as the test root.
use modpkg_cli::error_report::explain_eresolve::explain_node;
use serde_json::{Value, json};

#[test]
fn dependency_snapshots() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/explain-dep.json")).unwrap();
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

// JSON cannot contain an object reference cycle. Repeat both node identities
// beyond the point at which the renderer must stop following the back edge.
fn cycle(a: bool, remaining: usize) -> Value {
    let (name, version, spec) = if a {
        ("cycle-a", "1.0.0", "1.x")
    } else {
        ("cycle-b", "2.0.0", "2.x")
    };
    let mut node = json!({
        "name": name, "version": version, "location": format!("node_modules/{name}"),
    });
    if remaining > 0 {
        node["dependents"] = json!([{
            "type": "prod", "name": name, "spec": spec, "from": cycle(!a, remaining - 1),
        }]);
    }
    node
}

#[test]
fn circular_dependencies_from_both_sides() {
    assert_eq!(
        explain_node(&cycle(true, 6), false, usize::MAX),
        r#"cycle-a@1.0.0
node_modules/cycle-a
  cycle-a@"1.x" from cycle-b@2.0.0
  node_modules/cycle-b
    cycle-b@"2.x" from cycle-a@1.0.0
    node_modules/cycle-a
      cycle-a@"1.x" from cycle-b@2.0.0
      node_modules/cycle-b"#
    );
    assert_eq!(
        explain_node(&cycle(false, 6), false, usize::MAX),
        r#"cycle-b@2.0.0
node_modules/cycle-b
  cycle-b@"2.x" from cycle-a@1.0.0
  node_modules/cycle-a
    cycle-a@"1.x" from cycle-b@2.0.0
    node_modules/cycle-b
      cycle-b@"2.x" from cycle-a@1.0.0
      node_modules/cycle-a"#
    );
}

#[test]
fn ellipses_keep_the_last_dependent() {
    let mut fixture: Value =
        serde_json::from_str(include_str!("fixtures/explain-dep.json")).unwrap();
    let input = &mut fixture["manyDeps"]["input"];
    input["dependents"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(
        explain_node(input, false, 2),
        r#"manydep@1.0.0
  manydep@"1.0.0" from prod-dep@1.2.3
  node_modules/prod-dep
    prod-dep@"1.x" from the root project
  7 more (optdep, extra-neos, deep-dev, peer, the root project, ...)"#
    );
    input["dependents"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(
        explain_node(input, false, 2),
        r#"manydep@1.0.0
  manydep@"1.0.0" from prod-dep@1.2.3
  node_modules/prod-dep
    prod-dep@"1.x" from the root project
  6 more (optdep, extra-neos, deep-dev, peer, the root project, a package with a pretty long name)"#
    );
}

#[test]
fn workspace_paths_are_relative_to_the_requesting_package() {
    // Extend the workspaces fixture from explain-dep.js to a sibling link.
    // Neither the parent nor the target needs to exist on disk.
    let mut input = json!({
        "name": "a", "version": "1.0.0",
        "dependents": [{
            "type": "workspace", "name": "a",
            "spec": "file:packages/other/../a",
            "from": { "location": "packages/b" }
        }]
    });
    let sibling = std::path::Path::new("..").join("a");
    let path = sibling.display();
    assert_eq!(
        explain_node(&input, false, 2),
        format!("a@1.0.0\n  workspace {path} from the root project")
    );
    assert_eq!(
        explain_node(&input, true, usize::MAX),
        format!("a@1.0.0\n  \x1b[94mworkspace\x1b[39m \x1b[1m{path}\x1b[22m from the root project")
    );
    input["dependents"][0]["spec"] = json!("file:packages/b");
    assert_eq!(
        explain_node(&input, true, usize::MAX),
        "a@1.0.0\n  \x1b[94mworkspace\x1b[39m  from the root project"
    );
}
