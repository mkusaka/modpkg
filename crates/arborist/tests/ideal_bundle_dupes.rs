//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:
//! "avoid dedupe when a dep is bundled". Both packages are bundled by
//! the project, not immutable members of an installed registry archive.
use modpkg_arborist::{Arborist, Edge, Error, Tree};
use serde_json::{json, Value};
use std::fs;

const A: &str = "@isaacs/testing-bundle-dupes-a";
const B: &str = "@isaacs/testing-bundle-dupes-b";
fn root(version: &str) -> Value {
    json!({"bundleDependencies":[A,B],"dependencies":{(A):"2",(B):version}})
}
fn fetch(edge: &Edge, before: bool) -> Result<Value, Error> {
    let version = match (edge.name.as_str(), edge.spec.as_str()) {
        (A, "2") => "2.0.0",
        (B, "1") => "1.0.0",
        (B, "2") if before => "2.0.0",
        (B, "2") => "2.1.0",
        _ => panic!("unexpected request {edge:?}"),
    };
    let mut pkg = json!({"name":edge.name,"version":version,"resolved":format!("https://registry.npmjs.org/{}/-/fixture-{version}.tgz",edge.name)});
    if edge.name == A {
        pkg["dependencies"] = json!({(B):"2"});
    }
    Ok(pkg)
}
fn nested() -> String {
    format!("node_modules/{A}/node_modules/{B}")
}
fn assert_layout(tree: &Tree, root_b: &str, child: Option<&str>) {
    let version = |path: &str| tree.inventory.get(path).and_then(|n| n.version.as_deref());
    assert_eq!(version(&format!("node_modules/{A}")), Some("2.0.0"));
    assert_eq!(version(&format!("node_modules/{B}")), Some(root_b));
    if let Some(expected) = child {
        assert_eq!(version(&nested()), Some(expected));
    } else {
        assert!(tree.inventory.get(&nested()).is_none());
    }
}
fn initial() -> Tree {
    Arborist::build_ideal_tree(root("1"), |e| fetch(e, true)).unwrap()
}
#[test]
fn initial_bundle_versions() {
    // Before b@2.1.0 was published the nested b@2.0.0 is required.
    assert_layout(&initial(), "1.0.0", Some("2.0.0"));
}

fn setup(duplicate: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut lock = initial().lockfile_v3().unwrap();
    if duplicate {
        lock["packages"][""] = root("2");
        let b = &mut lock["packages"][format!("node_modules/{B}")];
        b["version"] = json!("2.1.0");
        b["resolved"] = json!(format!(
            "https://registry.npmjs.org/{B}/-/fixture-2.1.0.tgz"
        ));
    }
    fs::write(
        tmp.path().join("package.json"),
        lock["packages"][""].to_string(),
    )
    .unwrap();
    fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
    tmp
}
fn install(duplicate: bool, name: &str) -> Tree {
    let tmp = setup(duplicate);
    Arborist::new(tmp.path())
        .build_ideal_tree_from_disk(&[format!("{name}@2")], |e| fetch(e, false))
        .unwrap()
}
#[test]
fn upgrade_b() {
    assert_layout(&install(false, B), "2.1.0", None);
}
#[test]
fn planted_dupe() {
    let tmp = setup(true);
    let tree = Arborist::new(tmp.path()).load_virtual().unwrap();
    assert_layout(&tree, "2.1.0", Some("2.0.0"));
}
fn update(names: &[&str], dedupe: bool) {
    let tmp = setup(true);
    let arb = Arborist::new(tmp.path()).with_prefer_dedupe(dedupe);
    let before = arb.load_virtual_for_install().unwrap();
    let updates: Vec<_> = names.iter().copied().map(String::from).collect();
    let tree = arb
        .build_ideal_tree_at(root("2"), Some(&before), &updates, |e| fetch(e, false))
        .unwrap();
    assert_layout(&tree, "2.1.0", None);
}
#[test]
fn dedupe_b() {
    update(&[B], true);
}
#[test]
fn update_b() {
    update(&[B], false);
}
#[test]
fn update_all() {
    update(&[A, B], false);
}
#[test]
fn reinstall_a() {
    assert_layout(&install(true, A), "2.1.0", None);
}
#[test]
fn reinstall_b() {
    assert_layout(&install(true, B), "2.1.0", None);
}

// "update a node if it is bundled by the root project"
#[test]
fn update_installed_root_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let root = json!({"bundleDependencies":["abbrev"],"dependencies":{"abbrev":"1"}});
    fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
    let path = tmp.path().join("node_modules/abbrev");
    fs::create_dir_all(&path).unwrap();
    let installed = json!({"name":"abbrev","version":"1.0.0"});
    fs::write(path.join("package.json"), installed.to_string()).unwrap();
    let actual = arb.load_actual().unwrap();
    let tree = arb
        .build_ideal_tree_at(root, Some(&actual), &["abbrev".into()], |edge| {
            assert_eq!(edge.name, "abbrev");
            assert_eq!(edge.spec, "1");
            Ok(json!({"name":"abbrev","version":"1.1.1"}))
        })
        .unwrap();
    let abbrev = tree.inventory.get("node_modules/abbrev").unwrap();
    assert_eq!(abbrev.version.as_deref(), Some("1.1.1"));
    assert_eq!(abbrev.package["inBundle"], true);
    assert_eq!(
        fs::read_to_string(path.join("package.json")).unwrap(),
        installed.to_string()
    );
}
