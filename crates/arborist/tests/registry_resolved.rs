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
