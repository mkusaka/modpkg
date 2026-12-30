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
        self.names_with_bundle_status(node, || self.override_bundle_member(node))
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
                !node
                    .check_dependency(Some(&edge.spec), edge.accept(source))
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
                // Only the project and its declared workspace targets
                // outrank ordinary incoming declarations. A file-linked
                // package can be a top without being either of these.
                if source.is_top() && (self.is_project_root(source) || self.is_workspace(source)) {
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
    // npm reify.js uses valid incoming edges, not a hoisted node's parent,
    // when deciding whether a workspace supplied the source directly.
    pub(crate) fn workspace_source(&self, node: &Node) -> Option<std::sync::Arc<String>> {
        let resolved = node.package["resolved"].as_str()?;
        if !(resolved.starts_with("http") || resolved.starts_with("git+")) {
            return None;
        }
        node.edges_in.iter().find_map(|(from, name)| {
            if from.is_empty() || name != &node.name {
                return None;
            }
            let owner = self.inventory.get(from)?;
            if !owner.is_top() || !self.is_workspace(owner) {
                return None;
            }
            let edge = owner.edges_out.get(name)?;
            if edge.raw_spec != edge.spec
                || edge.to.as_deref() != Some(node.location.as_str())
                || ![
                    "dependencies",
                    "devDependencies",
                    "optionalDependencies",
                    "peerDependencies",
                ]
                .iter()
                .any(|field| {
                    (*field != "peerDependencies" || edge.peer())
                        && owner.package[*field][name.as_str()].as_str()
                            == Some(edge.raw_spec.as_str())
                })
            {
                return None;
            }
            let request = resolve(Some(name), &edge.spec, Path::new(".")).ok()?;
            if !matches!(request.kind, Kind::Git | Kind::Remote)
                || !node.dep_valid(&edge.spec)
                || !self.edge_valid(edge)
            {
                return None;
            }
            Some(std::sync::Arc::new(edge.spec.clone()))
        })
    }

    pub(crate) fn carry_registry_names(&mut self) {
        let workspaces = self
            .root()
            .is_some_and(|root| root.edges_out.values().any(|edge| edge.workspace()));
        // Only derived request identities change. No nodes or edges are
        // inserted, removed or reordered, and validation never reads these
        // fields. Keep one node's results live instead of copying every key.
        for index in 0..self.inventory.nodes.len() {
            let node = &self.inventory.nodes[index];
            let request = if workspaces {
                self.workspace_source(node)
            } else {
                None
            };
            let registry = node.package["resolved"]
                .as_str()
                .is_some_and(|s| s.starts_with("http"))
                || (!node.is_top()
                    && node.target.is_none()
                    && node.package.get("resolved").is_none()
                    && !self.is_archive_member(node));
            let names = if registry {
                self.registry_package_names(node)
            } else {
                Vec::new()
            };
            let node = &mut self.inventory.nodes[index];
            node.set_workspace_source(request);
            node.registry_names = names;
        }
    }
}

impl Node {
    /// Copy the validated request identities onto a physical store node.
    /// The destination's own package metadata cannot nominate a registry.
    pub fn carry_registry_names_to(&self, store: &mut Node) {
        store.registry_names.clone_from(&self.registry_names);
        self.copy_workspace_source_to(store);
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
            tree.override_bundle_member(node)
        });
        assert_eq!(names, ["example"]);
        assert_eq!(lookups, expected);
    }
}

#[cfg(test)]
#[test]
fn workspace_source_follows_the_resolved_edge_and_clears_stale_authority() {
    let url = "https://workspace.invalid/demo.tgz";
    let mut data = serde_json::json!({"lockfileVersion":3,"packages":{
        "":{"name":"app","workspaces":["packages/*"]},
        "node_modules/member":{"resolved":"packages/member","link":true},
        "packages/member":{"name":"member","version":"1.0.0","dependencies":{"demo":url}},
        "node_modules/demo":{"version":"1.0.0","resolved":url},
        "packages/member/node_modules/demo":{"version":"1.0.0","resolved":url}
    }});
    let outer = "node_modules/demo";
    let inner = "packages/member/node_modules/demo";
    for nested in [true, false] {
        if !nested {
            data["packages"]
                .as_object_mut()
                .unwrap()
                .shift_remove(inner);
        }
        let lock = crate::Shrinkwrap::from_json(data.clone()).unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.carry_registry_names();
        let selected = if nested { inner } else { outer };
        assert_eq!(tree.inventory.nodes[selected].workspace_source(), Some(url));
        if nested {
            assert_eq!(tree.inventory.nodes[outer].workspace_source(), None);
        }
        // A previously authorized node can outlive its workspace edge.
        tree.inventory.nodes[""].edges_out.clear();
        tree.carry_registry_names();
        assert_eq!(tree.inventory.nodes[selected].workspace_source(), None);
    }
}
