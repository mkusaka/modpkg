//! Ports from npm/cli workspaces/arborist/test/{override-set,edge}.js.
use modpkg_arborist::{override_set::OverrideSet, Arborist, Edge, EdgeType, Node, Shrinkwrap};
use serde_json::{json, Value};

fn overrides(data: Value) -> OverrideSet {
    OverrideSet::new(&data).unwrap()
}

#[test]
fn comparison_logic() {
    let inputs = [
        json!({"bar":"^2.0.0"}),
        json!({"bar":"^2.0.0"}),
        json!({"foo":"^2.0.0"}),
        json!({"foo":"^1.0.0"}),
        json!({"bar":"^2.0.0","foo":"^2.0.0"}),
        json!({}),
        json!({"bar":{".":"^2.0.0","baz":"1.2.3"}}),
    ];
    for a in &inputs {
        for b in &inputs {
            assert_eq!(overrides(a.clone()) == overrides(b.clone()), a == b);
        }
    }
}

#[test]
fn equality_and_specificity() {
    let nested = |v: &str| {
        overrides(
            json!({"foo":{"bar":{".":"2.0.0","baz":v},"baz":"2.0.0"},"bar":"1.0.0","baz":"1.0.0"}),
        )
    };
    let a = nested("3.0.0");
    let b = nested("3.0.0");
    let c = nested("3.1.0");
    let d =
        overrides(json!({"foo":{"bar":{".":"2.0.0"},"baz":"2.0.0"},"bar":"1.0.0","baz":"1.0.0"}));
    let e =
        overrides(json!({"foo":{"bar":{".":"2.0.0"},"bat":"2.0.0"},"bar":"1.0.0","baz":"1.0.0"}));
    let child = e.rule(0).children["foo"];
    assert_eq!(a, b);
    assert!(!a.conflicts_with(0, &b, 0));
    for left in [&a, &b] {
        assert_ne!(left, &c);
        assert_ne!(left, &d);
    }
    assert_ne!(c, d);
    assert_ne!(d, e);
    for (first, second) in [(0, child), (child, 0), (child, child)] {
        assert_eq!(e.find_specific_override_set(first, second), Some(child));
        assert!(!e.conflicts_with(first, &e, second));
    }
    let g = overrides(json!({"bat":"2.0.0"}));
    let h = overrides(json!({"bat":"1.2.0"}));
    let i = overrides(json!({"bat@3.0.0":"1.2.0"}));
    assert_ne!(g, h);
    assert_ne!(h, i);
    assert_ne!(g, i);
    assert!(!e.conflicts_with(0, &g, 0));
    assert!(!g.conflicts_with(0, &e, 0));
    assert!(g.conflicts_with(0, &h, 0));
    assert!(!g.conflicts_with(0, &i, 0));
    assert!(!h.conflicts_with(0, &i, 0));
}

#[test]
fn common_ancestor() {
    let set = overrides(json!({"foo":"1.0.0","bar":"2.0.0"}));
    let root = set.rule(0);
    let foo = root.children["foo"];
    let bar = root.children["bar"];
    assert_eq!(set.find_common_ancestor(foo, &set, bar), Some(0));
    let other = overrides(json!({"baz":"3.0.0"}));
    assert_eq!(set.find_common_ancestor(foo, &other, 0), None);
    let reordered = overrides(json!({"bar":"2.0.0","foo":"1.0.0"}));
    assert_eq!(
        set.find_common_ancestor(foo, &reordered, reordered.rule(0).children["foo"]),
        Some(foo)
    );
}

#[test]
fn missing_other() {
    let set = overrides(json!({"foo":"1.0.0"}));
    assert!(!set.is_equal(0, None));
}

#[test]
fn child_equality_compares_parents() {
    let a = overrides(json!({"foo":"1.0.0","bar":{"bar":"2.0.0"}}));
    let b = overrides(json!({"foo":"1.0.0","bar":{"bar":"2.0.0"}}));
    let d = overrides(json!({"foo":"1.0.1","bar":{"bar":"2.0.0"}}));
    let child = a.rule(0).children["bar"];
    assert!(a.is_equal(child, Some((&b, b.rule(0).children["bar"]))));
    assert!(!a.is_equal(child, Some((&d, d.rule(0).children["bar"]))));
}

#[test]
fn convenience_flags() {
    use EdgeType::*;
    for kind in [Workspace, Prod, Dev, Optional, Peer, PeerOptional] {
        let spec = if kind == Workspace {
            "file:bar/baz"
        } else {
            "*"
        };
        let edge = Edge {
            kind,
            from: "node_modules/a".into(),
            to: None,
            name: "foo".into(),
            raw_spec: spec.into(),
            spec: spec.into(),
            override_key: None,
        };
        assert_eq!(edge.workspace(), kind == Workspace);
        assert_eq!(edge.prod(), kind == Prod);
        assert_eq!(edge.dev(), kind == Dev);
        assert_eq!(edge.optional(), matches!(kind, Optional | PeerOptional));
        assert_eq!(edge.peer(), matches!(kind, Peer | PeerOptional));
        if kind == PeerOptional {
            let explain = || edge.explain(Some(json!("a explanation")), false, None);
            let original = explain();
            assert_eq!(original, explain());
            assert_eq!(
                original,
                json!({"from":"a explanation","type":"peerOptional","name":"foo","spec":"*"})
            );
            assert_ne!(original, edge.explain(None, false, Some("DETACHED")));
        }
    }
}

#[test]
fn validation_and_overridden_explanation() {
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
 "":{"dependencies":{"a":"1"},"overrides":{"c":"2.x"}},
 "node_modules/a":{"version":"1.0.0","dependencies":{"c":"1.x","missing":"^1"},"peerDependencies":{"b":"1"},"optionalDependencies":{"d":"*"}},
 "node_modules/a/node_modules/b":{"version":"1.0.0"},
 "node_modules/c":{"version":"2.1.0"}
 }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let edges = &tree.inventory.get("node_modules/a").unwrap().edges_out;
    let c = &edges["c"];
    assert_eq!(tree.edge_error(c), None);
    assert_eq!(tree.edge_error(&edges["missing"]), Some("MISSING"));
    assert_eq!(tree.edge_error(&edges["b"]), Some("PEER LOCAL"));
    assert_eq!(tree.edge_error(&edges["d"]), None);
    let explanation = c.explain(Some(json!("a explanation")), false, None);
    assert_eq!(
        explanation,
        json!({"from":"a explanation","name":"c","type":"prod","rawSpec":"1.x","spec":"2.x","overridden":true})
    );
    let mut detached = c.clone();
    detached.from = "gone".into();
    assert_eq!(tree.edge_error(&detached), Some("DETACHED"));
    assert!(!tree.satisfied_by(
        &detached,
        &Node::new("node_modules/c", json!({"version":"2.1.0"})).unwrap()
    ));
    let mut invalid = c.clone();
    invalid.spec = "3.x".into();
    assert_eq!(tree.edge_error(&invalid), Some("INVALID"));
}
