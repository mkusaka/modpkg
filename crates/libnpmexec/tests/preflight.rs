//! npm/cli workspaces/libnpmexec/test/strict-allow-scripts-preflight.js.
use modpkg_arborist::Node;
use modpkg_libnpmexec::strict_allow_scripts_preflight::{Candidate, GraphFacts, Policy, check};
use serde_json::json;

fn strict() -> Policy {
    Policy {
        strict_allow_scripts: true,
        ..Default::default()
    }
}
fn scripted(name: &str) -> Node {
    Node::new(
        &format!("node_modules/{name}"),
        json!({"scripts":{"install":"node-gyp rebuild"}}),
    )
    .unwrap()
}
fn required(node: &Node) -> Candidate<'_> {
    Candidate {
        node,
        facts: Default::default(),
    }
}
fn orphan(node: &Node) -> Candidate<'_> {
    Candidate {
        node,
        facts: GraphFacts {
            extraneous: true,
            registry: Some(false),
            resolved: Some("https://registry.npmjs.org/orphan/-/orphan-1.0.0.tgz"),
            ..Default::default()
        },
    }
}
#[test]
fn bypasses() {
    let node = scripted("has-scripts");
    for policy in [
        Policy::default(),
        Policy {
            ignore_scripts: true,
            ..strict()
        },
        Policy {
            dangerously_allow_all_scripts: true,
            ..strict()
        },
    ] {
        check(&policy, &mut Some(vec![required(&node)]), || {
            panic!("unexpected build")
        })
        .unwrap();
        check(&policy, &mut None, || panic!("unexpected build")).unwrap();
    }
}
#[test]
fn builds_once() {
    let node = scripted("has-scripts");
    let mut tree = None;
    let error = check(&strict(), &mut tree, || Ok(vec![required(&node)])).unwrap_err();
    assert!(tree.is_some());
    assert!(error.contains("install scripts"));
    assert!(error.starts_with("ESTRICTALLOWSCRIPTS"));
    assert_eq!(
        check(&strict(), &mut tree, || panic!("unexpected build")).unwrap_err(),
        error
    );
}
#[test]
fn disconnected() {
    let a = scripted("orphan");
    let b = scripted("has-scripts");
    let mut tree = None;
    check(&strict(), &mut tree, || Ok(vec![orphan(&a)])).unwrap();
    let opts = Policy {
        allow_scripts: json!({"orphan":false}),
        ..strict()
    };
    check(&opts, &mut tree, || panic!("unexpected build")).unwrap();
    let rows = tree.as_mut().unwrap();
    assert_eq!(rows[0].node.name, "orphan");
    rows[0].facts.incoming_links = 1;
    assert!(
        check(&opts, &mut tree, || panic!("unexpected build"))
            .unwrap_err()
            .contains("orphan")
    );
    let msg = check(&strict(), &mut None, || Ok(vec![orphan(&a), required(&b)])).unwrap_err();
    assert!(
        msg.contains(
            "1 package(s) have install scripts not covered by allowScripts:\n  has-scripts"
        )
    );
    assert!(!msg.contains("orphan"));
}
#[test]
fn inert_or_clean() {
    let a = scripted("has-scripts");
    let b = Node::new("node_modules/no-scripts", json!({})).unwrap();
    let mut item = required(&a);
    item.facts.inert = true;
    check(&strict(), &mut None, || Ok(vec![item, required(&b)])).unwrap();
}
#[test]
fn native_after_extraction() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("binding.gyp"), "{}").unwrap();
    let node = Node::new(
        "node_modules/native-exec",
        json!({"name":"native-exec","version":"1.0.0","bin":"bin-file.js"}),
    )
    .unwrap();
    let mut item = required(&node);
    item.facts.extracted = Some(dir.path());
    item.facts.registry = Some(true);
    item.facts.resolved = Some("https://registry.npmjs.org/native-exec/-/native-exec-1.0.0.tgz");
    let mut tree = Some(vec![item]);
    let result = check(&strict(), &mut tree, || panic!("unexpected build"))
        .map(|_| panic!("command must never start"));
    let msg = result.unwrap_err();
    assert!(msg.starts_with("ESTRICTALLOWSCRIPTS"));
    assert!(msg.contains("native-exec@1.0.0 (install: node-gyp rebuild)"));
    for decision in [true, false] {
        check(
            &Policy {
                allow_scripts: json!({"native-exec@1.0.0":decision}),
                ..strict()
            },
            &mut tree,
            || panic!(),
        )
        .unwrap()
    }
}
