//! npm/cli workspaces/arborist/lib/{registry-resolved,registry-package-name}.js.
use crate::{Node, Tree};
use modpkg_npm_package_arg::{resolve, Kind};
pub use modpkg_pacote::remote::registry_resolved;
use std::{collections::BTreeSet, path::Path};

impl Tree {
    /// Use trusted dependency names, never a tarball's self-reported package name.
    pub fn registry_package_names(&self, node: &Node) -> Vec<String> {
        let (mut roots, mut names, mut peers, mut aliases) = (
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        );
        let bundled = self.is_archive_member(node);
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
