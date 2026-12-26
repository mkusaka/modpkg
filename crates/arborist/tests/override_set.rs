// Translations from workspaces/arborist/test/override-set.js and tree regressions.
use modpkg_arborist::{override_set::OverrideSet, Arborist};
use serde_json::json;

#[test]
fn throws_when_adding_a_child_rule_with_no_name() {
    let error = OverrideSet::new(&json!({"github:npm/cli":"1.0.0"})).unwrap_err();
    assert_eq!(error.message, "Override without name: github:npm/cli");
}

#[test]
fn loads_overrides() {
    for values in [
        json!({"a@1":{".":"1.0.2"},"b":{".":"1.0.0"},"c@1.0.1":{".":"1.0.2"}}),
        json!({"a@1":"1.0.2","b":"1.0.0","c@1.0.1":"1.0.2"}),
    ] {
        let set = OverrideSet::new(&values).unwrap();
        let root = set.rule(0);
        let a = root.children["a@1"];
        let b = root.children["b"];
        assert_eq!(set.get_edge_rule(0, "a", "^2.0.0"), 0);
        assert_eq!(set.get_edge_rule(0, "a", "^1.0.1"), a);
        assert_eq!(set.get_edge_rule(0, "b", "^1.1.0"), b);
        assert_eq!(
            set.get_edge_rule(0, "c", "^1.0.0"),
            root.children["c@1.0.1"]
        );
        assert_eq!(set.get_node_rule(0, "c", "1.0.0"), 0);
        assert_eq!(set.get_matching_rule(0, "a", "1.0.2"), Some(a));
        assert_eq!(set.get_matching_rule(0, "a", "2.0.0"), None);
        assert_eq!(set.get_node_rule(0, "a", "1.0.1"), a);
        assert_eq!(set.get_node_rule(0, "b", "1.1.1"), b);
        assert_eq!(set.get_node_rule(0, "a", "1.0.2"), a);
        assert_eq!(set.get_node_rule(0, "b", "1.0.0"), b);
    }
}

#[test]
fn nested_overrides_take_precedence() {
    let rules = OverrideSet::new(&json!({"foo":{"bar":{".":"2.0.0","baz":"3.0.0"},"baz":"2.0.0"}}))
        .unwrap();
    let foo = rules.get_edge_rule(0, "foo", "^1");
    let root = rules.ruleset(foo);
    assert_eq!(rules.rule(root["foo"]).value, "*");
    assert_eq!(rules.rule(root["bar"]).value, "2.0.0");
    assert_eq!(rules.rule(root["baz"]).value, "2.0.0");
    let bar = rules.get_edge_rule(foo, "bar", "^1.0.0");
    let nested = rules.ruleset(bar);
    for (key, expected) in [("baz", "3.0.0"), ("bar", "2.0.0"), ("foo", "*")] {
        assert_eq!(rules.rule(nested[key]).key_spec, "*");
        assert_eq!(rules.rule(nested[key]).value, expected);
    }
}

#[test]
fn compatible_siblings_return_common_ancestor() {
    let rules = OverrideSet::new(&json!({"react":"18.3.1","react-dom":"18.3.1"})).unwrap();
    let a = rules.rule(0).children["react"];
    let b = rules.rule(0).children["react-dom"];
    assert_eq!(rules.find_specific_override_set(a, b), Some(0));
    assert_eq!(rules.find_specific_override_set(b, a), Some(0));
}

#[test]
fn truly_conflicting_siblings() {
    let rules = OverrideSet::new(
        &json!({"foo":{".":"1.0.0","shared":"1.0.0"},"bar":{".":"2.0.0","shared":"99.0.0"}}),
    )
    .unwrap();
    assert_eq!(
        rules.find_specific_override_set(
            rules.rule(0).children["foo"],
            rules.rule(0).children["bar"]
        ),
        None
    );
}

#[test]
fn direct_override_conflict() {
    let err = Arborist::build_ideal_tree(
        json!({"dependencies":{"a":"1"},"overrides":{"a":"2"}}),
        |_| panic!("unexpected network access"),
    )
    .unwrap_err();
    assert_eq!(err.code, "EOVERRIDE");
    assert_eq!(
        err.message,
        "Override for a@1 conflicts with direct dependency"
    );
}

#[test]
fn reference_override_preserves_original_manifest_and_lock() {
    let root = json!({"dependencies":{"a":"1","ref":"2"},"overrides":{"a":{"b":"$ref"}}});
    let tree = Arborist::build_ideal_tree(root.clone(), |edge| {
        Ok(match edge.name.as_str() {
            "a" => json!({"name":"a","version":"1.0.0","dependencies":{"b":"1"}}),
            "ref" => json!({"name":"ref","version":"2.0.0"}),
            "b" => {
                assert_eq!(edge.raw_spec, "1");
                assert_eq!(edge.spec, "2");
                json!({"name":"b","version":"2.1.0"})
            }
            _ => panic!("unexpected request"),
        })
    })
    .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(lock["packages"]["node_modules/a"]["dependencies"]["b"], "1");
    assert_eq!(lock["packages"]["node_modules/b"]["version"], "2.1.0");
    let next = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |_| {
        panic!("unexpected registry access")
    })
    .unwrap();
    assert_eq!(next.lockfile_v3().unwrap(), lock);
}
