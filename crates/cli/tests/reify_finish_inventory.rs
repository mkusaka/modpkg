//! npm/cli test/lib/utils/reify-finish.js
use modpkg_cli::reify_finish::{reported_scripts, reported_scripts_for_config};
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
    let root = tempfile::tempdir().unwrap();
    let env = [
        ("HOME".into(), root.path().display().to_string()),
        ("PREFIX".into(), root.path().display().to_string()),
    ]
    .into();
    for strict in [false, true] {
        let cli = [("strict-allow-scripts".into(), strict.to_string())].into();
        let cfg = modpkg_config::Config::load_from(root.path(), &env, &cli, None).unwrap();
        let result = reported_scripts_for_config(&inventory, &json!({}), &cfg, |_| None);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].node, &inventory[1]);
        assert_eq!(result[1].node, &inventory[2]);
    }
    for key in ["ignore-scripts", "dangerously-allow-all-scripts"] {
        let cli = [(key.into(), "true".into())].into();
        let cfg = modpkg_config::Config::load_from(root.path(), &env, &cli, None).unwrap();
        let result = reported_scripts_for_config(&inventory, &json!({}), &cfg, |_| None);
        assert!(result.is_empty());
    }
}
