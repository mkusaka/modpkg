//! Detached constructor and connected graph cases from Arborist test/node.js.
use super::*;
use crate::{Arborist, Shrinkwrap};
use serde_json::json;

fn graph(packages: Value) -> Result<Tree, Error> {
    let data = json!({"lockfileVersion":3,"packages":packages});
    Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(data)?, None)
}

fn root(package: Value) -> Node {
    let mut node = Node::new("", package).unwrap();
    node.load_root_overrides().unwrap();
    node
}

fn conflicting_package() -> Value {
    json!({"name":"foo","dependencies":{"bar":"^1"},"overrides":{"bar":{".":"2.0.0"}}})
}

#[test]
fn no_overrides() {
    assert!(!root(json!({"name":"foo"})).has_overrides());
}

#[test]
fn empty_overrides() {
    let pkg = json!({"name":"foo","overrides":{}});
    assert!(!root(pkg.clone()).has_overrides());
    let tree = graph(json!({"":pkg})).unwrap();
    assert!(!tree.root().unwrap().has_overrides());
}

#[test]
fn load_before_validation() {
    let node = root(conflicting_package());
    assert!(node.has_overrides());
    assert_eq!(node.edges_out["bar"].spec, "2.0.0");
    assert_eq!(node.edges_out["bar"].raw_spec, "^1");
}

const BAR: &str = "node_modules/bar";
const BAZ: &str = "node_modules/bar/node_modules/baz";
const BUZZ: &str = "node_modules/bar/node_modules/baz/node_modules/buzz";

fn transitive(version: &str, spec: &str) -> Tree {
    graph(json!({
        "":{"name":"foo","dependencies":{"bar":"^1"},"overrides":{"baz":spec}},
        (BAR):{"version":"1.0.0","dependencies":{"baz":"2.0.0"}},
        (BAZ):{"version":version,"dependencies":{"buzz":"1.0.0"}},
        (BUZZ):{"version":"1.0.0"}
    }))
    .unwrap()
}

fn check_overridden(tree: &Tree, expected: bool) {
    let at = |loc| tree.inventory.get(loc).unwrap();
    assert!(!tree.overridden(at(BAR)));
    assert_eq!(tree.overridden(at(BAZ)), expected);
    assert!(!tree.overridden(at(BUZZ)));
    let matches = tree.query_selector_all(":overridden", "").unwrap();
    assert_eq!(matches.len(), if expected { 1 } else { 0 });
    if expected {
        assert_eq!(matches[0].node.location, BAZ);
    }
}

#[test]
fn specific_node_overridden() {
    check_overridden(&transitive("1.0.0", "1.0.0"), true);
}

#[test]
fn mismatched_version_is_not_overridden() {
    check_overridden(&transitive("3.0.0", "1.0.0"), false);
    // A matching range does not make the override value equal to the version.
    check_overridden(&transitive("1.0.0", "^1.0.0"), false);
}

#[test]
fn equal_source_rule_is_not_an_override() {
    fn context() -> Context {
        let mut rules = OverrideSet::new(&json!({"foo":"bar"})).unwrap();
        let rule = &mut rules.rules[OverrideSet::ROOT];
        rule.name = "test-package".into();
        rule.value = "1.0.0".into();
        Context {
            rules: std::sync::Arc::new(rules),
            id: OverrideSet::ROOT,
        }
    }
    let pkg = json!({"name":"test-package","version":"1.0.0"});
    let node = Node::new("test-package", pkg).unwrap();
    let source = context();
    let equal = context();
    assert!(!std::sync::Arc::ptr_eq(&source.rules, &equal.rules));
    assert_eq!(source, equal);
    assert!(!equal.applies_to(&node.name, node.version(), &source));
}

#[test]
fn assert_only_direct_conflicts() {
    let pkg = json!({"name":"foo","dependencies":{"bar":"1.x"},"overrides":{"bar":"2.x"}});
    let conflict = root(pkg.clone());
    let error = conflict.assert_root_overrides().unwrap_err();
    assert_eq!(error.code, "EOVERRIDE");
    let mut child = Node::new(BAR, json!({"version":"1.x"})).unwrap();
    child.inherit_overrides(&conflict, &conflict).unwrap();
    child.assert_root_overrides().unwrap();
    let live = graph(json!({"":pkg,(BAR):{"version":"1.x"}}));
    assert_eq!(live.unwrap_err(), error);
    let pkg = json!({"name":"foo","dependencies":{"bar":"1.x"},"overrides":{"baz":"2.x"}});
    let safe = root(pkg);
    safe.assert_root_overrides().unwrap();
}

#[test]
fn propagate_to_child_and_edge() {
    let parent = root(conflicting_package());
    let mut child = Node::new(BAR, json!({"version":"1.0.0"})).unwrap();
    child.inherit_overrides(&parent, &parent).unwrap();
    assert!(parent.has_overrides());
    assert!(parent.edges_out["bar"].override_key.is_some());
    assert!(child.has_overrides());
    assert_eq!(child.override_context.unwrap().rule().value, "2.0.0");
}

#[test]
fn attaching_a_provider_replaces_overrides() {
    let mut tree = graph(json!({
        "":{"name":"root","version":"1.0.0","dependencies":{"foo":"^1.0.0"},
            "overrides":{"bar":"^2.0.0"}}
    }))
    .unwrap();
    let pkg = json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"^1.0.0"}});
    let foo = Node::new("node_modules/foo", pkg).unwrap();
    let bar = Node::new(BAR, json!({"version":"2.0.0"})).unwrap();
    assert!(tree.root().unwrap().has_overrides());
    assert!(!foo.has_overrides());
    assert!(!bar.has_overrides());
    assert!(!tree.edge_valid(&tree.root().unwrap().edges_out["foo"]));
    assert!(!tree.edge_valid(&foo.edges_out["bar"]));
    tree.inventory.add(bar);
    tree.reload_edges().unwrap();
    assert!(!tree.inventory.get(BAR).unwrap().has_overrides());
    assert!(!tree.edge_valid(&foo.edges_out["bar"]));
    tree.inventory.add(foo);
    tree.reload_edges().unwrap();
    let foo = tree.inventory.get("node_modules/foo").unwrap();
    assert!(foo.has_overrides());
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["foo"]));
    assert!(tree.inventory.get(BAR).unwrap().has_overrides());
    assert!(tree.edge_valid(&foo.edges_out["bar"]));
    tree.inventory.delete("node_modules/foo");
    tree.reload_edges().unwrap();
    assert!(!tree.inventory.get(BAR).unwrap().has_overrides());
}

#[test]
fn replacement_requires_equivalent_overrides() {
    let mut tree = graph(json!({"":{},"node_modules/bar":{"version":"1.0.0"}})).unwrap();
    let original = root(conflicting_package());
    let equal = root(conflicting_package());
    let mut detached = Node::new("", conflicting_package()).unwrap();
    tree.inventory.add(original.clone());
    assert!(tree.can_replace_with("", &equal, &[]));
    assert!(!tree.can_replace_with("", &detached, &[]));
    detached.override_context = original.override_context;
    assert!(tree.can_replace_with("", &detached, &[]));
}

fn consumer(name: &str, overrides: Value) -> Node {
    root(json!({"name":"root","dependencies":{(name):"*"},"overrides":overrides}))
}

#[test]
fn recalculate_after_removal() {
    let common = consumer("nodeA", json!({"foo":"1.0.0"}));
    let specific = consumer("nodeA", json!({"foo":"1.0.0","bar":"2.0.0"}));
    let mut node = Node::new("nodeA", json!({"name":"nodeA"})).unwrap();
    let update = node.inherit_overrides(&common, &common).unwrap();
    assert_eq!(update, OverrideUpdate::Changed);
    assert_eq!(node.override_context, common.override_context);
    let remaining = [&common, &specific];
    let changed = node.remove_override_source(&common, &common, &remaining);
    assert!(changed.unwrap());
    // The two independently created arenas have no common ancestor.
    // npm clears the old context rather than keeping its stale rules.
    assert_ne!(node.override_context, common.override_context);
    assert!(!node.has_overrides());
}

#[test]
fn conflict_on_add() {
    let first = consumer("conflict-node", json!({"bat":"1.2.0"}));
    let second = consumer("conflict-node", json!({"bat@3.0.0":"1.2.0"}));
    let mut node = Node::new("conflict-node", json!({})).unwrap();
    let update = node.inherit_overrides(&first, &first).unwrap();
    assert_eq!(update, OverrideUpdate::Changed);
    let update = node.inherit_overrides(&first, &first).unwrap();
    assert_eq!(update, OverrideUpdate::Unchanged);
    let update = node.inherit_overrides(&first, &second).unwrap();
    assert_eq!(update, OverrideUpdate::Conflict);
    assert_eq!(node.override_context, first.override_context);
}

#[test]
fn references_and_reload_preserve_direct_checks() {
    let mut tree = graph(json!({
        "":{"dependencies":{"foo":"^1.0.0"},"overrides":{"foo":"$foo"}},
        "node_modules/foo":{"version":"1.0.0"}
    }))
    .unwrap();
    assert!(tree.root().unwrap().has_overrides());
    let mut pkg = tree.root().unwrap().package.clone();
    pkg["overrides"] = json!({});
    tree.inventory.add(Node::new("", pkg).unwrap());
    tree.reload_edges().unwrap();
    for (_, node) in tree.inventory.iter() {
        assert!(!node.has_overrides());
    }
    let missing = graph(json!({
        "":{"dependencies":{"foo":"^1.0.0"},"overrides":{"foo":"$missing"}}
    }));
    assert_eq!(missing.unwrap_err().code, "EOVERRIDE");
}

// npm/cli test/node.js:17. Supply the rules separately from the manifest,
// as the Node constructor does for a pre-existing override context.
#[test]
fn lone_root_with_supplied_overrides() {
    use crate::node::detached::DetachedNode;
    use std::sync::Arc;

    let path = Path::new("/home/user/projects/root");
    let detached = DetachedNode::new(Some(path), Some(path), json!({"name":"root"})).unwrap();
    assert_eq!(detached.path(), Some(path));
    assert!(!detached.is_dummy());
    // test/node.js:43, "just a lone root node". Compare constructor state
    // before the tree computes reachability and resets dependency flags.
    let flags = detached.initial_flags();
    assert!(flags.dev);
    assert!(flags.dev_optional);
    assert!(flags.extraneous);
    assert!(flags.optional);
    assert!(flags.peer);
    assert_eq!(detached.realpath(), Some(path));
    assert!(detached.source_reference().is_none());
    assert!(detached.query_context.is_empty());
    let options = detached.options();
    assert!(!options.install_links);
    assert!(!options.is_in_store);
    assert!(!options.legacy_peer_deps);
    assert!(options.npm_extension_applied.is_none());
    assert!(options.package_extensions_applied.is_none());
    assert!(options.patched.is_none());

    let supplied = Context::root(&json!({"overrides":{"foo":"1"}}))
        .unwrap()
        .unwrap();
    let mut node = detached.node().clone();
    node.install_context(Some(supplied.clone()), None).unwrap();
    let mut tree = graph(json!({"":{}})).unwrap();
    tree.inventory.add(node);
    let root = tree.root().unwrap();
    assert_eq!(tree.node_depth("", false), Some(0));
    assert!(root.is_top());
    assert!(root.target.is_none());
    let context = root.override_context.as_ref().unwrap();
    assert!(Arc::ptr_eq(&context.rules, &supplied.rules));
    assert_eq!(context.id, supplied.id);
    assert!(context.rule().parent.is_none());
    assert_eq!(context.rule().children.len(), 1);
    let child = context.rules.rule(context.rule().children["foo"]);
    assert_eq!(child.key, "foo");
    assert_eq!(child.name, "foo");
    assert_eq!(child.key_spec, "*");
    assert_eq!(child.value, "1");
    assert_eq!(child.parent, Some(context.id));
    assert!(child.children.is_empty());
    assert_eq!(tree.inventory.iter().len(), 1);
    assert!(tree.inventory.has(root));
    assert!(std::ptr::eq(tree.inventory.get("").unwrap(), root));
    assert!(tree.links_in("").is_empty());
    assert!(!tree.legacy_peer_deps);
    // The snapshot's children, fsChildren and tops are separate sets.
    for (loc, item) in tree.inventory.iter() {
        assert!(tree.parent_of(loc).is_none());
        assert!(tree.fs_parent_of(loc).is_none());
        assert!(!item.is_top() || std::ptr::eq(item, root));
    }
    assert_eq!(root.name, "root");
    assert!(root.location.is_empty());
    assert!(root.edges_out.is_empty());
    assert!(root.edges_in.is_empty());
    assert!(root.errors.is_empty());
    assert!(!root.inert());
    assert!(root.package_integrity().is_none());
    assert!(root.resolved_from(path).is_none());
}

// npm/cli 7acc3775 test/override-set.js "child rules take priority"
// and "version specs work". The first matching rule wins in Object.entries
// order, including canonical array indices but excluding the u32 sentinel.
#[test]
fn numeric_package_rules_take_javascript_key_order_at_each_depth() {
    for (name, expected) in [
        ("1", "3.0.0"),
        ("01", "2.0.0"),
        ("4294967294", "3.0.0"),
        ("4294967295", "2.0.0"),
    ] {
        let range = format!("{name}@^1");
        let entries = json!({(range):"2.0.0",(name):"3.0.0"});
        for nested in [false, true] {
            let mut overrides = entries.clone();
            if nested {
                overrides = json!({"parent":entries});
            }
            let rules = OverrideSet::new(&overrides).unwrap();
            let source = if nested {
                rules.get_edge_rule(OverrideSet::ROOT, "parent", "1")
            } else {
                OverrideSet::ROOT
            };
            let winner = rules.get_edge_rule(source, name, "1");
            assert_eq!(rules.rule(winner).value, expected, "{name} nested={nested}");
        }
    }
}

// npm/cli 7acc3775 test/node.js "skips loading when overrides are
// empty" and @npmcli/package-json/lib/normalize.js syncSteps.
// Only the constructed node is normalized. Keep the original lock intact.
#[test]
fn discard_empty_or_invalid_override_fields_before_placement() {
    for invalid in [
        json!({}),
        json!([]),
        json!(["foo"]),
        json!("1"),
        json!(false),
        Value::Null,
    ] {
        let tree = graph(json!({
            "":{"dependencies":{"a":"1"},"overrides":invalid},
            "node_modules/a":{"version":"1.0.0","overrides":invalid}
        }))
        .unwrap();
        let original = tree.loaded_lock_snapshot().unwrap();
        for slot in ["", "node_modules/a"] {
            let node = tree.inventory.get(slot).unwrap();
            assert!(node.package.get("overrides").is_none());
            assert!(!node.has_overrides());
            assert_eq!(original.packages[slot].get("overrides"), Some(&invalid));
        }
    }
    let node = root(conflicting_package());
    assert_eq!(node.package["overrides"]["bar"]["."], "2.0.0");
    assert!(node.has_overrides());
}

// npm/cli 7acc3775 #loadPeerSet. An empty override map must not
// disable hoisting a consumer of a conflicting transitive peer.
#[test]
fn empty_override_metadata_does_not_change_peer_placement() {
    let pkg = json!({"dependencies":{"a":"1"},"overrides":{}});
    let tree = Arborist::build_ideal_tree(pkg, |edge| {
        let mut manifest = json!({"name":edge.name,"version":format!("{}.0.0",edge.spec)});
        match edge.name.as_str() {
            "a" => {
                manifest["dependencies"] = json!({"j":"1"});
                manifest["peerDependencies"] = json!({"k":"2"});
            }
            "j" => manifest["peerDependencies"] = json!({"k":"1"}),
            "k" => {}
            _ => panic!("{edge:?}"),
        }
        Ok(manifest)
    })
    .unwrap();
    let plugin = tree.inventory.get("node_modules/j").unwrap();
    assert_eq!(plugin.edges_out["k"].to.as_deref(), Some("node_modules/k"));
    assert_eq!(
        tree.inventory.get("node_modules/k").unwrap().version(),
        "2.0.0"
    );
}

// npm/cli 7acc3775 test/node.js "updateOverridesEdgeInRemoved calls
// recalculateOutEdgesOverrides when new override set exists". Exercise
// both sides with observable requests instead of spying on the method.
#[test]
fn removing_the_last_override_defers_outgoing_edge_recalculation() {
    let original = consumer("a", json!({"child":"2"}));
    let replacement = consumer("a", json!({"child":"3"}));
    let unrelated = consumer("a", json!({"other":"4"}));
    let pkg = json!({"name":"a","dependencies":{"child":"1"}});
    let mut node = Node::new("node_modules/a", pkg).unwrap();
    node.inherit_overrides(&original, &original).unwrap();
    assert_eq!(node.edges_out["child"].spec, "2");

    let changed = node.remove_override_source(&original, &original, &[&replacement]);
    assert!(changed.unwrap());
    assert!(node.has_overrides());
    assert_eq!(node.edges_out["child"].spec, "3");
    let changed = node.remove_override_source(&replacement, &replacement, &[]);
    assert!(changed.unwrap());
    assert!(!node.has_overrides());
    assert_eq!(node.edges_out["child"].spec, "3");
    assert_eq!(node.edges_out["child"].raw_spec, "1");

    node.inherit_overrides(&unrelated, &unrelated).unwrap();
    assert_eq!(node.edges_out["child"].spec, "1");
    assert!(node.edges_out["child"].override_key.is_none());
}

// npm/cli 7acc3775 lib/node.js overridden considers only incoming
// edges still attached to this package. A matching rule and version
// at the old location cannot override a detached provider.
#[test]
fn overridden_requires_the_live_incoming_binding() {
    let mut tree = transitive("1.0.0", "1.0.0");
    check_overridden(&tree, true);
    tree.inventory.nodes[BAR].edges_out["baz"].to = None;
    check_overridden(&tree, false);
    tree.inventory.nodes[BAR].edges_out["baz"].to = Some(BAZ.into());
    check_overridden(&tree, true);
}

// npm/cli 7acc3775 test/node.js "node.overridden is false when an override
// does not match the node version", extended to Link.version changes.
#[test]
fn linked_override_tracks_the_current_target_version_without_rebinding() {
    let mut tree = graph(json!({
        "":{"name":"foo","dependencies":{"bar":"^1"},"overrides":{"baz":"1.0.0"}},
        (BAR):{"version":"1.0.0","dependencies":{"baz":"2.0.0"}},
        (BAZ):{"link":true,"resolved":"lib"},
        "lib":{"name":"baz","version":"1.0.0"}
    }))
    .unwrap();
    for (release, expected) in [("1.0.0", true), ("2.0.0", false), ("1.0.0", true)] {
        tree.inventory.nodes["lib"].package["version"] = json!(release);
        assert_eq!(tree.overridden(tree.inventory.get(BAZ).unwrap()), expected);
        let items = tree.query_selector_all(":overridden", "").unwrap();
        assert_eq!(items.len(), usize::from(expected));
    }
}
