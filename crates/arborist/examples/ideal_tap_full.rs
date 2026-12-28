//! Full npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:204.
//! Generate the input with tools/ideal-tap-fixtures.cjs --full-collision.
//! The expected tree is used only after resolution. All fetches are local.
use modpkg_arborist::{Arborist, Edge, Error};
use modpkg_npm_pick_manifest::{pick_manifest, Options};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::{env, fs};

fn read(path: &Path) -> Value {
    let data = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn fetch(index: &Value, cache: &mut HashMap<String, Value>, edge: &Edge) -> Result<Value, Error> {
    let pack = cache.entry(edge.name.clone()).or_insert_with(|| {
        let files = index[&edge.name]
            .as_array()
            .unwrap_or_else(|| panic!("missing local packument for {}", edge.name));
        let [file] = files.as_slice() else {
            panic!("duplicate local packuments for {}: {files:?}", edge.name);
        };
        read(Path::new(file.as_str().unwrap()))
    });
    let mut manifest = pick_manifest(pack, &edge.spec, &Options::default())
        .map_err(|e| Error::new(e.code, e.message))?;
    assert_eq!(manifest["name"], edge.name, "{}", edge.from);
    let dist = &manifest["dist"];
    let url = dist["tarball"].as_str().unwrap().to_owned();
    let integrity = dist["integrity"].clone();
    manifest["resolved"] = url.into();
    if !integrity.is_null() {
        manifest["integrity"] = integrity;
    }
    Ok(manifest)
}

// Index a copy for small CI diagnostics without weakening the full comparison.
fn records(mut node: Value, entries: &mut BTreeMap<String, Value>) {
    let children = node["children"].take();
    if let Some(children) = children.as_object() {
        for child in children.values() {
            records(child.clone(), entries);
        }
    }
    let location = node["location"].as_str().unwrap().to_owned();
    assert!(entries.insert(location, node).is_none());
}

fn compare(actual: Value, expected: &Value) {
    let mut oracle = BTreeMap::new();
    records(expected.clone(), &mut oracle);
    assert_eq!(oracle.len(), 371, "incomplete tap-react15-collision oracle");
    if actual != *expected {
        let mut found = BTreeMap::new();
        records(actual, &mut found);
        for (key, node) in &oracle {
            let Some(result) = found.get(key) else {
                eprintln!("missing {key}");
                continue;
            };
            if node != result {
                let fields = node.as_object().unwrap().keys();
                for field in fields.filter(|k| node[*k] != result[*k]) {
                    let want = &node[field];
                    let got = &result[field];
                    eprintln!("{key}.{field}: expected {want}, got {got}");
                }
                for field in result.as_object().unwrap().keys() {
                    if node.get(field).is_none() {
                        eprintln!("{key}.{field}: unexpected {}", result[field]);
                    }
                }
            }
        }
        for key in found.keys().filter(|key| !oracle.contains_key(*key)) {
            eprintln!("unexpected {key}");
        }
        panic!(
            "tap-react15-collision differs: {} actual nodes",
            found.len()
        );
    }
    println!("tap-react15-collision: all {} nodes match", oracle.len());
}

fn main() {
    let input = env::args_os().nth(1).expect("missing collision fixture");
    let mut fixture = read(Path::new(&input));
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("tap-react15-collision");
    fs::create_dir(&project).unwrap();
    let root = fixture["root"].take();
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    let mut cache = HashMap::new();
    let tree = Arborist::new(&project)
        .preview_ideal_tree(root, None, &[], |edge| {
            fetch(&fixture["registry"], &mut cache, edge)
        })
        .unwrap();
    let base = Path::new("{CWD}/test/fixtures/tap-react15-collision");
    compare(tree.printable(base), &fixture["snapshot"]);
}
