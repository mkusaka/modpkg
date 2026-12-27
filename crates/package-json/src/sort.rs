//! Top-level field order from @npmcli/package-json lib/sort.js.
use crate::PackageJson;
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
        let mut sorted = self.content.clone();
        let map = sorted
            .as_object_mut()
            .ok_or_else(|| io::Error::other("Content data must be an object"))?;
        let mut remaining = std::mem::take(map);
        for &name in FIELDS {
            if let Some(value) = remaining.shift_remove(name) {
                map.insert(name.into(), value);
            }
        }
        map.extend(remaining);
        let previous = std::mem::replace(&mut self.content, sorted);
        let result = self.save();
        self.content = previous;
        result
    }
}
