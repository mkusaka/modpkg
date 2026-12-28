//! Module assertions spanning Arborist, pacote and the CLI display.
use modpkg_arborist::{Arborist, Node};
use modpkg_cli::display::{inspect, inspect_named};
use modpkg_config::Config;
use modpkg_pacote::registry::PackumentCache;
use serde_json::json;
use std::{collections::BTreeMap, sync::Arc};

// npm/cli workspaces/arborist/test/arborist/index.js:24. The Rust
// resolver accepts the caller's cache through its fetch callback.
#[test]
fn caller_owned_packument_cache_is_shared() {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::load_from(
        dir.path(),
        &BTreeMap::new(),
        &BTreeMap::from([
            ("registry".into(), "http://127.0.0.1:1/".into()),
            ("offline".into(), "true".into()),
        ]),
        None,
    )
    .unwrap();
    let cache = PackumentCache::new(&config);
    // Offline fetchers always select full metadata, even for plain ranges.
    let key = "full:http://127.0.0.1:1/asdf";
    let arb = Arborist::new(dir.path());
    for version in ["1.2.3", "1.2.4"] {
        let document = Arc::new(json!({
            "name":"asdf",
            "dist-tags":{"latest":version},
            "versions":{(version):{"name":"asdf","version":version,
                "dist":{"integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==","tarball":format!("http://127.0.0.1:1/asdf/-/asdf-{version}.tgz")}}}
        }));
        cache.insert(key.into(), Arc::clone(&document));
        let tree = arb
            .build_ideal_tree_at(
                json!({"name":"root","dependencies":{"asdf":"1.2"}}),
                None,
                &[],
                |edge| {
                    let mut fetcher = cache.fetcher(&edge.name, &edge.spec, None).unwrap();
                    assert!(fetcher.full_metadata());
                    assert!(std::ptr::eq(
                        fetcher.packument().unwrap(),
                        document.as_ref()
                    ));
                    Ok(fetcher.manifest().unwrap().clone())
                },
            )
            .unwrap();
        assert_eq!(
            tree.inventory.get("node_modules/asdf").unwrap().version(),
            version
        );
        assert!(Arc::ptr_eq(&cache.get(key).unwrap(), &document));
    }
}

// npm/cli workspaces/arborist/test/edge.js:751,758. npm normalizes
// indentation across Node versions. Compare the inspected fields in order.
#[test]
fn inspect_printable_edge() {
    let root = Node::new("", json!({"name":"a","dependencies":{"b":"1.2.3"}})).unwrap();
    let mut edge = root.edges_out["b"].clone();
    edge.to = Some("/node_modules/b".into());
    for (conflict, expected) in [
        (
            false,
            "{ name: 'b', spec: '1.2.3', type: 'prod', from: '', to: '/node_modules/b' }",
        ),
        (
            true,
            "{ name: 'b', spec: '1.2.3', type: 'prod', from: '', to: '/node_modules/b', peerConflicted: true }",
        ),
    ] {
        let value = edge.printable(&root, Some(""), None, conflict);
        assert_eq!(inspect(Some(&value)), expected);
        let inspected = inspect_named("ArboristEdge", &value);
        let normalized = inspected
            .trim_start_matches("ArboristEdge ")
            .replace("\n  ", "\n")
            .replace("\n}", " }");
        let snapshot = if conflict {
            "{\nname: 'b',\nspec: '1.2.3',\ntype: 'prod',\nfrom: '',\nto: '/node_modules/b',\npeerConflicted: true }"
        } else {
            "{\nname: 'b',\nspec: '1.2.3',\ntype: 'prod',\nfrom: '',\nto: '/node_modules/b' }"
        };
        assert_eq!(normalized, snapshot);
    }
}
