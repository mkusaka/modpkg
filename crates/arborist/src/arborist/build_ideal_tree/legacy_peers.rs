//! A v1 lock lacks peer declarations. npm shows conflicts discovered by
//! supplemental metadata without silently moving previously locked packages.
//! Attach the diagnostic edges only to the read-only ideal preview.
use crate::{Edge, Error, Node, Tree};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Supplement {
    bundled: HashMap<String, Value>,
    manifests: HashMap<String, HashMap<String, Value>>,
}

impl Supplement {
    pub(super) fn record(&mut self, pkg: &Value) {
        if !pkg["peerDependencies"].is_object() || !pkg["integrity"].is_string() {
            return;
        }
        let (Some(name), Some(version)) = (pkg["name"].as_str(), pkg["version"].as_str()) else {
            return;
        };
        self.manifests
            .entry(name.to_owned())
            .or_default()
            .insert(version.to_owned(), pkg.clone());
    }

    // A v1 bundled member is stored inside the parent tarball, without
    // its own resolved URL or SRI. Look up declarations only after placement,
    // scoped to a locked member and an exact registry version. These hints
    // are never used to fetch an archive, run scripts or change the lock.
    pub(super) fn record_bundled(
        &mut self,
        tree: &Tree,
        fetch: &mut impl FnMut(&Edge) -> Result<Value, Error>,
    ) {
        for (location, node) in tree.inventory.iter() {
            if !tree.is_archive_member(node)
                || node.package["resolved"].is_string()
                || node.package["integrity"].is_string()
                || node.name != node.package_name()
            {
                continue;
            }
            let Some(request) = tree.legacy_request(node, true) else {
                continue;
            };
            if Some(request.spec.as_str()) != node.version.as_deref() {
                continue;
            }
            let Ok(pkg) = fetch(&request) else {
                continue;
            };
            if pkg["name"] == node.package_name()
                && pkg["version"] == node.package["version"]
                && pkg["peerDependencies"].is_object()
            {
                self.bundled.insert(location.to_owned(), pkg);
            }
        }
    }

    pub(super) fn apply(self, tree: &mut Tree) -> Result<(), Error> {
        if self.manifests.is_empty() && self.bundled.is_empty() {
            return Ok(());
        }
        for node in tree.inventory.nodes.values_mut() {
            if node.is_top() || node.target.is_some() {
                continue;
            }
            let pkg = if node.package["inBundle"] == true {
                self.bundled.get(&node.location)
            } else {
                self.manifests
                    .get(node.package_name())
                    .and_then(|versions| versions.get(node.version.as_deref()?))
                    .filter(|pkg| crate::diff::same_source(pkg, &node.package))
            };
            let Some(pkg) = pkg else {
                continue;
            };
            for field in ["peerDependencies", "peerDependenciesMeta"] {
                if node.package.get(field).is_none() && pkg[field].is_object() {
                    node.package[field] = pkg[field].clone();
                }
            }
            let augmented = Node::new(&node.location, node.package.clone())?;
            for (name, edge) in augmented.edges_out {
                if edge.peer() {
                    node.edges_out.entry(name).or_insert(edge);
                }
            }
        }
        tree.resolve_edges();
        Ok(())
    }
}
