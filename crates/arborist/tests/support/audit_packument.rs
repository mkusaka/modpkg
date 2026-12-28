//! Reconstruct the fields used by the pinned registry calculations.
use serde_json::{json, Value};

pub fn packument(name: &str, history: &Value) -> Value {
    let mut versions = serde_json::Map::new();
    for group in history["groups"].as_array().unwrap() {
        for version in group["versions"].as_array().unwrap() {
            let key = version.as_str().unwrap();
            let mut manifest = json!({
                "name":name, "version":version, "dependencies":group["deps"]
            });
            if let Some(bundled) = group.get("bundled") {
                manifest["bundleDependencies"] = bundled.clone();
            }
            assert!(versions.insert(key.to_owned(), manifest).is_none());
        }
    }
    json!({
        "name":name, "versions":versions, "dist-tags":{"latest":history["latest"]}
    })
}
