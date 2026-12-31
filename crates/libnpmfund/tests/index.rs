//! Translation of workspaces/libnpmfund/test/index.js.
use modpkg_arborist::{Arborist, Shrinkwrap};
use modpkg_libnpmfund::{is_valid_funding, normalize_funding, read_tree};
use serde_json::json;
#[test]
fn normalize() {
    assert_eq!(
        normalize_funding(&json!("http://example.com")),
        json!({"url":"http://example.com"})
    );
    assert_eq!(
        normalize_funding(&json!(["https://a",{"url":"http://b","type":"foo"}])),
        json!([{"url":"https://a"},{"url":"http://b","type":"foo"}])
    );
    assert_eq!(normalize_funding(&json!({})), json!({}));
    // npm/cli 7acc3775 normalizeFunding defaults only the outer value.
    for raw in [json!(""), json!(false), json!(0), json!(null)] {
        assert!(normalize_funding(&raw).is_null());
    }
    assert_eq!(
        normalize_funding(&json!(["", false, 0, null])),
        json!([{"url":""}, false, 0, null])
    );
}
#[test]
fn valid() {
    for item in [
        json!({"url":"http://example.com"}),
        json!("http://example.com"),
        json!({"type":"foo","url":"https://example.com"}),
        json!(["https://example.com",{"url":"https://example.com/2"},{"type":"foo","url":"https://example.com/1"}]),
    ] {
        assert!(is_valid_funding(&item));
    }
}
#[test]
fn invalid() {
    for item in [
        json!({"url":"ftp://example.com"}),
        json!({}),
        json!(""),
        json!(0),
        json!(100),
        json!({"foo":"not a valid funding obj"}),
        json!([{"url":"https://example.com/2"},0]),
        json!([["https://example.com"]]),
    ] {
        assert!(!is_valid_funding(&item));
    }
}
#[test]
fn tree_with_links() {
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","version":"1.0.0","dependencies":{"a":"file:./a"}},
        "node_modules/a":{"link":true,"resolved":"a"},
        "node_modules/b":{"link":true,"resolved":"b"},
        "node_modules/c":{"link":true,"resolved":"c"},
        "node_modules/d":{"link":true,"resolved":"d"},
        "a":{"name":"a","version":"1.0.0","funding":"http://example.com/a","dependencies":{"b":"file:../b","c":"file:../c"}},
        "b":{"name":"b","version":"1.0.0","funding":"http://example.com/b"},
        "c":{"name":"c","version":"1.0.0","funding":"http://example.com/c","dependencies":{"d":"file:../d"}},
        "d":{"name":"d","version":"1.0.0","funding":"http://example.com/d"}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    // npm/cli 7acc3775 workspaces/libnpmfund/test/index.js "countOnly
    // option" and "workspaces", including the filterSet.size > 0 guard.
    let count = |members: &[&str]| {
        let selected = members.iter().copied().collect();
        modpkg_libnpmfund::read_tree_with_options(&tree, None, true, Some(&selected)).unwrap()
    };
    assert_eq!(count(&[]), json!({"length":4}));
    assert_eq!(count(&["a", "c"]), json!({"length":2}));
    assert_eq!(count(&["missing"]), json!({"length":0}));
    assert_eq!(
        read_tree(&tree).unwrap(),
        json!({
            "name":"root","version":"1.0.0","length":4,"dependencies":{
                "a":{"funding":{"url":"http://example.com/a"},"version":"1.0.0","dependencies":{
                    "b":{"funding":{"url":"http://example.com/b"},"version":"1.0.0"},
                    "c":{"funding":{"url":"http://example.com/c"},"version":"1.0.0","dependencies":{
                        "d":{"funding":{"url":"http://example.com/d"},"version":"1.0.0"}
                    }}
                }}
            }
        })
    );
}

// Pinned npm/cli workspaces/libnpmfund/test/index.js:182-1267.
// cases.json preserves the input and expected output of each TAP assertion.
// Maps are ordered objects. JS undefined is null and RegExp is an opaque object.
fn insert_fixture(tree: &mut modpkg_arborist::Tree, location: &str, input: &serde_json::Value) {
    use modpkg_arborist::{Edge, EdgeType, Node};
    let mut node = Node::new(location, json!({})).unwrap();
    node.name = input["name"].as_str().unwrap_or_default().to_owned();
    node.package = input["package"].clone();
    node.version = node.package["version"].as_str().map(str::to_owned);
    if let Some(edges) = input["edgesOut"].as_object() {
        for (name, edge) in edges {
            let to = edge.get("to").map(|child| {
                let path = format!("{location}/node_modules/{name}");
                insert_fixture(tree, &path, child);
                path
            });
            node.edges_out.insert(
                name.clone(),
                Edge {
                    to,
                    from: location.into(),
                    name: name.clone(),
                    spec: "*".into(),
                    raw_spec: "*".into(),
                    override_key: None,
                    kind: EdgeType::Prod,
                },
            );
        }
    }
    tree.inventory.add(node);
}

// npm/cli 7acc3775 workspaces/libnpmfund/test/index.js "single item tree",
// with readTree's independent version checks on the root and dependency.
#[test]
fn empty_versions_are_omitted_from_funding_records() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let input = json!({
        "package":{"name":"root","version":""},
        "edgesOut":{"child":{"to":{
            "package":{"name":"child","version":"","funding":"https://example.com"}
        }}}
    });
    insert_fixture(&mut tree, "", &input);
    let info = read_tree(&tree).unwrap();
    assert_eq!(info["length"], 1);
    assert!(info.get("version").is_none());
    let child = &info["dependencies"]["child"];
    assert_eq!(child["funding"]["url"], "https://example.com");
    assert!(child.get("version").is_none());
}

// npm/cli 7acc3775 workspaces/libnpmfund/test/index.js "duplicate
// items along the tree": tracked coerces versions, readTree does not.
#[test]
fn funding_versions_are_strings_only_for_duplicate_detection() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let child = |version: serde_json::Value| {
        json!({"to":{"package":{
            "name":"demo","version":version,"funding":"https://example.test/demo"
        }}})
    };
    let input = json!({
        "package":{"name":"root","version":42},
        "edgesOut":{"a":child(json!(1)),"b":child(json!("1")),"c":child(json!(2))}
    });
    insert_fixture(&mut tree, "", &input);
    let info = read_tree(&tree).unwrap();
    assert_eq!(info["length"], 2);
    assert_eq!(info["version"], 42);
    assert_eq!(info["dependencies"]["demo"]["version"], 2);
    let count = modpkg_libnpmfund::read_tree_with_options(&tree, None, true, None).unwrap();
    assert_eq!(count, json!({"length":2}));
}

// npm/cli 7acc3775 workspaces/libnpmfund/lib/index.js retrieveDependencies
// promotes transitive funding through Object.assign before enumeration.
#[test]
fn numeric_funding_names_sort_after_promotion_but_before_other_keys() {
    let child = |name: &str| {
        json!({"to":{"package":{"name":name,"funding":"https://example.test/demo"}}})
    };
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let input = json!({
        "package":{"name":"root"},
        "edgesOut":{
            "a":child("z"),"b":child("10"),
            "c":{"to":{"package":{"name":"carrier"},"edgesOut":{
                "a":child("3"),"b":child("1"),"c":child("x")
            }}},
            "d":child("02"),"e":child("2")
        }
    });
    insert_fixture(&mut tree, "", &input);
    let info = read_tree(&tree).unwrap();
    assert_eq!(info["length"], 7);
    let deps = info["dependencies"].as_object().unwrap();
    let keys: Vec<_> = deps.keys().map(String::as_str).collect();
    assert_eq!(keys, ["1", "2", "3", "10", "z", "02", "x"]);
}

// npm/cli 7acc3775 workspaces/libnpmfund/test/index.js "duplicate items
// along the tree": tracked uses String(name) + String(version).
#[test]
fn funding_deduplication_uses_the_first_concatenated_key() {
    let child = |name: &str, version: &str| {
        json!({"to":{"package":{
            "name":name,"version":version,"funding":"https://example.test/demo"
        }}})
    };
    for (first, second) in [
        (("lib2", "3.0.0"), ("lib", "23.0.0")),
        (("lib", "23.0.0"), ("lib2", "3.0.0")),
    ] {
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let input = json!({
            "package":{"name":"root"},
            "edgesOut":{"a":child(first.0, first.1),"b":child(second.0, second.1)}
        });
        insert_fixture(&mut tree, "", &input);
        let info = read_tree(&tree).unwrap();
        assert_eq!(info["length"], 1);
        assert_eq!(info["dependencies"][first.0]["version"], first.1);
        assert!(info["dependencies"].get(second.0).is_none());
        let count = modpkg_libnpmfund::read_tree_with_options(&tree, None, true, None).unwrap();
        assert_eq!(count, json!({"length":1}));
    }
}

// npm/cli 7acc3775 workspaces/libnpmfund/lib/index.js uses
// res[node.package.name] even when the install directory has a name.
#[test]
fn dependency_funding_keys_distinguish_absent_and_null_names() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let input = json!({
        "package":{"name":"root"},
        "edgesOut":{
            "a":{"to":{"name":"a","package":{"funding":"https://example.test/a"}}},
            "b":{"to":{"name":"b","package":{"name":null,"funding":"https://example.test/b"}}},
            "c":{"to":{"name":"c","package":{"name":1,"funding":"https://example.test/c"}}}
        }
    });
    insert_fixture(&mut tree, "", &input);
    let info = read_tree(&tree).unwrap();
    assert_eq!(info["length"], 3);
    for (key, slot) in [("undefined", "a"), ("null", "b"), ("1", "c")] {
        assert_eq!(
            info["dependencies"][key]["funding"]["url"],
            format!("https://example.test/{slot}")
        );
    }
}

// npm/cli 7acc3775 workspaces/libnpmfund/test/index.js "use path if
// name is missing". Only a falsy package name triggers the fallback.
#[test]
fn root_funding_names_preserve_truthy_values_before_fallback() {
    for (name, expected) in [
        (json!(1), json!(1)),
        (json!([]), json!([])),
        (json!({}), json!({})),
        (json!(""), json!("slot")),
        (json!(false), json!("slot")),
        (json!(0), json!("slot")),
    ] {
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let input = json!({"name":"slot","package":{"name":name}});
        insert_fixture(&mut tree, "", &input);
        assert_eq!(read_tree(&tree).unwrap()["name"], expected);
    }
}

#[test]
fn upstream_funding_cases() {
    let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("cases.json")).unwrap();
    assert_eq!(cases.len(), 38);
    for case in cases {
        let input = &case["input"];
        let got = match case["op"].as_str().unwrap() {
            "valid" => json!(is_valid_funding(input)),
            "normalize" => normalize_funding(input),
            "tree" => {
                let lock =
                    Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}})).unwrap();
                let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
                insert_fixture(&mut tree, "", input);
                modpkg_libnpmfund::read_tree_with_options(
                    &tree,
                    input["path"].as_str(),
                    case["opts"]["countOnly"] == true,
                    None,
                )
                .unwrap()
            }
            _ => unreachable!(),
        };
        assert_eq!(got, case["want"], "{}: {}", case["title"], case["reason"]);
    }
}
