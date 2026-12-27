//! npm/cli workspaces/arborist/test/registry-resolved.js.
use super::registry_tarball;
use modpkg_arborist::{Arborist, Shrinkwrap};
use modpkg_config::Config;
use serde_json::json;

fn config(registry: &str, private: &str, other: &str, replace: &str) -> Config {
    let tmp = tempfile::tempdir().unwrap();
    let cli = [
        ("registry".into(), registry.into()),
        ("@private:registry".into(), private.into()),
        ("@other:registry".into(), other.into()),
        ("replace-registry-host".into(), replace.into()),
    ];
    Config::load_from(tmp.path(), &Default::default(), &cli.into(), None).unwrap()
}

fn identities(root: &str, extra: Option<&str>, package: &str, url: &str) -> Vec<String> {
    let mut packages = json!({
        "":{"dependencies":{"alias":root}},
        "node_modules/alias":{"name":package,"version":"1.0.0","resolved":url}
    });
    if let Some(spec) = extra {
        packages[""]["dependencies"]["consumer"] = "1".into();
        packages["node_modules/consumer"] = json!({
            "name":"consumer","version":"1.0.0","dependencies":{"alias":spec}
        });
    }
    let lock = json!({"lockfileVersion":3,"packages":packages});
    let meta = Shrinkwrap::from_json(lock).unwrap();
    let tree = Arborist::load_from_shrinkwrap(meta, None).unwrap();
    let node = tree.inventory.get("node_modules/alias").unwrap();
    assert_eq!(node.edges_in.len(), 1 + usize::from(extra.is_some()));
    for (from, key) in &node.edges_in {
        let source = tree.inventory.get(from).unwrap();
        assert!(tree.edge_valid(&source.edges_out[key]));
    }
    tree.registry_package_names(node)
}

const DEFAULT: &str = "https://default.example.com/";
const PRIVATE: &str = "https://private.example.com/";
const PRIVATE_URL: &str = "https://private.example.com/pkg-1.0.0.tgz";

#[test]
fn rewrite_path() {
    let registry = "https://mirror.example.com/npm/a";
    let replacement = "https://registry.example.com/npm/b";
    let cfg = config(registry, PRIVATE, DEFAULT, replacement);
    let url = "https://registry.example.com/npm/b/example/-/example-1.0.0.tgz";
    let expected = "https://mirror.example.com/npm/a/example/-/example-1.0.0.tgz";
    let rewritten = modpkg_pacote::remote::registry_resolved(url, registry, replacement);
    assert_eq!(rewritten.as_deref(), Some(expected));
    assert!(registry_tarball(&cfg, &["example".into()], url));
}

#[test]
fn outside_path() {
    let registry = "https://registry.example.com/npm";
    let cfg = config(registry, PRIVATE, DEFAULT, "never");
    let url = "https://registry.example.com/other/example-1.0.0.tgz";
    assert!(!registry_tarball(&cfg, &["example".into()], url));
    let url = "https://registry.example.com/npm/pkg-1.0.0.tgz";
    let names = ["alias".into(), "@private/pkg".into()];
    let same = "https://registry.example.com/npm/";
    let shared = config(registry, same, DEFAULT, "never");
    assert!(registry_tarball(&shared, &names, url));
    let base = "https://registry.example.com/";
    let nested = config(base, registry, DEFAULT, "never");
    assert!(!registry_tarball(&nested, &names, url));
}

#[test]
fn declared_alias() {
    let cfg = config(DEFAULT, PRIVATE, DEFAULT, "never");
    let names = identities("npm:@private/pkg@1", None, "@private/pkg", PRIVATE_URL);
    assert_eq!(names, ["@private/pkg"]);
    assert!(registry_tarball(&cfg, &names, PRIVATE_URL));
    let other = "https://default.example.com/pkg-1.0.0.tgz";
    assert!(!registry_tarball(&cfg, &names, other));
}

#[test]
fn default_registry_aliases() {
    let url = "https://default.example.com/first-1.0.0.tgz";
    let names = identities("npm:first@1", Some("npm:second@1"), "first", url);
    assert_eq!(names, ["first", "second"]);
    let cfg = config(DEFAULT, PRIVATE, DEFAULT, "never");
    assert!(registry_tarball(&cfg, &names, url));
}

#[test]
fn alias_origins_and_paths() {
    let names = identities(
        "npm:@private/pkg@1",
        Some("npm:@other/pkg@1"),
        "@private/pkg",
        PRIVATE_URL,
    );
    assert_eq!(names, ["@other/pkg", "@private/pkg"]);
    let cfg = config(DEFAULT, PRIVATE, PRIVATE, "never");
    assert!(registry_tarball(&cfg, &names, PRIVATE_URL));
    let nested = "https://private.example.com/npm/";
    for other in ["https://other.example.com/", nested] {
        let cfg = config(DEFAULT, PRIVATE, other, "never");
        assert!(!registry_tarball(&cfg, &names, PRIVATE_URL));
    }
}

#[test]
fn conditional_override_fallback() {
    use modpkg_arborist::override_set::OverrideSet;

    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","version":"1.0.0","dependencies":{"example":"^1.0.0"}},
        "node_modules/example":{
            "version":"1.2.4","resolved":"https://default.example.com/example-1.2.4.tgz"
        }
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let mut root = tree.inventory.delete("").unwrap();
    let rules = OverrideSet::new(&json!({"example@1.2.3":"npm:@private/pkg@9.0.0"})).unwrap();
    let edge = root.edges_out.get_mut("example").unwrap();
    let id = rules.get_edge_rule(OverrideSet::ROOT, &edge.name, &edge.raw_spec);
    let rule = rules.rule(id);
    assert_eq!(rule.key_spec, "1.2.3");
    edge.spec.clone_from(&rule.value);
    edge.override_key = Some(rule.key_spec.clone());
    tree.inventory.add(root);
    let node = tree.inventory.get("node_modules/example").unwrap();
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["example"]));
    let names = tree.registry_package_names(node);
    assert_eq!(names, ["example"]);
    let cfg = config(DEFAULT, PRIVATE, DEFAULT, "never");
    let url = node.package["resolved"].as_str().unwrap();
    assert!(registry_tarball(&cfg, &names, url));
}

#[test]
fn bundled_dependency_retains_original_identity() {
    let cfg = config(DEFAULT, PRIVATE, DEFAULT, "never");
    for spec in ["npm:@private/pkg@9.0.0", "npm:@private/pkg@1.2.3"] {
        let packages = json!({
            "":{
                "name":"root","dependencies":{"bundler":"1.0.0"},
                "overrides":{"example@1.2.3":spec}
            },
            "node_modules/bundler":{
                "version":"1.0.0","dependencies":{"example":"^1.0.0"},
                "resolved":"https://default.example.com/bundler-1.0.0.tgz",
                "bundleDependencies":["example"]
            },
            "node_modules/bundler/node_modules/example":{
                "version":"1.2.3","inBundle":true,
                "resolved":"https://default.example.com/example-1.2.3.tgz"
            }
        });
        let lock = json!({"lockfileVersion":3,"packages":packages});
        let meta = Shrinkwrap::from_json(lock).unwrap();
        let tree = Arborist::load_from_shrinkwrap(meta, None).unwrap();
        let slot = "node_modules/bundler/node_modules/example";
        let node = tree.inventory.get(slot).unwrap();
        let names = tree.registry_package_names(node);
        assert_eq!(names, ["example"]);
        let url = node.package["resolved"].as_str().unwrap();
        assert!(registry_tarball(&cfg, &names, url));
    }
}
