use modpkg_npm_pick_manifest::{Options, pick_manifest_with_key};
use serde_json::json;
#[test]
fn preserves_listing_even_if_manifest_version_differs() {
    let pack = json!({"name":"pkg","dist-tags":{"latest":"2.0.0"},"versions":{
        "1.0.0":{"name":"pkg","version":"1.0.0"},
        "2.0.0":{"name":"pkg","version":"1.0.0"}
    }});
    for spec in ["2.0.0", "latest", "^2", "*"] {
        let (listing, manifest) = pick_manifest_with_key(&pack, spec, &Options::default()).unwrap();
        assert_eq!(listing, "2.0.0");
        assert_eq!(manifest["version"], "1.0.0");
    }
}
