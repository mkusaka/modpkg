//! npm/cli workspaces/arborist/test/add-rm-pkg-deps.js.
use modpkg_arborist::add_rm_pkg_deps::{self as deps, SaveType::*};
use serde_json::{json, Value};

#[test]
fn add() {
    let data = include_str!("fixtures/add-requests.json");
    let cases: Vec<Value> = serde_json::from_str(data).unwrap();
    assert_eq!(cases.len(), 19);
    for (index, case) in cases.iter().enumerate() {
        let mut pkg = case["pkg"].clone();
        let kind = match case["kind"].as_str() {
            Some("prod") => Some(Prod),
            Some("optional") => Some(Optional),
            Some("peer") => Some(Peer),
            Some("peerOptional") => Some(PeerOptional),
            None => None,
            other => panic!("unexpected save type: {other:?}"),
        };
        let specs: Vec<_> = case["specs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (pair[0].as_str().unwrap(), pair[1].as_str().unwrap()))
            .collect();
        let warnings = deps::add(&mut pkg, &specs, kind, case["bundle"] == true);
        assert_eq!(pkg, case["expected"], "case {index}: {}", case["title"]);
        if index == 0 {
            assert!(warnings.is_empty());
        } else if index == 1 {
            let message = "Removing devDependencies.foo in favor of dependencies.foo";
            assert_eq!(warnings, [("idealTree", message.to_owned())]);
        }
    }
}

#[test]
fn rm() {
    for bundle in [None, Some(json!(["foo"])), Some(json!(["bar", "foo"]))] {
        let mut pkg = json!({"dependencies":{"bar":"1"},"devDependencies":{"foo":"2"}});
        let mut expected = json!({"dependencies":{"bar":"1"}});
        if let Some(names) = bundle {
            if names == json!(["bar", "foo"]) {
                expected["bundleDependencies"] = json!(["bar"]);
            }
            pkg["bundleDependencies"] = names;
        }
        deps::rm(&mut pkg, &["foo"]);
        assert_eq!(pkg, expected);
    }
    let mut pkg = json!({
        "peerDependencies":{"foo":"1"},
        "peerDependenciesMeta":{"foo":{"optional":true}}
    });
    deps::rm(&mut pkg, &["foo"]);
    assert_eq!(pkg, json!({}));
}
