//! Module-level assertions from npm/cli workspaces/arborist/test/edge.js.
use modpkg_arborist::{Arborist, Edge, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";

// edge.js:231-268
#[test]
fn accept_range_and_requested_name() {
    for (accept, alternate) in [
        (None, None),
        (Some("2.x"), Some("2.x")),
        (Some(""), Some("*")),
    ] {
        let mut a = json!({"version":"1.2.3","dependencies":{"b":"1.x","c":"1.x"}});
        if let Some(spec) = accept {
            a["acceptDependencies"] = json!({"c":spec});
        }
        let tree = graph(json!({
            "":{"name":"top","dependencies":{"a":"1.2.3"}},
            (A):a,(B):{"version":"1.2.3"},(C):{"version":"2.3.4"}
        }));
        let source = tree.inventory.get(A).unwrap();
        let b = tree.inventory.get(B).unwrap();
        let c = tree.inventory.get(C).unwrap();
        let edge = &source.edges_out["c"];
        assert!(tree.satisfied_by(&source.edges_out["b"], b));
        assert_eq!(edge.accept(source), alternate);
        assert_eq!(tree.satisfied_by(edge, c), alternate.is_some());
        assert!(!tree.satisfied_by(edge, b));
    }
}

// edge.js:617,624
#[test]
fn invalid_spec_and_accept_are_rejected() {
    for (package, message) in [
        (
            json!({"dependencies":{"yoinks":{"yoinks":"1.2.3"}}}),
            "must provide string spec",
        ),
        (
            json!({"dependencies":{"yoinks":"1.x"},"acceptDependencies":{"yoinks":{"yoinks":"2.2.3"}}}),
            "accept field must be a string if provided",
        ),
    ] {
        let error = Node::new("", package).unwrap_err();
        assert_eq!(error.code, "EINVALIDSPEC");
        assert_eq!(error.message, message);
    }
    // Only requests that actually create edges consume their acceptance field.
    assert!(Node::new("", json!({"acceptDependencies":{"absent":false}})).is_ok());
}

// edge.js:299-304,327,556-557
#[test]
fn effective_override_and_original_request() {
    for (overrides, raw, spec, matches) in [
        (json!({"c":"2.x"}), "1.x", "2.x", true),
        (json!({"b":"1.x"}), "2.x", "2.x", true),
        (json!({"c":"1.x"}), "2.x", "1.x", false),
    ] {
        let tree = graph(json!({
            "":{"name":"top","dependencies":{"a":"1.2.3"},"overrides":overrides},
            (A):{"version":"1.2.3","dependencies":{"c":raw}},
            (C):{"version":"2.3.4"}
        }));
        let edge = &tree.inventory.get(A).unwrap().edges_out["c"];
        assert_eq!(edge.spec, spec);
        assert_eq!(edge.raw_spec, raw);
        assert_eq!(
            tree.satisfied_by(edge, tree.inventory.get(C).unwrap()),
            matches
        );
        let why = edge.explain(Some(json!("a explanation")), false, tree.edge_error(edge));
        assert_eq!(why["spec"], spec);
        if raw == spec {
            assert!(why.get("rawSpec").is_none());
            assert!(why.get("overridden").is_none());
        } else {
            assert_eq!(why["rawSpec"], raw);
            assert_eq!(why["overridden"], true);
        }
    }
}

// edge.js:482-497. The edge remains attached as the project declarations
// change. Reload the child's override context from the current root package.
#[test]
fn override_reference_tracks_root_declarations() {
    let tree = graph(json!({
        "":{"name":"referenceTop","dependencies":{"referenceChild":"^1.0.0"},
            "overrides":{"referenceGrandchild":"$referenceChild"}},
        "node_modules/referenceChild":{"version":"1.2.3","dependencies":{"referenceGrandchild":"^2.0.0"}},
        "node_modules/referenceGrandchild":{"version":"1.2.3"}
    }));
    let child = tree.inventory.get("node_modules/referenceChild").unwrap();
    let edge = &child.edges_out["referenceGrandchild"];
    assert_eq!(edge.spec, "^1.0.0");
    assert!(tree.edge_valid(edge));

    let mut root = Node::new("", tree.root().unwrap().package.clone()).unwrap();
    root.load_root_overrides().unwrap();
    root.package["dependencies"] = json!({});
    let read = |root: &Node| {
        let mut fresh = Node::new(&child.location, child.package.clone())?;
        fresh.inherit_overrides(root, root)?;
        Ok::<_, modpkg_arborist::Error>(fresh.edges_out["referenceGrandchild"].spec.clone())
    };
    assert_eq!(read(&root).unwrap_err().code, "EOVERRIDE");
    for (field, range) in [
        ("devDependencies", "^2.0.0"),
        ("optionalDependencies", "^3.0.0"),
        ("peerDependencies", "^4.0.0"),
    ] {
        root.package[field] = json!({"referenceChild":range});
        assert_eq!(read(&root).unwrap(), range);
        root.package.as_object_mut().unwrap().shift_remove(field);
    }
}

// edge.js:589
#[test]
fn optional_edge_reloads_after_target_update() {
    let mut tree = graph(json!({
        "":{"name":"top","dependencies":{"a":"1.2.3"}},
        (A):{"version":"1.2.3","optionalDependencies":{"b":"1.69.420-nice"}},
        (B):{"version":"1.2.3"}
    }));
    let edge = &tree.inventory.get(A).unwrap().edges_out["b"];
    assert_eq!(tree.edge_error(edge), Some("INVALID"));
    let target = Node::new(B, json!({"version":"1.69.420-nice"})).unwrap();
    tree.inventory.add(target);
    tree.reload_edges().unwrap();
    let edge = &tree.inventory.get(A).unwrap().edges_out["b"];
    assert!(tree.edge_valid(edge));
    assert_eq!(tree.edge_error(edge), None);
}

// edge.js:845-851
#[test]
fn bundled_dependency_explanation() {
    let tree = graph(json!({
        "":{"dependencies":{"bundle-parent":"5.6.7"}},
        "node_modules/bundle-parent":{"version":"5.6.7","bundleDependencies":["bundle-child"],
            "dependencies":{"bundle-child":"1.2.3"}},
        "node_modules/bundle-parent/node_modules/bundle-child":{"version":"1.2.3","inBundle":true}
    }));
    let parent = tree.inventory.get("node_modules/bundle-parent").unwrap();
    let edge = &parent.edges_out["bundle-child"];
    let child = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
    assert!(tree.satisfied_by(edge, child));
    assert_eq!(
        parent.package["bundleDependencies"],
        json!(["bundle-child"])
    );
    assert_eq!(edge.name, "bundle-child");
    let bundled = parent.bundles(&edge.name);
    assert!(bundled);
    assert_eq!(
        edge.explain(
            Some(json!("bundleParent explanation")),
            bundled,
            tree.edge_error(edge)
        ),
        json!({"type":"prod","name":"bundle-child","spec":"1.2.3","bundled":true,
            "from":"bundleParent explanation"})
    );
}

// edge.js:283,319,777
#[test]
fn standalone_printable_edges() {
    for (overrides, spec, expected) in [
        (
            json!({"c":"2.x"}),
            "1.x",
            json!({"error":"MISSING","name":"c","overridden":"2.x","spec":"2.x","type":"prod"}),
        ),
        (
            json!({"b":"1.x"}),
            "2.x",
            json!({"error":"MISSING","name":"c","spec":"2.x","type":"prod"}),
        ),
    ] {
        let tree = graph(json!({
            "":{"name":"top","dependencies":{"a":"1.2.3"},"overrides":overrides},
            (A):{"version":"1.2.3","dependencies":{"c":spec}}
        }));
        let a = tree.inventory.get(A).unwrap();
        let edge = &a.edges_out["c"];
        assert_eq!(
            edge.printable(a, None, tree.edge_error(edge), false),
            expected
        );
    }
    let tree = graph(json!({"":{"name":"a","devDependencies":{"b":"1.2.3"}}}));
    let a = tree.root().unwrap();
    let edge = &a.edges_out["b"];
    assert_eq!(
        edge.printable(a, None, tree.edge_error(edge), false),
        json!({"name":"b","spec":"1.2.3","type":"dev","error":"MISSING"})
    );
}

// edge.js:343-350. A non-matching rule is still inherited as context.
#[test]
fn reload_override_context() {
    let mut a = Node::new("", json!({"name":"a","dependencies":{"c":"2.x"}})).unwrap();
    assert!(!a.has_overrides());
    a.package["overrides"] = json!({"b":"1.x"});
    assert!(!a.has_overrides());
    a.load_root_overrides().unwrap();
    assert!(a.has_overrides());
    assert_eq!(a.edges_out["c"].spec, "2.x");
    a.package.as_object_mut().unwrap().shift_remove("overrides");
    a.load_root_overrides().unwrap();
    assert!(!a.has_overrides());
}

// edge.js:632-651
#[test]
fn request_validation_order() {
    let root = Node::new("", json!({"name":"top"})).unwrap();
    for (from, kind, name, spec, message) in [
        (Some(&root), "not a valid type", Some("yoinks"), "*", "invalid type: not a valid type\n(valid types are: prod, dev, optional, peer, peerOptional, workspace)"),
        (Some(&root), "prod", None, "*", "must provide dependency name"),
        (None, "prod", Some("foo"), "", "must provide \"from\" node"),
        (None, "workspace", Some("foo"), "*", "workspace edges must be a symlink"),
    ] {
        let error = Edge::from_request(from, kind, name, spec).unwrap_err();
        assert_eq!(error.message, message);
    }
    let edge = Edge::from_request(Some(&root), "workspace", Some("foo"), "file:bar/baz").unwrap();
    assert!(edge.workspace());
    assert_eq!(edge.raw_spec, "file:bar/baz");
}

// npm/cli 7acc3775 workspaces/arborist/test/edge.js:651-663.
// A slash in a scoped name or a named remote is not a directory request.
#[test]
fn workspace_edges_parse_full_package_requests() {
    let root = Node::new("", json!({"name":"top"})).unwrap();
    let parse = |s| Edge::from_request(Some(&root), "workspace", Some("foo"), s);
    for spec in [
        "*",
        "@scope/pkg",
        "@scope/pkg@1.0.0",
        "@scope/pkg@latest",
        "dep@https://host/path",
        "foo@bar/baz",
        "lib.tzst",
        "file:lib.tar.gz",
    ] {
        let error = parse(spec).unwrap_err();
        assert_eq!(error.message, "workspace edges must be a symlink", "{spec}");
    }
    for spec in [
        "file:dir",
        "@scope/pkg@file:./dir",
        "./dir",
        "file:lib.tzst",
        "./lib.tar.zst",
    ] {
        let edge = parse(spec).unwrap();
        assert!(edge.workspace());
        assert_eq!(edge.raw_spec, spec);
    }
}

// edge.js:751,758. Preserve the ordered fields before util.inspect.
#[test]
fn printable_conflict_at_root() {
    let a = Node::new("", json!({"name":"a","dependencies":{"b":"1.2.3"}})).unwrap();
    let mut edge = a.edges_out["b"].clone();
    edge.to = Some("/node_modules/b".into());
    let mut expected =
        json!({"name":"b","spec":"1.2.3","type":"prod","from":"","to":"/node_modules/b"});
    assert_eq!(
        edge.printable(&a, Some(""), None, false).to_string(),
        expected.to_string()
    );
    expected["peerConflicted"] = true.into();
    assert_eq!(
        edge.printable(&a, Some(""), None, true).to_string(),
        expected.to_string()
    );
}

// npm/cli 7acc3775 lib/node.js _loadDeps and #loadDepType read
// pm[name]?.optional and ad[name], including numeric properties.
// test/edge.js:231-268 covers the alternate range and empty fallback.
#[test]
fn numeric_dependency_names_can_index_peer_and_accept_metadata() {
    let package = json!({
        "peerDependencies":{"0":"1","1":"1","01":"1","2":"1"},
        "peerDependenciesMeta":[{"optional":true},{"optional":false}],
        "acceptDependencies":["2",""]
    });
    let node = Node::new("node_modules/plugin", package.clone()).unwrap();
    for (name, optional, alternate) in [
        ("0", true, Some("2")),
        ("1", false, Some("*")),
        ("01", false, None),
        ("2", false, None),
    ] {
        let edge = &node.edges_out[name];
        assert!(edge.peer());
        assert_eq!(edge.optional(), optional);
        assert_eq!(edge.accept(&node), alternate);
    }
    let mut malformed = package;
    malformed["acceptDependencies"][1] = json!(false);
    let error = Node::new("node_modules/plugin", malformed).unwrap_err();
    assert_eq!(error.code, "EINVALIDSPEC");
}

// npm 11.21.3 Node._loadDeps and #loadDepType enumerate array keys.
// optionalDedupe removes index 0 before validating the production spec.
#[test]
fn array_declarations_preserve_numeric_names_and_edge_precedence() {
    let package = json!({
        "dependencies":[false,"2"],
        "optionalDependencies":["3"],
        "devDependencies":{"2":"4"},
        "peerDependencies":["1","1","1","1"],
        "peerDependenciesMeta":[{},{},{},{"optional":true}]
    });
    let node = Node::new("", package.clone()).unwrap();
    let edges = &node.edges_out;
    let order = edges.keys().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(order, ["3", "1", "0", "2"]);
    assert_eq!(edges["0"].spec, "3");
    assert!(edges["0"].optional());
    assert_eq!(edges["1"].spec, "2");
    assert!(!edges["1"].peer());
    assert_eq!(edges["2"].spec, "4");
    assert!(edges["3"].peer() && edges["3"].optional());
    let mut malformed = package;
    malformed["dependencies"][1] = json!(false);
    assert_eq!(Node::new("", malformed).unwrap_err().code, "EINVALIDSPEC");
}
