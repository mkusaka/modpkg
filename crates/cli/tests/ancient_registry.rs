//! workspaces/arborist/test/arborist/build-ideal-tree.js:1454.
//! Exercise the actual registry metadata GET, with the fixture host on loopback.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use isolated_registry::{Registry, write_package};
use modpkg_arborist::{Arborist, Error};
use modpkg_config::Config;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, fs};

thread_local! {
    static WARNINGS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

fn collect(heading: &str, message: &str, code: Option<&str>, method: Option<&str>) {
    let mut row = json!(["warn", heading, message]);
    if let Some(code) = code {
        let details = json!({"code":code,"method":method});
        row.as_array_mut().unwrap().push(details);
    }
    WARNINGS.with_borrow_mut(|list| list.push(row));
}

#[test]
fn missing_ancient_registry_package() {
    let registry = Registry::start(&json!({"registry":[]}), false);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::from([
        ("PREFIX".into(), root.display().to_string()),
        ("HOME".into(), root.display().to_string()),
        ("npm_config_registry".into(), registry.url.clone()),
    ]);
    let config = Config::load_from(root, &env, &BTreeMap::new(), None).unwrap();
    let name = "@isaacs/this-does-not-exist-at-all";
    let configured = config.registry_for(name).trim_end_matches('/');
    assert_eq!(configured, registry.url);
    let url = concat!(
        "https://registry.npmjs.org/@isaacs%2fthis-does-not-exist-at-all/",
        "-/this-does-not-exist-at-all-1.2.3.tgz"
    );
    let pkg = json!({"name":"ancient-lockfile-invalid","dependencies":{(name):"1"}});
    let lock = json!({
        "name":"ancient-lockfile-invalid","lockfileVersion":1,
        "dependencies":{(name):{"version":url,"integrity":"sha1-notActuallyTheSha="}}
    });
    write_package(root, &pkg);
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root).with_legacy_diagnostics(None, collect);
    let tree = arb
        .build_ideal_tree_from_disk(&[], |edge| {
            assert_eq!(edge.name, name);
            assert_eq!(edge.spec, "1.2.3");
            modpkg_pacote::registry::manifest(&config, name, &edge.spec)
                .map_err(|e| Error::new("EFETCH", e))
        })
        .unwrap();
    let notice = concat!(
        "\nThe package-lock.json file was created with an old version of npm,\n",
        "so supplemental metadata must be fetched from the registry.\n\n",
        "This is a one-time fix-up, please be patient...\n"
    );
    let detail = format!("Could not fetch metadata for {name}@1.2.3");
    assert_eq!(
        WARNINGS.take(),
        vec![
            json!(["warn", "ancient lockfile", notice]),
            json!(["warn","ancient lockfile",detail,{"code":"E404","method":"GET"}])
        ]
    );
    assert_eq!(tree.inventory.iter().len(), 2);
    let location = format!("node_modules/{name}");
    let pin = tree.inventory.get(&location).unwrap();
    assert_eq!(pin.version.as_deref(), Some("1.2.3"));
    assert_eq!(pin.package["resolved"], url);
    assert_eq!(pin.package["integrity"], "sha1-notActuallyTheSha=");
    let edge = &tree.root().unwrap().edges_out[name];
    assert!(tree.edge_valid(edge));
    assert_eq!(edge.spec, "1");
    assert_eq!(edge.to.as_ref(), Some(&location));
}
