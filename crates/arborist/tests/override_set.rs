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

#[test]
fn child_rule_matching_uses_raw_alias_git_and_local_specs() {
    let rules = OverrideSet::new(&json!({
        "foo":{"bar":"$bar"},
        "baz@^1.0.0":{"buzz@^1.0.0":"$buzz"}
    }))
    .unwrap();
    let foo = rules.get_edge_rule(0, "foo", "^1.0.0");
    let baz = rules.get_edge_rule(0, "baz", "^1.0.0");
    for spec in [
        "1.0.0",
        "file:../bar",
        "file:../bar.tgz",
        "npm:bar2@^1.0.0",
        "github:foo/bar",
    ] {
        assert_eq!(
            rules.rule(rules.get_edge_rule(foo, "bar", spec)).value,
            "$bar"
        );
    }
    for spec in [
        "1.0.0",
        "file:../buzz",
        "file:../buzz.tgz",
        "npm:buzz2@^1.0.0",
        "github:baz/buzz#semver:^1.0.0",
        "latest",
    ] {
        assert_eq!(
            rules.rule(rules.get_edge_rule(baz, "buzz", spec)).value,
            "$buzz"
        );
    }
    for spec in [
        "npm:buzz2@^2.0.0",
        "github:baz/buzz#semver:^2.0.0",
        "github:baz/buzz",
    ] {
        assert_eq!(rules.get_edge_rule(baz, "buzz", spec), baz);
    }
}

#[test]
fn empty_or_omitted_rule_is_wildcard() {
    let set = OverrideSet::new(&json!({"foo":{".":""},"bar":{}})).unwrap();
    for name in ["foo", "bar"] {
        assert_eq!(set.rule(set.get_edge_rule(0, name, "^1")).value, "*");
    }
}

#[test]
fn conflicts_require_disjoint_ranges_for_the_same_key() {
    for (left, right, want) in [
        ("^4", "^4.17", false),
        ("^4.0.0", "4.17.0", false),
        ("1.x", "4.x", true),
        ("4.17.21", "4.17.21", false),
        ("4", "5", true),
        ("$ref1", "$ref2", false),
        ("$ref1", "4.17.21", false),
        ("github:user/repo", "file:./local", false),
    ] {
        let set = OverrideSet::new(&json!({"a":{"lodash":left},"b":{"lodash":right}})).unwrap();
        let children = &set.rule(0).children;
        assert_eq!(
            set.have_conflicting_rules(children["a"], children["b"]),
            want
        );
    }
}

#[test]
fn incompatible_sibling_overrides_nest_the_conflicting_provider() {
    let root = json!({"dependencies":{"foo":"1","bar":"1"},"overrides":{"foo":{"shared":"1"},"bar":{"shared":"2"}}});
    let tree = Arborist::build_ideal_tree(root, |edge| {
        Ok(match edge.name.as_str() {
            "foo" | "bar" => {
                json!({"name":edge.name,"version":"1.0.0","dependencies":{"shared":"*"}})
            }
            "shared" => json!({"name":"shared","version":format!("{}.0.0",edge.spec)}),
            _ => panic!("unexpected dependency"),
        })
    })
    .unwrap();
    for (name, version) in [("foo", "1.0.0"), ("bar", "2.0.0")] {
        let edge = &tree
            .inventory
            .get(&format!("node_modules/{name}"))
            .unwrap()
            .edges_out["shared"];
        assert_eq!(edge.raw_spec, "*");
        assert!(tree.edge_valid(edge));
        assert_eq!(
            tree.inventory
                .get(edge.to.as_deref().unwrap())
                .unwrap()
                .version
                .as_deref(),
            Some(version)
        );
    }
}

#[test]
fn unresolved_reference_is_an_override_error() {
    let root = json!({"dependencies":{"a":"1"},"overrides":{"a":{"b":"$missing"}}});
    let err = Arborist::build_ideal_tree(root, |_| {
        Ok(json!({"name":"a","version":"1.0.0","dependencies":{"b":"1"}}))
    })
    .unwrap_err();
    assert_eq!(err.code, "EOVERRIDE");
    assert_eq!(err.message, "Unable to resolve reference $missing");
}

#[test]
fn distinct_packages_do_not_conflict() {
    for (left, right, version) in [
        ("foo", "bar", "1.0.0"),
        (
            "@vaadin/react-components",
            "@vaadin/react-components-pro",
            "24.9.2",
        ),
    ] {
        let rules = OverrideSet::new(&json!({"a":{(left):version},"b":{(right):version}})).unwrap();
        let children = &rules.rule(0).children;
        assert!(!rules.have_conflicting_rules(children["a"], children["b"]));
        assert_eq!(
            rules.find_specific_override_set(children["a"], children["b"]),
            Some(0)
        );
    }
}

// npm/cli 7acc3775 lib/override-set.js constructor and test/override-set.js
// "directory specs work" / "file specs work", with local specs on the key.
#[test]
fn local_override_keys_use_the_normalized_unnamed_spec() {
    let set = OverrideSet::new(&json!({
        "foo@file:./foo":{"child":"1"},
        "bar@file:./bar.tgz":{".":"file:other.tgz"}
    }))
    .unwrap();
    let root = set.rule(0);
    let foo = set.rule(root.children["foo@file:./foo"]);
    assert_eq!(foo.key_spec, "file:foo");
    assert_eq!(foo.value, "file:foo");
    let bar = set.rule(root.children["bar@file:./bar.tgz"]);
    assert_eq!(bar.key_spec, "file:bar.tgz");
    assert_eq!(bar.value, "file:other.tgz");
}

// npm/cli 7acc3775 test/node.js "skips loading when overrides are empty"
// and @npmcli/package-json normalize.js syncSteps("overrides").
#[test]
fn normalized_root_overrides_require_a_nonempty_object() {
    use modpkg_arborist::{Node, Shrinkwrap};

    for overrides in [
        json!(null),
        json!({}),
        json!([]),
        json!(true),
        json!(42),
        json!(""),
        json!("1"),
        json!(["1"]),
    ] {
        let pkg = json!({"name":"root","dependencies":{"foo":"1"},"overrides":overrides});
        let mut root = Node::new("", pkg.clone()).unwrap();
        root.load_root_overrides().unwrap();
        assert!(!root.has_overrides());
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":pkg,"node_modules/foo":{"version":"1.0.0"}}
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let node = tree.root().unwrap();
        assert!(!node.has_overrides());
        assert!(tree.edge_valid(&node.edges_out["foo"]));
    }
    let pkg = json!({"name":"root","overrides":{"foo":null}});
    let mut root = Node::new("", pkg).unwrap();
    assert_eq!(root.load_root_overrides().unwrap_err().code, "EOVERRIDE");
}

// npm/cli 7acc3775 edge.js #calculateReferentialOverrideSpec, checked
// with npm 11.21.3 Node and Edge.spec. Canonical indices work on both
// the project and fallback package. Leading zeroes are not indices.
#[test]
fn numeric_override_references_use_the_same_keys_as_dependency_edges() {
    use modpkg_arborist::Shrinkwrap;

    for field in [
        "devDependencies",
        "optionalDependencies",
        "dependencies",
        "peerDependencies",
    ] {
        let requests = if field == "dependencies" {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        for owner in ["", "node_modules/parent"] {
            for reference in ["$0", "$00"] {
                let mut packages = json!({
                    "":{"name":"root",(requests):{"parent":"1"},"overrides":{"child":reference}},
                    "node_modules/parent":{"version":"1.0.0",(requests):{"child":"1"}},
                    "node_modules/child":{"version":"2.0.0"},
                    "node_modules/0":{"version":"2.0.0"}
                });
                packages[owner][field] = json!(["2"]);
                let data = json!({"lockfileVersion":3,"packages":packages});
                let lock = Shrinkwrap::from_json(data).unwrap();
                let result = Arborist::load_from_shrinkwrap(lock, None);
                if reference == "$00" {
                    assert_eq!(result.unwrap_err().code, "EOVERRIDE");
                    continue;
                }
                let tree = result.unwrap();
                let parent = tree.inventory.get("node_modules/parent").unwrap();
                let edge = &parent.edges_out["child"];
                assert_eq!(edge.raw_spec, "1");
                assert_eq!(edge.spec, "2");
                assert!(tree.edge_valid(edge));
            }
        }
    }
}

// npm/cli 7acc3775 lib/override-set.js constructor, extending
// test/override-set.js "coerces empty string to *". npm 11.21.3
// keeps the qualified parent rule and applies its child to b.
#[test]
fn falsy_dot_values_keep_the_key_range_and_nested_rules() {
    use modpkg_arborist::Shrinkwrap;

    for value in [json!(false), json!(0), json!(null), json!("")] {
        let overrides = json!({"a@^1":{".":value,"b":"2"}});
        let rules = OverrideSet::new(&overrides).unwrap();
        let a = rules.get_edge_rule(0, "a", "^1");
        let expected = if value == "" { "*" } else { "^1" };
        assert_eq!(rules.rule(a).value, expected);
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"a":"^1"},"overrides":overrides},
            "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}},
            "node_modules/b":{"version":"2.0.0"}
        }}))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        assert_eq!(tree.root().unwrap().edges_out["a"].spec, "^1");
        let owner = tree.inventory.get("node_modules/a").unwrap();
        assert_eq!(owner.edges_out["b"].spec, "2");
    }
}

// npm 11.21.3 reads no properties from boxed boolean/number children.
// A null child is distinct from a null dot field and still errors.
#[test]
fn scalar_children_inherit_the_named_rule_range() {
    for value in [json!(false), json!(true), json!(0), json!(1)] {
        let rules = OverrideSet::new(&json!({"a@^1":value})).unwrap();
        let a = rules.get_edge_rule(0, "a", "1");
        assert_eq!(rules.rule(a).value, "^1");
        assert!(rules.rule(a).children.is_empty());
    }
    assert!(OverrideSet::new(&json!({"a@^1":null})).is_err());
}

// npm/cli 7acc3775 lib/override-set.js getEdgeRule, extending
// test/override-set.js "alias specs work" and "git specs work".
// npm 11.21.3 loadVirtual reports "Invalid comparator: latest" only
// when a matching edge actually invokes semver.intersects.
#[test]
fn override_comparator_errors_follow_the_raw_dependency_kind() {
    use modpkg_arborist::{Node, Shrinkwrap};

    for (spec, invalid) in [
        ("1", true),
        ("npm:b@^1", true),
        ("github:x/y#semver:^1", true),
        ("github:x/y#main", false),
        ("latest", false),
        ("file:lib", false),
    ] {
        let project = json!({
            "name":"root","dependencies":{"a":spec},"overrides":{"a@latest":spec}
        });
        let mut root = Node::new("", project).unwrap();
        let detached = root.load_root_overrides();
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"host":"1"},"overrides":{"a@latest":spec}},
            "node_modules/host":{"version":"1.0.0","dependencies":{"a":spec}}
        }}))
        .unwrap();
        let attached = Arborist::load_from_shrinkwrap(lock, None).map(|_| ());
        for result in [detached, attached] {
            if invalid {
                let error = result.unwrap_err();
                assert_eq!(error.message, "Invalid comparator: latest", "{spec}");
            } else {
                result.unwrap();
            }
        }
    }
}

// npm/cli 7acc3775 test/override-set.js "no conflict when rules are
// equal". npm 11.21.3 skips a common rule across independent trees,
// including an unsatisfiable range that cannot intersect itself.
#[test]
fn shared_empty_ranges_do_not_conflict_across_equivalent_trees() {
    for range in ["<0.0.0-0", ">3 <1"] {
        let left = OverrideSet::new(&json!({"a":"1","b":"2","foo":range})).unwrap();
        let right = OverrideSet::new(&json!({"foo":range,"b":"2","a":"1"})).unwrap();
        let a = left.rule(0).children["a"];
        let b = right.rule(0).children["b"];
        assert!(!left.conflicts_with(a, &right, b));
        assert_eq!(left.find_common_ancestor(a, &right, b), Some(0));

        let other = OverrideSet::new(&json!({"a":"1","b":"2","foo":range,"c":"3"})).unwrap();
        let b = other.rule(0).children["b"];
        assert!(left.conflicts_with(a, &other, b));
    }
}

// npm/cli 7acc3775 override-set.js constructor uses Object.entries
// below each named rule. npm 11.21.3 loadVirtual applies index "0"
// as either a replacement or the parent of a further nested rule.
#[test]
fn array_children_apply_to_numeric_package_names() {
    use modpkg_arborist::Shrinkwrap;

    for (rules, zero_spec, b_spec) in [
        (json!([]), "1", "1"),
        (json!(["2"]), "2", "1"),
        (json!([{"b":"2"}]), "1", "2"),
    ] {
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"a":"^1"},"overrides":{"a@^1":rules}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"0":"1"}},
            "node_modules/0":{"version":"1.0.0","dependencies":{"b":"1"}},
            "node_modules/b":{"version":"2.0.0"}
        }}))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let a = tree.inventory.get("node_modules/a").unwrap();
        let zero = tree.inventory.get("node_modules/0").unwrap();
        assert_eq!(a.edges_out["0"].spec, zero_spec);
        assert_eq!(zero.edges_out["b"].spec, b_spec);
    }
    assert!(OverrideSet::new(&json!({"a@^1":[null]})).is_err());
}

// npm/cli 7acc3775 edge.js #calculateReferentialOverrideSpec uses a
// property lookup even on strings. npm 11.21.3 loadVirtual resolves
// $0 on the root first and then on the requesting package.
#[test]
fn virtual_override_references_index_string_declarations() {
    use modpkg_arborist::Shrinkwrap;

    for field in [
        "devDependencies",
        "optionalDependencies",
        "dependencies",
        "peerDependencies",
    ] {
        let deps = if field == "dependencies" {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        for owner in ["", "node_modules/parent"] {
            let mut packages = json!({
                "":{"name":"root",(deps):{"parent":"1"},"overrides":{"child":"$0"}},
                "node_modules/parent":{"version":"1.0.0",(deps):{"child":"1"}},
                "node_modules/child":{"version":"2.0.0"},
                "node_modules/0":{"version":"2.0.0"}
            });
            packages[owner][field] = json!("23");
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = Arborist::new(".").load_inspection_tree(lock, None).unwrap();
            let parent = tree.inventory.get("node_modules/parent").unwrap();
            assert_eq!(parent.edges_out["child"].spec, "2", "{field} {owner}");
            assert_eq!(tree.inventory.get(owner).unwrap().package[field], "23");
        }
    }
}

// npm/cli 7acc3775 lib/override-set.js getEdgeRule and
// test/dep-valid.js "invalid tag name". Only a matching, qualified
// rule needs to parse the request. Later rules cannot mask the error.
#[test]
fn qualified_override_reports_an_invalid_raw_request_before_matching_later_rules() {
    use modpkg_arborist::{Node, Shrinkwrap};

    for (rules, invalid) in [
        (json!({"a@^1":"1","a":"2"}), true),
        (json!({"a":"2","a@^1":"1"}), false),
        (json!({"other@^1":"1"}), false),
    ] {
        let project = json!({"dependencies":{"a":"bad tag"},"overrides":rules});
        let mut root = Node::new("", project).unwrap();
        let detached = root.load_root_overrides();
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"dependencies":{"host":"1"},"overrides":rules},
            "node_modules/host":{"version":"1.0.0","dependencies":{"a":"bad tag"}}
        }}))
        .unwrap();
        let attached = Arborist::load_from_shrinkwrap(lock, None).map(|_| ());
        for result in [detached, attached] {
            if invalid {
                let error = result.unwrap_err();
                assert_eq!(error.code, "EINVALIDTAGNAME");
                assert!(error.message.contains("a@bad tag"));
            } else {
                result.unwrap();
            }
        }
    }
}
