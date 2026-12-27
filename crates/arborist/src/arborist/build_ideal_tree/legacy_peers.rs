//! A v1 lock lacks peer declarations. npm shows conflicts discovered by
//! supplemental metadata without silently moving previously locked packages.
//! Attach the diagnostic edges only to the read-only ideal preview.
use crate::{Error, Node, Tree};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Supplement {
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

    pub(super) fn apply(self, tree: &mut Tree) -> Result<(), Error> {
        if self.manifests.is_empty() {
            return Ok(());
        }
        for node in tree.inventory.nodes.values_mut() {
            if node.is_top() || node.target.is_some() || node.package["inBundle"] == true {
                continue;
            }
            let Some(pkg) = self
                .manifests
                .get(node.package_name())
                .and_then(|versions| versions.get(node.version.as_deref()?))
            else {
                continue;
            };
            if !crate::diff::same_source(pkg, &node.package) {
                continue;
            }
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
