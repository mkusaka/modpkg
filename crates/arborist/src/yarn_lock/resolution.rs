//! Companion lockfile handling from npm/cli workspaces/arborist/lib/shrinkwrap.js.
use super::YarnLock;
use crate::{consistent_resolve::consistent_resolve, Edge, Error, Shrinkwrap, Tree};
use serde_json::Value;
use std::{fs, io::Write, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    pub raw: String,
    pub resolved: Option<String>,
    pub integrity: Option<String>,
}

fn registry_url(url: &str) -> String {
    for base in [
        "https://registry.yarnpkg.com/",
        "http://registry.yarnpkg.com/",
    ] {
        if let Some(path) = url.strip_prefix(base) {
            return format!("https://registry.npmjs.org/{path}");
        }
    }
    url.into()
}

impl Shrinkwrap {
    pub(crate) fn no_npm_lock(root: &Path) -> bool {
        ["package-lock.json", "npm-shrinkwrap.json"]
            .iter()
            .all(|name| {
                root.join(name)
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            })
    }

    /// A present but unreadable/invalid v1 document does not prevent npm installs.
    pub fn load_yarn(root: &Path) -> Option<YarnLock> {
        let path = root.join("yarn.lock");
        if !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let bytes = fs::read_to_string(path).ok()?;
        Some(YarnLock::parse(&bytes).unwrap_or_default())
    }

    pub fn save_yarn(root: &Path, lock: &YarnLock) -> std::io::Result<()> {
        if !lock.is_empty() {
            let path = root.join("yarn.lock");
            let mut file = tempfile::NamedTempFile::new_in(root)?;
            write!(file, "{lock}")?;
            if let Ok(metadata) = path.symlink_metadata() {
                if !metadata.is_file() {
                    return Err(std::io::Error::other("Unexpected yarn.lock file type"));
                }
                file.as_file().set_permissions(metadata.permissions())?;
            }
            file.persist(path)?;
        }
        Ok(())
    }

    pub fn check_yarn_lock(
        yarn: Option<&YarnLock>,
        loaded_from_disk: bool,
        raw: &str,
    ) -> Resolution {
        let original = || Resolution {
            raw: raw.into(),
            resolved: None,
            integrity: None,
        };
        let Some(entry) = yarn.filter(|_| !loaded_from_disk).and_then(|y| y.get(raw)) else {
            return original();
        };
        let Some(version) = entry.fields.get("version").and_then(Value::as_str) else {
            return original();
        };
        let Some(url) = entry.fields.get("resolved").and_then(Value::as_str) else {
            return original();
        };
        let Ok(spec) = modpkg_npm_package_arg::npa(raw, Path::new(".")) else {
            return original();
        };
        let Some(name) = spec.name else {
            return original();
        };
        if version.is_empty() || url.is_empty() {
            return original();
        }
        let resolved = registry_url(url);
        let mut selected = url.to_owned();
        let path = resolved
            .strip_prefix("https://registry.npmjs.org/")
            .or_else(|| resolved.strip_prefix("http://registry.npmjs.org/"));
        if let Some((package, file)) = path
            .filter(|_| spec.registry == Some(true))
            .and_then(|s| s.split_once("/-/"))
        {
            let leaf = package.rsplit('/').next().unwrap_or("");
            if let Some(pin) = file
                .strip_prefix(leaf)
                .and_then(|s| s.strip_prefix('-'))
                .and_then(|s| s.strip_suffix(".tgz"))
                .filter(|v| modpkg_node_semver::valid(v).is_some())
            {
                selected = if package == name && pin == version {
                    pin.into()
                } else {
                    format!("npm:{package}@{pin}")
                };
            }
        }
        Resolution {
            raw: format!("{name}@{selected}"),
            resolved: Some(resolved),
            integrity: entry
                .fields
                .get("integrity")
                .and_then(Value::as_str)
                .map(String::from),
        }
    }
}

impl YarnLock {
    /// Only a satisfying registry pin can replace a registry range. Keep the
    /// caller's registry, cutoff, and credential policy for the actual fetch.
    pub(crate) fn fetch(
        &self,
        edge: &Edge,
        fetch: &mut impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Value, Error> {
        let raw = format!("{}@{}", edge.name, edge.spec);
        let hint = Shrinkwrap::check_yarn_lock(Some(self), false, &raw);
        let Some(pin) = hint.raw.strip_prefix(&format!("{}@", edge.name)) else {
            return fetch(edge);
        };
        if hint.resolved.is_none()
            || !modpkg_node_semver::satisfies(pin, &edge.spec)
            || modpkg_node_semver::valid(pin).is_none()
        {
            return fetch(edge);
        }
        let mut pinned = edge.clone();
        pinned.spec = pin.into();
        let mut result = fetch(&pinned)?;
        if result["version"] != pin {
            return Err(Error::new(
                "ETARGET",
                "Unexpected version for yarn.lock pin",
            ));
        }
        if let Some(expected) = hint.integrity {
            let actual = result["integrity"]
                .as_str()
                .or_else(|| result["dist"]["integrity"].as_str());
            if let Some(actual) = actual {
                let matches = modpkg_ssri::Integrity::parse(&expected)
                    .ok()
                    .zip(modpkg_ssri::Integrity::parse(actual).ok())
                    .is_some_and(|(a, b)| a.matches(&b).is_some());
                if !matches {
                    return Err(Error::new("EINTEGRITY", "yarn.lock integrity mismatch"));
                }
            } else {
                modpkg_ssri::Integrity::parse(&expected)
                    .map_err(|_| Error::new("EINTEGRITY", "Invalid yarn.lock integrity"))?;
                result["integrity"] = expected.into();
            }
        }
        Ok(result)
    }

    pub fn decorate(&self, root: &Path, tree: &mut Tree) {
        let display = tree.inventory.scanned_packages && tree.inventory.inspection_base.is_some();
        let mut updates = Vec::new();
        for (_, parent) in tree.inventory.iter() {
            for edge in parent.edges_out.values() {
                let key = format!("{}@{}", edge.name, edge.spec);
                let Some(entry) = self.get(&key) else {
                    continue;
                };
                if let Some(to) = edge.to.as_deref().filter(|_| tree.edge_valid(edge)) {
                    updates.push((to.to_owned(), entry));
                }
            }
        }
        for (to, entry) in updates {
            let Some(node) = tree.inventory.nodes.get_mut(&to) else {
                continue;
            };
            // Link.resolved is the link's own file: destination, not a
            // missing archive URL to be filled from the target's manifest.
            if display && node.target.is_some() {
                continue;
            }
            let data = &entry.fields;
            let pkg = &node.package;
            let mismatch = |key: &str| {
                pkg.get(key)
                    .and_then(Value::as_str)
                    .zip(data.get(key).and_then(Value::as_str))
                    .is_some_and(|(a, b)| a != b)
            };
            if mismatch("version") || mismatch("integrity") {
                continue;
            }
            // addEdge compares the original registry host before rewriting
            // a new resolution. File pins still need equivalent path forms.
            let source = consistent_resolve(data.get("resolved"), root, None, false);
            if let Some((live, pin)) = pkg["resolved"].as_str().zip(source.as_deref()) {
                let matches = if display {
                    live == pin
                } else {
                    live == registry_url(pin)
                };
                if !matches {
                    continue;
                }
            }
            if let Some(pin) = source.filter(|_| pkg["resolved"].is_null()) {
                node.package["resolved"] = registry_url(&pin).into();
            }
            if node.package["integrity"].is_null() {
                if let Some(value) = data.get("integrity").filter(|v| v.is_string()) {
                    node.package["integrity"] = value.clone();
                }
            }
        }
    }
}
