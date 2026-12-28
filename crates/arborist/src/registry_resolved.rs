//! npm/cli workspaces/arborist/lib/{registry-resolved,registry-package-name}.js.
use crate::{Arborist, Node, Tree};
use modpkg_npm_package_arg::{resolve, Kind};
pub use modpkg_pacote::remote::registry_resolved;
use std::{collections::BTreeSet, path::Path};

impl Arborist {
    /// Compute the pacote argument from reify's extractOrLink without changing
    /// the lock entry. This is a plan, not authorization to download a source.
    /// Callers must check the source type, origin and integrity before use.
    pub fn extraction_spec(&self, node: &Node) -> Option<String> {
        node.dispatch_extraction(
            self.registry(),
            self.replace_registry_host(),
            |_| {},
            |name, source| format!("{name}@{source}"),
        )
    }
}

impl Node {
    /// Dispatch npm's extractOrLink request for a non-link dependency.
    /// The caller selects the registry from validated dependency edges.
    /// The transport must independently enforce origin and integrity policy.
    /// An unrecognized source produces a warning and no transport request.
    pub fn dispatch_extraction<T>(
        &self,
        registry: &str,
        replace: &str,
        warn: impl FnOnce(&str),
        extract: impl FnOnce(&str, &str) -> T,
    ) -> Option<T> {
        if self.location.is_empty() || self.target.is_some() {
            return None;
        }
        if let Some(raw) = self.package.get("resolved") {
            if let Some(source) = raw
                .as_str()
                .and_then(|url| registry_resolved(url, registry, replace))
            {
                return Some(extract(&self.name, &source));
            }
        } else if let (Some(name), Some(version)) = (
            self.package["name"].as_str().filter(|s| !s.is_empty()),
            self.version.as_deref().filter(|s| !s.is_empty()),
        ) {
            return Some(extract(name, version));
        }
        warn(concat!(
            "invalid or damaged lockfile detected\n",
            "please re-try this operation once it completes\n",
            "so that the damage can be corrected, or perform\n",
            "a fresh install with no lockfile if the problem persists."
        ));
        None
    }
}

impl Tree {
    /// Use trusted dependency names, never a tarball's self-reported package name.
    pub fn registry_package_names(&self, node: &Node) -> Vec<String> {
        self.names_with_bundle_status(node, || self.is_archive_member(node))
    }

    fn names_with_bundle_status(&self, node: &Node, bundled: impl FnOnce() -> bool) -> Vec<String> {
        let (mut roots, mut names, mut peers, mut aliases) = (
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        );
        let bundled = bundled();
        for (location, key) in &node.edges_in {
            let Some(source) = self.inventory.get(location) else {
                return vec![];
            };
            let Some(edge) = source.edges_out.get(key) else {
                return vec![];
            };
            if !self.edge_valid(edge) {
                continue;
            }
            let fallback = || {
                let accept = source.package["acceptDependencies"][key.as_str()].as_str();
                !node
                    .check_dependency(Some(&edge.spec), accept)
                    .unwrap_or(false)
            };
            let requested = if bundled || (edge.override_key.is_some() && fallback()) {
                &edge.raw_spec
            } else {
                &edge.spec
            };
            let Ok(spec) = resolve(Some(key), requested, Path::new(".")) else {
                return vec![];
            };
            if spec.registry != Some(true) {
                return vec![];
            }
            let alias = spec.kind == Kind::Alias;
            let Some(name) = spec.sub_spec.as_deref().unwrap_or(&spec).name.as_ref() else {
                return vec![];
            };
            if alias {
                aliases.insert(name.clone());
            }
            if edge.peer() && !alias {
                peers.insert(name.clone());
            } else {
                names.insert(name.clone());
                if source.is_top() {
                    roots.insert(name.clone());
                }
            }
        }
        let mut chosen = if !roots.is_empty() {
            roots
        } else if !names.is_empty() {
            names
        } else {
            peers
        };
        chosen.extend(aliases);
        chosen.into_iter().collect()
    }
    pub(crate) fn carry_registry_names(&mut self) {
        let trusted: Vec<_> = self
            .inventory
            .iter()
            .filter(|(_, n)| {
                n.package["resolved"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("http"))
                    || (!n.is_top()
                        && n.target.is_none()
                        && n.package.get("resolved").is_none()
                        && !self.is_archive_member(n))
            })
            .map(|(location, node)| (location.to_owned(), self.registry_package_names(node)))
            .collect();
        for (location, names) in trusted {
            self.inventory.nodes[&location].registry_names = names;
        }
    }
}

impl Node {
    /// Copy the validated request identities onto a physical store node.
    /// The destination's own package metadata cannot nominate a registry.
    pub fn carry_registry_names_to(&self, store: &mut Node) {
        store.registry_names.clone_from(&self.registry_names);
    }
}

#[cfg(test)]
#[test]
fn bundle_lookup_once() {
    let data = serde_json::json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"example":"1.0.0"}},
        "node_modules/example":{"version":"1.0.0"},
        "node_modules/a":{"version":"1.0.0","dependencies":{"example":"*"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"example":"*"}}
    }});
    let lock = crate::Shrinkwrap::from_json(data).unwrap();
    let tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let node = tree.inventory.get("node_modules/example").unwrap();
    assert_eq!(node.edges_in.len(), 3);
    let mut lookups = 0;
    for expected in 1..=2 {
        let names = tree.names_with_bundle_status(node, || {
            lookups += 1;
            tree.is_archive_member(node)
        });
        assert_eq!(names, ["example"]);
        assert_eq!(lookups, expected);
    }
}
