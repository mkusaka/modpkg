//! Top-level field order from @npmcli/package-json lib/sort.js.
use crate::{JsonOrder, PackageJson, finish_document, format, normalize, render_numbers};
use serde::Serialize;
use serde_json::{Map, Value};
use std::io;

const FIELDS: &[&str] = &[
    "name",
    "version",
    "private",
    "description",
    "keywords",
    "homepage",
    "bugs",
    "repository",
    "funding",
    "license",
    "author",
    "maintainers",
    "contributors",
    "type",
    "imports",
    "exports",
    "main",
    "browser",
    "types",
    "bin",
    "man",
    "directories",
    "files",
    "workspaces",
    "scripts",
    "config",
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "peerDependenciesMeta",
    "optionalDependencies",
    "bundledDependencies",
    "bundleDependencies",
    "engines",
    "os",
    "cpu",
    "publishConfig",
    "devEngines",
    "licenses",
    "overrides",
];

impl PackageJson {
    /// Sort known fields on disk. Preserve unknown field order and leave the
    /// caller's in-memory manifest unchanged, including nested object order.
    pub fn save_sorted(&mut self) -> io::Result<()> {
        if !self.content.is_object() {
            return Err(io::Error::other("Content data must be an object"));
        }
        self.save_rendered(|pkg| {
            let (indent, newline) = format(pkg.original.as_deref().unwrap_or_default());
            let sorted = Sorted(pkg.content.as_object().unwrap());
            let data = render_numbers(&sorted, indent, true).map_err(|e| e.to_string())?;
            Ok(finish_document(data, newline))
        })
    }
}

struct Sorted<'a>(&'a Map<String, Value>);

impl Serialize for Sorted<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut entries: Vec<_> = self.0.iter().collect();
        // JS array indices come before the explicit field order. Stable
        // sorting keeps all other keys in their original insertion order.
        entries.sort_by_cached_key(|(name, _)| {
            let position = FIELDS.iter().position(|field| *field == name.as_str());
            let index = normalize::object_key_index(name);
            (index, position.unwrap_or(usize::MAX))
        });
        let ordered = entries
            .into_iter()
            .map(|(key, value)| (key, JsonOrder(value)));
        serializer.collect_map(ordered)
    }
}

// npm/package-json v8.0.0 lib/sort.js orders only top-level fields.
#[test]
fn sorted_save_borrows_nested_values_without_reordering_the_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    let source = r#"{"zz":{"9":1,"1":2},"version":"1","aa":0,"name":"a","3":"three"}"#;
    std::fs::write(&path, source).unwrap();
    let mut pkg = PackageJson::load_file(&path).unwrap();
    pkg.save_sorted().unwrap();
    assert_eq!(pkg.content.to_string(), source);
    let saved = std::fs::read_to_string(path).unwrap();
    let expected = r#"{"3":"three","name":"a","version":"1","zz":{"1":2,"9":1},"aa":0}"#;
    assert_eq!(crate::parse(&saved).unwrap().to_string(), expected);
}
