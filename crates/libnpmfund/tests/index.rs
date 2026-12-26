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
