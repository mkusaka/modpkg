//! npm/cli test/lib/utils/reify-finish.js
use modpkg_cli::reify_finish::reported_scripts;
use serde_json::json;

#[test]
fn malformed_native_manifest() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("package.json"), "{").unwrap();
    std::fs::write(dir.path().join("binding.gyp"), "{}").unwrap();
    let inventory = [json!({
        "name":"dep", "parent":{}, "isRegistryDependency":true,
        "package":{"name":"dep","version":"1.0.0"}
    })];
    let result = reported_scripts(&inventory, &json!({}), Default::default(), |_| {
        Some(dir.path())
    });
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].node["name"], "dep");
    assert_eq!(result[0].scripts["install"], "node-gyp rebuild");
}

#[test]
fn only_disconnected_orphans_are_hidden() {
    let mut inventory = ["orphan", "attached", "linked"].map(|name| {
        json!({
            "name":name, "extraneous":true, "parent":null, "linksIn":[],
            "package":{"name":name,"version":"1.0.0","scripts":{"install":format!("echo {name}")}}
        })
    });
    inventory[1]["parent"] = json!({});
    inventory[2]["linksIn"] = json!([{}]);
    let result = reported_scripts(&inventory, &json!({}), Default::default(), |_| None);
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].node, &inventory[1]);
    assert_eq!(result[1].node, &inventory[2]);
}
