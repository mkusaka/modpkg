//! Full npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:204,725,841.
//! Generate input with tools/ideal-tap-fixtures.cjs --full-collision or
//! --full-flow. For flow, pass all or ink after the fixture filename.
//! The expected tree is used only after resolution. All fetches are local.
use modpkg_arborist::{Arborist, Edge, Error, Shrinkwrap};
use modpkg_npm_pick_manifest::{pick_manifest, Options};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

fn read(path: &Path) -> Value {
    let data = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn fetch(index: &Value, cache: &mut HashMap<String, Value>, edge: &Edge) -> Result<Value, Error> {
    // The old lock inflater tolerates registry misses for supplemental
    // metadata. Regular required edge fetches still propagate the error.
    let Some(files) = index[&edge.name].as_array() else {
        return Err(Error::new("EFETCH", "E404: registry request failed"));
    };
    let pack = cache.entry(edge.name.clone()).or_insert_with(|| {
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

fn compare(label: &str, nodes: usize, actual: Value, expected: &Value) {
    let mut oracle = BTreeMap::new();
    records(expected.clone(), &mut oracle);
    assert_eq!(oracle.len(), nodes, "incomplete {label} oracle");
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
        panic!("{label} differs: {} actual nodes", found.len());
    }
    println!("{label}: all {nodes} nodes match");
}

// The caller authorizes an explicit major change to nyc. Its sibling
// mkdirp remains governed by the project's original compatible range.
pub fn nyc_requests(root: &mut Value, latest: &str) -> Vec<String> {
    assert_eq!(root["dependencies"]["nyc"], "11.9.0");
    root["dependencies"]["nyc"] = latest.into();
    vec!["mkdirp".to_owned(), "nyc".to_owned()]
}

pub fn replay(input: &Path, mode: Option<&str>) {
    let mut fixture = read(input);
    let (name, snapshot, nodes, mut updates) = match mode {
        None => ("tap-react15-collision", "snapshot", 371, Vec::new()),
        Some("all") => ("tap-and-flow", "all", 349, Vec::new()),
        Some("ink") => ("tap-and-flow", "ink", 472, vec!["ink".to_owned()]),
        Some("nyc") => ("audit-nyc-mkdirp", "snapshot", 143, Vec::new()),
        _ => panic!("unknown update mode"),
    };
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join(name);
    fs::create_dir(&project).unwrap();
    let mut root = fixture["root"].take();
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    if mode.is_some() {
        assert_eq!(fixture["lock"]["lockfileVersion"], 1);
        let path = project.join("package-lock.json");
        fs::write(path, fixture["lock"].to_string()).unwrap();
    }
    // npm starts update-all at the root. A named update retains the v1
    // graph, including bundled children, and inflates missing metadata.
    let prior = (mode == Some("nyc") || !updates.is_empty()).then(|| {
        let lock = Shrinkwrap::from_json(fixture["lock"].take()).unwrap();
        Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap()
    });
    if mode == Some("nyc") {
        updates = nyc_requests(&mut root, fixture["latest"].as_str().unwrap());
    }
    let mut cache = HashMap::new();
    let tree = Arborist::new(&project)
        .with_named_update(!updates.is_empty())
        .preview_ideal_tree(root, prior.as_ref(), &updates, |edge| {
            fetch(&fixture["registry"], &mut cache, edge)
        })
        .unwrap();
    let base = Path::new("{CWD}/test/fixtures").join(name);
    let label = format!("{name} {snapshot}");
    compare(&label, nodes, tree.printable(&base), &fixture[snapshot]);
}
