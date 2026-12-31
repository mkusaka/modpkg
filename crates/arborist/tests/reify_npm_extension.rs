//! npm/cli workspaces/arborist/test/arborist/reify-npm-extension.js
use modpkg_arborist::{
    npm_extension::{hash_file, NpmExtension},
    Arborist, Error, Tree,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

const ADD: &str = r#"function transformManifest(pkg) {
  if (pkg.name === 'foo') pkg.dependencies = { ...pkg.dependencies, bar: '^1.0.0' }
  return pkg
}"#;

fn source(format: &str) -> String {
    if format == "cjs" {
        format!("{ADD}\nmodule.exports = {{ transformManifest }}\n")
    } else {
        format!("export {ADD}\n")
    }
}

fn trusted(root: &Path) -> Result<NpmExtension, Error> {
    let bin = if cfg!(windows) { "node.exe" } else { "node" };
    let node = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(bin))
        .find(|p| p.is_file())
        .unwrap();
    let mut extension = NpmExtension::new(root, None)?;
    extension.load_trusted(&node)?;
    Ok(extension)
}

fn install(
    root: &Path,
    format: &str,
    pkg: Value,
    ignore: bool,
    mismatch: bool,
) -> Result<(Tree, Value), Error> {
    install_with(Arborist::new(root), root, format, pkg, ignore, mismatch)
}

fn install_with(
    arb: Arborist,
    root: &Path,
    format: &str,
    mut pkg: Value,
    ignore: bool,
    mismatch: bool,
) -> Result<(Tree, Value), Error> {
    pkg["name"] = "root".into();
    pkg["dependencies"] = json!({"foo":"1.0.0"});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join(format!(".npm-extension.{format}"));
    if !file.exists() && !ignore {
        fs::write(file, source(format)).unwrap();
    }
    let mut extension = NpmExtension::default();
    if !ignore {
        extension = trusted(root)?;
    }
    let expects_bar =
        !ignore || pkg["packageExtensions"]["foo@1"]["dependencies"]["bar"].is_string();
    arb.reify_with_extension(
        pkg,
        &mut extension,
        Default::default(),
        |edge| {
            let name = &edge.name;
            let version = match name.as_str() {
                "foo" => "1.0.0",
                "bar" if expects_bar => "1.2.3",
                "baz" => "3.0.0",
                _ => panic!("unexpected request {name}"),
            };
            Ok(json!({
                "name":name, "version":version,
                "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz"),
                "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
            }))
        },
        |node, dir| {
            fs::create_dir_all(dir).unwrap();
            let mut data = json!({"name":node.name,"version":node.version});
            if mismatch && node.name == "foo" {
                data["dependencies"] = json!({"bar":"9"});
            }
            fs::write(dir.join("package.json"), data.to_string()).unwrap();
            Ok(())
        },
    )
}

fn read(root: &Path, path: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
}

#[test]
fn cjs_lock_and_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let (_, lock) = install(path, "cjs", json!({}), false, false).unwrap();
    let hash = hash_file("cjs", source("cjs").as_bytes()).unwrap();
    assert_eq!(lock["lockfileVersion"], 4);
    assert_eq!(lock["packages"][""]["npmExtensionHash"], hash);
    let foo = &lock["packages"]["node_modules/foo"];
    let applied = json!({"extensionPoint":"transformManifest","dependencies":["bar"]});
    assert_eq!(foo["npmExtensionApplied"], applied);
    assert_eq!(foo["dependencies"], json!({"bar":"^1.0.0"}));
    let installed = read(path, "node_modules/foo/package.json");
    assert!(installed.get("dependencies").is_none());
    let hidden = read(path, "node_modules/.package-lock.json");
    // npm/cli 7acc3775 reify-npm-extension.js "lockfile records hash,
    // provenance, effective deps, and version 4" plus the hidden commit.
    assert_eq!(hidden["lockfileVersion"], 3);
    assert!(hidden["packages"].get("").is_none());
    assert_eq!(hidden["packages"]["node_modules/foo"], *foo);
}

#[test]
fn esm_resolves_bar() {
    let tmp = tempfile::tempdir().unwrap();
    let (tree, _) = install(tmp.path(), "mjs", json!({}), false, false).unwrap();
    let foo = tree.inventory.get("node_modules/foo").unwrap();
    let edge = &foo.edges_out["bar"];
    assert!(tree.edge_valid(edge));
    assert_eq!(edge.to.as_deref(), Some("node_modules/bar"));
}

#[test]
fn declarative_repair_after_transform() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = json!({"packageExtensions":{"foo@1":{"dependencies":{"baz":"^3.0.0"}}}});
    let (tree, lock) = install(tmp.path(), "cjs", pkg, false, false).unwrap();
    let foo = tree.inventory.get("node_modules/foo").unwrap();
    for name in ["bar", "baz"] {
        assert!(tree.edge_valid(&foo.edges_out[name]));
        assert!(foo.edges_out[name].to.is_some());
    }
    let meta = &lock["packages"]["node_modules/foo"];
    assert_eq!(
        meta["packageExtensionsApplied"],
        json!({"selector":"foo@1","dependencies":["baz"]})
    );
    assert_eq!(
        meta["npmExtensionApplied"],
        json!({"extensionPoint":"transformManifest","dependencies":["bar"]})
    );
}

#[test]
fn override_transform_request() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = json!({"overrides":{"bar":"1.2.3"}});
    let (_, lock) = install(tmp.path(), "cjs", pkg, false, false).unwrap();
    assert_eq!(lock["packages"]["node_modules/bar"]["version"], "1.2.3");
}

#[test]
fn ignored_extension_has_no_provenance() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join(".npm-extension.cjs"), source("cjs")).unwrap();
    let (_, lock) = install(tmp.path(), "cjs", json!({}), true, false).unwrap();
    let packages = &lock["packages"];
    assert!(packages[""].get("npmExtensionHash").is_none());
    assert!(packages.get("node_modules/bar").is_none());
    assert!(packages["node_modules/foo"].get("dependencies").is_none());
}

#[test]
fn reject_changed_archive_before_publish() {
    let tmp = tempfile::tempdir().unwrap();
    let error = install(tmp.path(), "cjs", json!({}), false, true).unwrap_err();
    assert_eq!(error.code, "EINVALIDPACKAGEDATA");
    assert!(!tmp.path().join("node_modules/foo").exists());
}

#[test]
fn explain_transformed_edges() {
    for field in ["dependencies", "optionalDependencies"] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let code = source("cjs").replace("pkg.dependencies", &format!("pkg.{field}"));
        fs::write(path.join(".npm-extension.cjs"), code).unwrap();
        let (tree, _) = install(path, "cjs", json!({}), false, false).unwrap();
        let foo = tree.inventory.get("node_modules/foo").unwrap();
        let explanation = foo.explain_edge(&foo.edges_out["bar"], None, None);
        assert_eq!(
            explanation["npmExtension"],
            json!({"extensionPoint":"transformManifest","field":field})
        );
    }
}

#[test]
fn derive_only_transformed_provenance() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    fs::write(path.join(".npm-extension.cjs"), source("cjs")).unwrap();
    let pkg = json!({"name":"root","dependencies":{"foo":"^1.0.0","qux":"^1.0.0"}});
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    for name in ["foo", "qux"] {
        let dir = path.join("node_modules").join(name);
        fs::create_dir_all(&dir).unwrap();
        let manifest = json!({"name":name,"version":"1.0.0"});
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let tree = Arborist::new(path)
        .load_actual_with_extension(&mut trusted(path).unwrap())
        .unwrap();
    let foo = tree.inventory.get("node_modules/foo").unwrap();
    assert_eq!(
        foo.package["npmExtensionApplied"],
        json!({"extensionPoint":"transformManifest","dependencies":["bar"]})
    );
    assert_eq!(foo.edges_out["bar"].spec, "^1.0.0");
    let qux = tree.inventory.get("node_modules/qux").unwrap();
    assert!(qux.package.get("npmExtensionApplied").is_none());
}

fn installed() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_, lock) = install(root, "cjs", json!({}), false, false).unwrap();
    assert_eq!(lock["packages"]["node_modules/bar"]["version"], "1.2.3");
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    tmp
}

#[test]
fn round_trip() {
    let tmp = installed();
    let root = tmp.path();
    let (tree, lock) = install(root, "cjs", json!({}), false, false).unwrap();
    let foo = tree.inventory.get("node_modules/foo").unwrap();
    assert!(tree.edge_valid(&foo.edges_out["bar"]));
    let meta = json!({"extensionPoint":"transformManifest","dependencies":["bar"]});
    assert_eq!(foo.package["npmExtensionApplied"], meta);
    assert_eq!(
        lock["packages"]["node_modules/foo"]["npmExtensionApplied"],
        meta
    );
    assert_eq!(lock, read(root, "package-lock.json"));
}

#[test]
fn changed_extension() {
    let tmp = installed();
    let root = tmp.path();
    let code = "module.exports = { transformManifest(pkg) { return pkg } }";
    fs::write(root.join(".npm-extension.cjs"), code).unwrap();
    let (_, lock) = install(root, "cjs", json!({}), false, false).unwrap();
    let packages = &lock["packages"];
    assert!(packages.get("node_modules/bar").is_none());
    assert!(packages["node_modules/foo"]
        .get("npmExtensionApplied")
        .is_none());
    assert!(!root.join("node_modules/bar").exists());
    let hash = hash_file("cjs", code.as_bytes()).unwrap();
    assert_eq!(packages[""]["npmExtensionHash"], hash);
}

#[test]
fn removed_extension() {
    let tmp = installed();
    let root = tmp.path();
    fs::remove_file(root.join(".npm-extension.cjs")).unwrap();
    let (_, lock) = install(root, "cjs", json!({}), true, false).unwrap();
    let packages = &lock["packages"];
    assert!(packages.get("node_modules/bar").is_none());
    assert!(packages[""].get("npmExtensionHash").is_none());
    assert!(packages["node_modules/foo"]
        .get("npmExtensionApplied")
        .is_none());
    assert!(!root.join("node_modules/bar").exists());
}

#[test]
fn replay_checks_original_pin() {
    let tmp = installed();
    let root = tmp.path();
    let mut lock = read(root, "package-lock.json");
    lock["packages"]["node_modules/foo"]["integrity"] = "sha1-qUqP5cyxm6YcTAhz05Hph5gvu9M=".into();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let err = install(root, "cjs", json!({}), false, false).unwrap_err();
    assert_eq!(err.code, "EINTEGRITY");
    assert!(root.join("node_modules/bar/package.json").is_file());
}

fn check_strategy_edges(transform: bool) {
    for strategy in ["hoisted", "nested", "shallow", "linked"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let arb = Arborist::new(root).with_install_strategy(strategy.parse().unwrap());
        let pkg = if transform {
            json!({})
        } else {
            json!({"packageExtensions":{"foo@1":{"dependencies":{"bar":"^1.0.0"}}}})
        };
        let (tree, _) = install_with(arb, root, "cjs", pkg, !transform, false).unwrap();
        let parent = tree.inventory.get("node_modules/foo").unwrap();
        let edge = &parent.edges_out["bar"];
        assert!(tree.edge_valid(edge), "{strategy}");
        let bar = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
        assert_eq!(bar.version.as_deref(), Some("1.2.3"), "{strategy}");
        let local = root.join("node_modules/foo/node_modules/bar/package.json");
        let target = if strategy == "linked" {
            // Node resolves from foo's real path. Its dependencies are
            // siblings in this store slot, not hoisted to the project.
            let real_parent = root.join("node_modules/foo").canonicalize().unwrap();
            let sibling = real_parent.parent().unwrap().join("bar");
            assert!(sibling.is_symlink(), "{}", sibling.display());
            sibling.join("package.json")
        } else if local.is_file() {
            local
        } else {
            root.join("node_modules/bar/package.json")
        };
        let manifest: Value = serde_json::from_slice(&fs::read(target).unwrap()).unwrap();
        assert_eq!(manifest["name"], "bar", "{strategy}");
        assert_eq!(manifest["version"], "1.2.3", "{strategy}");
    }
}

#[test]
fn transform_install_strategies() {
    check_strategy_edges(true);
}

#[test]
fn declarative_install_strategies() {
    check_strategy_edges(false);
}

#[test]
fn linked_provenance() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let linked = || Arborist::new(root).with_install_strategy("linked".parse().unwrap());
    let field = "npmExtensionApplied";
    let meta = json!({"extensionPoint":"transformManifest","dependencies":["bar"]});
    for _ in 0..2 {
        let (tree, lock) = install_with(linked(), root, "cjs", json!({}), false, false).unwrap();
        let foo = tree.inventory.get("node_modules/foo").unwrap();
        assert_eq!(foo.package[field], meta);
        let hidden = read(root, "node_modules/.package-lock.json");
        // "provenance round-trips under install-strategy=linked".
        assert_eq!(lock["lockfileVersion"], 4);
        assert_eq!(hidden["lockfileVersion"], 3);
        let packages = &hidden["packages"];
        assert!(packages.get("").is_none());
        let link = &packages["node_modules/foo"];
        assert_eq!(link["link"], true);
        let target = link["resolved"].as_str().unwrap();
        assert_eq!(packages[target][field], meta);
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    }
    fs::remove_file(root.join("node_modules/.package-lock.json")).unwrap();
    let actual = linked()
        .load_actual_with_extension(&mut trusted(root).unwrap())
        .unwrap();
    let link = actual.inventory.get("node_modules/foo").unwrap();
    let target = actual
        .inventory
        .get(link.target.as_deref().unwrap())
        .unwrap();
    assert_eq!(link.package[field], meta);
    assert_eq!(target.package[field], meta);
}
