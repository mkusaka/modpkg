//! npm/cli workspaces/arborist/test/arborist/reify.js, transitive duplication
//! in registry packages. Fixture manifests follow test/fixtures/reify-cases.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn install(root: &Path, registry: &Registry) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "false")
        .args([
            "install",
            "--registry",
            &registry.url,
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
            "--cache",
            "cache",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn root_matches_duplicated_metadep() {
    const NAME: &str = "test-root-matches-metadep";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let x = json!({"name":"test-root-matches-metadep-x","version":"1.0.0","dependencies":{(NAME):"1.0.0"}});
    let y = json!({"name":"test-root-matches-metadep-y","version":"1.0.0","dependencies":{(NAME):"1.0.1"}});
    let manifest = json!({"name":NAME,"version":"1.0.1","dependencies":{
        "test-root-matches-metadep-x":"1.0.0","test-root-matches-metadep-y":"1.0.0"
    }});
    write_package(root, &manifest);
    write_package(&root.join("x"), &x);
    write_package(&root.join("y"), &y);
    let marker = root.join("do-not-delete-this-file");
    fs::write(&marker, "preserved").unwrap();
    let registry = Registry::start(
        &json!({"registry":[x,y,manifest,{"name":NAME,"version":"1.0.0"}]}),
        false,
    );
    install(root, &registry);
    assert_eq!(fs::read_to_string(marker).unwrap(), "preserved");
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest.to_string()
    );
}

#[test]
fn bundled_cycle_not_duplicated() {
    const NAME: &str = "@isaacs/bundle-metadep-duplication-root";
    const X: &str = "@isaacs/bundle-metadep-duplication-x";
    const A: &str = "@isaacs/bundle-metadep-duplication-a";
    const Y: &str = "@isaacs/bundle-metadep-duplication-y";
    const Z: &str = "@isaacs/bundle-metadep-duplication-z";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = json!({"name":NAME,"version":"1.0.0","dependencies":{(X):"1"}});
    write_package(root, &manifest);
    let dependencies = json!({(Y):"1",(Z):"1","abbrev":"1"});
    let members = [(A, Z), (Y, Z), (Z, A)];
    let bundled = members
        .map(|(name, dep)| json!({"name":name,"version":"1.0.0","dependencies":{(dep):"1"}}));
    let registry = Registry::start(
        &json!({"registry":[
            {"name":X,"version":"1.0.2","dependencies":dependencies,"bundleDependencies":[Y],"bundledDeps":bundled},
            {"name":"abbrev","version":"1.1.1","license":"ISC"},bundled[0],bundled[1],bundled[2]
        ]}),
        false,
    );
    install(root, &registry);
    let read =
        |path: &str| serde_json::from_slice::<Value>(&fs::read(root.join(path)).unwrap()).unwrap();
    let public = read("package-lock.json");
    let hidden = read("node_modules/.package-lock.json");
    let mut expected =
        json!({"name":NAME,"version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{}});
    let x = format!("node_modules/{X}");
    for (name, version) in [(X, "1.0.2"), ("abbrev", "1.1.1")] {
        let path = format!("node_modules/{name}");
        let integrity = public["packages"][&path]["integrity"].as_str().unwrap();
        assert!(integrity.starts_with("sha512-"));
        expected["packages"][&path] = json!({"version":version,"resolved":format!("{}/{name}/-/{}-{version}.tgz",registry.url,name.rsplit('/').next().unwrap()),"integrity":integrity});
        assert_eq!(read(&format!("{path}/package.json"))["version"], version);
    }
    expected["packages"][&x]["bundleDependencies"] = json!([Y]);
    expected["packages"][&x]["dependencies"] = dependencies;
    expected["packages"]["node_modules/abbrev"]["license"] = json!("ISC");
    for (name, dep) in members {
        let path = format!("{x}/node_modules/{name}");
        let deps = json!({(dep):"1"});
        expected["packages"][&path] =
            json!({"version":"1.0.0","inBundle":true,"dependencies":deps});
        assert_eq!(read(&format!("{path}/package.json"))["dependencies"], deps);
        assert!(!root.join("node_modules").join(name).exists());
    }
    assert_eq!(hidden, expected);
    expected["packages"][""] = manifest;
    assert_eq!(public, expected);
}
