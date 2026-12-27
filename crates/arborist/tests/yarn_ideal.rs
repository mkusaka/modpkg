//! Tree imports from npm/cli workspaces/arborist/test/yarn-lock.js and
//! the yarn-lock-mkdirp cases from test/arborist/build-ideal-tree.js.
use modpkg_arborist::{yarn_lock::YarnLock, Arborist, EdgeType};
use serde_json::{json, Value};
use std::fs;

fn actual(fixture: &str, expected: &str) {
    let data: Value = serde_json::from_str(include_str!("fixtures/load-actual.json")).unwrap();
    let case = &data[fixture];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for (location, manifest) in case["manifests"].as_object().unwrap() {
        let path = root.join(location);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), manifest.to_string()).unwrap();
    }
    for (location, target) in case["links"].as_object().unwrap() {
        let path = root.join(location);
        let target = target.as_str().unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, &path).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target.replace('/', "\\"), &path).unwrap();
    }
    if fixture == "install-types" {
        // Project the upstream v1 provenance onto the matching installed
        // versions, including Git aliases whose v1 version is a URL.
        fs::write(
            root.join("package-lock.json"),
            include_str!("fixtures/yarn/install-types-lock.json"),
        )
        .unwrap();
    }
    let tree = Arborist::new(&root).load_actual().unwrap();
    let yarn = YarnLock::from_tree_at(&tree, &root);
    assert_eq!(yarn.to_string(), expected.replace("\r\n", "\n"));
}

#[test]
fn install_types() {
    actual(
        "install-types",
        include_str!("fixtures/yarn/install-types.txt"),
    );
}

#[test]
fn links_all_over() {
    actual(
        "links-all-over",
        include_str!("fixtures/yarn/links-all-over.txt"),
    );
}

fn ideal(fixture: &str, source: &str, expected: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join(fixture);
    fs::create_dir(&root).unwrap();
    fs::write(root.join("yarn.lock"), source).unwrap();
    let pkg = json!({"dependencies":{"mkdirp":"^1.0.2"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let tree = Arborist::new(&root)
        .build_ideal_tree_from_disk(&[], |edge| {
            assert_eq!(edge.name, "mkdirp");
            let version = match edge.spec.as_str() {
                "1.0.2" => "1.0.2",
                "^1.0.2" => "1.0.4",
                spec => panic!("Unexpected request {spec}"),
            };
            let url = format!("https://registry.npmjs.org/mkdirp/-/mkdirp-{version}.tgz");
            Ok(json!({"name":"mkdirp","version":version,"resolved":url}))
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 2);
    let project = tree.root().unwrap();
    assert_eq!(project.name, fixture);
    let edge = &project.edges_out["mkdirp"];
    assert_eq!(edge.kind, EdgeType::Prod);
    assert_eq!(edge.spec, "^1.0.2");
    assert_eq!(edge.to.as_deref(), Some("node_modules/mkdirp"));
    let node = tree.inventory.get("node_modules/mkdirp").unwrap();
    assert_eq!(node.name, "mkdirp");
    assert_eq!(node.version(), expected);
    assert_eq!(node.edges_in, [(String::new(), "mkdirp".to_owned())]);
    assert_eq!(
        node.package["resolved"],
        format!("https://registry.npmjs.org/mkdirp/-/mkdirp-{expected}.tgz")
    );
    assert!(!root.join("package-lock.json").exists());
    assert_eq!(fs::read_to_string(root.join("yarn.lock")).unwrap(), source);
}

#[test]
fn respect_yarn_lock() {
    ideal(
        "yarn-lock-mkdirp",
        include_str!("fixtures/yarn/yarn-lock-mkdirp.txt"),
        "1.0.2",
    );
}

#[test]
fn unresolved_yarn_lock() {
    // The upstream snapshot selects the latest version in range when the
    // entry lacks a resolved URL, even though it contains a version.
    ideal(
        "yarn-lock-mkdirp-no-resolved",
        include_str!("fixtures/yarn/yarn-lock-mkdirp-no-resolved.txt"),
        "1.0.4",
    );
}
