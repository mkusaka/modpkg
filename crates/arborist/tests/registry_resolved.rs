//! Translation of npm/cli workspaces/arborist/test/registry-resolved.js.
use modpkg_arborist::{registry_resolved::registry_resolved, Arborist};
use serde_json::json;

#[test]
fn registry_host_and_path_replacement() {
    let target = "https://mirror.example.com/npm/a";
    let expected = "https://mirror.example.com/npm/a/example/-/example-1.0.0.tgz";
    for (selector, resolved) in [
        (
            "https://registry.example.com/npm/b",
            "https://registry.example.com/npm/b/example/-/example-1.0.0.tgz",
        ),
        (
            "registry.example.com",
            "https://registry.example.com/example/-/example-1.0.0.tgz",
        ),
        (
            "registry.example.com",
            "https://registry.example.com/npm/a/example/-/example-1.0.0.tgz",
        ),
        (
            "always",
            "https://other.example.com/example/-/example-1.0.0.tgz",
        ),
        (
            "npmjs",
            "https://registry.npmjs.org/example/-/example-1.0.0.tgz",
        ),
        (
            "https://registry.example.com:8443/npm/b",
            "https://registry.example.com:8443/npm/b/example/-/example-1.0.0.tgz",
        ),
    ] {
        assert_eq!(
            registry_resolved(resolved, target, selector).as_deref(),
            Some(expected)
        );
    }
    for (selector, resolved) in [
        ("never", "https://registry.npmjs.org/demo.tgz"),
        (
            "https://registry.example.com/npm/b",
            "https://registry.example.com/npm/beta/demo.tgz",
        ),
        (
            "https://registry.example.com:8443/npm/b",
            "https://registry.example.com:9443/npm/b/demo.tgz",
        ),
        ("other.example.com", "https://registry.example.com/demo.tgz"),
        ("always", "file:../example.tgz"),
        ("always", "file:../example"),
        (
            "https://other.example.com/npm/b",
            "https://remote.example.com/example-1.0.0.tgz",
        ),
        ("always", "file:///C:/packages/example-1.0.0.tgz"),
        ("always", "git+https://git.example.com/example.git#abcd"),
        ("always", "git+ssh://git@git.example.com/example.git"),
    ] {
        assert_eq!(
            registry_resolved(resolved, target, selector).as_deref(),
            Some(resolved)
        );
    }
}

#[test]
fn registry_names_use_valid_incoming_specs() {
    for (raw, expected) in [
        ("npm:@private/pkg@1", vec!["@private/pkg"]),
        ("*", vec!["alias"]),
        ("https://example.invalid/pkg.tgz", vec![]),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lock = json!({"name":"root","lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"alias":raw}},
            "node_modules/alias":{"name":"untrusted","version":"1.0.0","resolved":"https://example.invalid/pkg.tgz"}
        }});
        std::fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
        let tree = Arborist::new(tmp.path()).load_virtual().unwrap();
        assert_eq!(
            tree.registry_package_names(tree.inventory.get("node_modules/alias").unwrap()),
            expected
        );
    }
}

// Exercise registry decisions before transport. The fetch client selects
// the actual registry URL from these names.
fn identities(lock: serde_json::Value, slot: &str) -> Vec<String> {
    let lock = modpkg_arborist::Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":lock}))
        .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    tree.registry_package_names(tree.inventory.get(slot).unwrap())
}

#[test]
fn incoming_alias_takes_priority_over_ordinary_consumers() {
    let packages = json!({
    "":{"dependencies":{"alias":"npm:@private/pkg@1","consumer":"*","peer":"*"}},
    "node_modules/alias":{"name":"@private/pkg","version":"1.0.0","resolved":"https://private.example.com/pkg-1.0.0.tgz"},
    "node_modules/consumer":{"version":"1.0.0","dependencies":{"alias":"*"}},
    "node_modules/peer":{"version":"1.0.0","peerDependencies":{"alias":"*"}}
    });
    assert_eq!(identities(packages, "node_modules/alias"), ["@private/pkg"]);
}

#[test]
fn invalid_and_missing_declarations_cannot_supply_registry_identity() {
    for root in [json!({}), json!({"dependencies":{"alias":"^2.0.0"}})] {
        let packages = json!({"":root,"node_modules/alias":{"name":"@private/pkg","version":"1.0.0","resolved":"https://private.example.com/pkg-1.0.0.tgz","isRegistryDependency":true}});
        assert!(identities(packages, "node_modules/alias").is_empty());
    }
}

#[test]
fn peer_only_identity() {
    let packages = json!({
    "":{"dependencies":{"consumer":"*"}},
    "node_modules/@private/pkg":{"version":"1.0.0","resolved":"https://private.example.com/pkg-1.0.0.tgz"},
    "node_modules/consumer":{"version":"1.0.0","peerDependencies":{"@private/pkg":"*"}}
    });
    assert_eq!(
        identities(packages, "node_modules/@private/pkg"),
        ["@private/pkg"]
    );
}

#[test]
fn rewritten_remote_remains_remote() {
    let source = "https://remote.example.com/npm/b/example-1.0.0.tgz";
    assert_eq!(
        registry_resolved(
            source,
            "https://mirror.example.com/npm/a",
            "https://remote.example.com/npm/b"
        )
        .as_deref(),
        Some("https://mirror.example.com/npm/a/example-1.0.0.tgz")
    );
    assert!(identities(json!({"":{"dependencies":{"example":source}},"node_modules/example":{"version":"1.0.0","resolved":source}}),"node_modules/example").is_empty());
}

#[test]
fn invalid_urls_fail_closed() {
    let default = "https://default.example.com/";
    assert_eq!(
        registry_resolved("https://%", "https://default.example.com/", "never"),
        None
    );
    assert_eq!(
        registry_resolved(
            &format!("{default}example-1.0.0.tgz"),
            "not a registry URL",
            "never"
        ),
        None
    );
}

// npm/cli 7acc3775 lib/registry-package-name.js executed against
// npm 11.21.3 loadVirtual. A plain file dependency cannot suppress
// another consumer's identity when resolving a shared alias slot.
#[test]
fn ordinary_file_targets_do_not_select_a_registry_for_other_consumers() {
    for workspace in [false, true] {
        let mut packages = json!({
            "":{"name":"root","dependencies":{"consumer":"1"}},
            "node_modules/consumer":{"version":"1.0.0","dependencies":{"alias":"1"}},
            "node_modules/alias":{"name":"@private/pkg","version":"1.0.0"},
            "node_modules/local":{"link":true,"resolved":"local"},
            "local":{
                "name":"local","version":"1.0.0",
                "dependencies":{"alias":"npm:@private/pkg@1"}
            }
        });
        if workspace {
            packages[""]["workspaces"] = json!(["local"]);
            assert_eq!(identities(packages, "node_modules/alias"), ["@private/pkg"]);
        } else {
            packages[""]["dependencies"]["local"] = json!("file:local");
            assert_eq!(
                identities(packages, "node_modules/alias"),
                ["@private/pkg", "alias"]
            );
        }
    }
}

// npm/cli 7acc3775 registry-package-name.js uses edge.accept for
// overrides. Numeric names index array declarations, and an empty
// accepted range means "*", just as in Edge.satisfiedBy.
#[test]
fn registry_alias_selection_uses_the_validated_accept_range() {
    for accept in [json!({"0":"1"}), json!(["1"]), json!([""]), json!(["3"])] {
        let packages = json!({
            "":{
                "name":"root","dependencies":{"consumer":"1"},
                "overrides":{"0":"npm:@private/pkg@2"}
            },
            "node_modules/consumer":{
                "version":"1.0.0","dependencies":{"0":"1"},"acceptDependencies":accept
            },
            "node_modules/0":{"name":"@private/pkg","version":"1.0.0"}
        });
        let names = identities(packages, "node_modules/0");
        if accept == json!(["3"]) {
            assert!(names.is_empty());
        } else {
            assert_eq!(names, ["@private/pkg"]);
        }
    }
}
