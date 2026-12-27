//! Registry manifests can refer to subdirectories of their own tarball.
//! npm represents these as links before extraction. Never resolve such
//! requests against local files or use them to authorize an install.
use super::IdealPreview;
use crate::{Edge, Error, Node, Tree};
use serde_json::json;

impl Tree {
    fn metadata_link_target(&self, edge: &Edge) -> Option<String> {
        if !edge.prod()
            || edge.raw_spec != edge.spec
            || !edge.spec.starts_with("file:")
            || !edge.from.starts_with("node_modules/")
        {
            return None;
        }
        let owner = self.inventory.get(&edge.from)?;
        let url = owner.package["resolved"].as_str()?;
        let remote = url.starts_with("https://") || url.starts_with("http://");
        if !remote || owner.inert() || owner.bundles(&edge.name) {
            return None;
        }
        let child = crate::arborist::local::directory_request("", &edge.spec)?;
        Some(format!("{}/{child}", edge.from))
    }

    pub(super) fn pending_metadata_link(&self, edge: &Edge) -> Option<String> {
        if edge.to.is_some() {
            return None;
        }
        self.metadata_link_target(edge)
    }
}

impl IdealPreview {
    pub(super) fn with_metadata_links(mut tree: Tree) -> Result<Self, Error> {
        let mut links = Vec::new();
        for (_, owner) in tree.inventory.iter() {
            for edge in owner.edges_out.values() {
                if let Some(target) = tree.pending_metadata_link(edge) {
                    links.push((edge.name.clone(), target));
                }
            }
        }
        if links.is_empty() {
            return Ok(Self(tree));
        }
        for (name, target) in links {
            let location = format!("node_modules/{name}");
            crate::arborist::reify::validate_parents(&location, |key| key == location)?;
            let occupied = |key: &str| tree.inventory.get(key).is_some();
            if occupied(&location) || occupied(&target) {
                return Err(Error::new("ERESOLVE", format!("Conflicting link: {name}")));
            }
            let mut child = Node::new(&target, json!({"name":name}))?;
            child.name.clone_from(&name);
            let mut link = Node::new(&location, json!({"name":name}))?;
            let from = std::path::Path::new(&location).parent().unwrap();
            let relative = crate::relpath::relpath(from, std::path::Path::new(&target));
            link.package["resolved"] = format!("file:{relative}").into();
            link.target = Some(target);
            tree.inventory.add(child);
            tree.inventory.add(link);
        }
        tree.resolve_edges();
        Ok(Self(tree))
    }

    /// Metadata links only exist in the preview, before the package has
    /// been extracted. The installable tree's directory checks still apply.
    pub fn edge_valid(&self, edge: &Edge) -> bool {
        if self.0.edge_valid(edge) {
            return true;
        }
        let Some(target) = self.0.metadata_link_target(edge) else {
            return false;
        };
        edge.to
            .as_deref()
            .and_then(|to| self.inventory.get(to))
            .filter(|node| node.name == edge.name)
            .is_some_and(|node| node.target.as_ref() == Some(&target))
    }
}
