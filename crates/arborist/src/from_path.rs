//! Arborist lib/from-path.js. A resolution base does not authorize file access.
use crate::{Edge, Node};
use modpkg_npm_package_arg::{npa, Error, Kind};
use std::path::{Path, PathBuf};

impl Node {
    pub fn from_path(
        &self,
        root: &Path,
        edge: Option<&Edge>,
        source_root: Option<&Path>,
    ) -> Result<PathBuf, Error> {
        if edge.is_some_and(|e| e.override_key.is_some() && !e.spec.is_empty()) {
            return Ok(source_root.unwrap_or(root).to_owned());
        }
        if let Some(raw) = self.package["resolved"].as_str().filter(|s| !s.is_empty()) {
            let spec = npa(raw, root)?;
            if spec.kind == Kind::File {
                let path = spec.fetch_spec.as_deref().map(Path::new);
                if let Some(parent) = path.and_then(Path::parent) {
                    return Ok(parent.to_owned());
                }
            }
        }
        Ok(root.join(self.target.as_deref().unwrap_or(&self.location)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolution_bases() {
        let root = std::path::absolute("/some").unwrap();
        let installed = "path/to/install/target";
        let remote = "https://registry.com/package.tgz";
        for (location, resolved, expected) in [
            ("path", None, "path"),
            (
                "path/to/directory",
                Some("file:/dont/use/this"),
                "path/to/directory",
            ),
            (installed, Some("file:/some/path/to/file.tgz"), "path/to"),
            (installed, Some(remote), installed),
        ] {
            let node = Node::new(location, json!({"resolved":resolved})).unwrap();
            let base = node.from_path(&root, None, None).unwrap();
            assert_eq!(base, root.join(expected));
        }
    }

    #[test]
    fn override_roots() {
        let root = Path::new("/some/root");
        let other = Path::new("/some");
        let mut node = Node::new("red/herring", json!({"dependencies":{"foo":"1"}})).unwrap();
        let edge = node.edges_out.get_mut("foo").unwrap();
        edge.spec = "foo@2".into();
        edge.override_key = Some("*".into());
        let edge = Some(&node.edges_out["foo"]);
        assert_eq!(node.from_path(root, edge, None).unwrap(), root);
        assert_eq!(node.from_path(other, edge, Some(root)).unwrap(), root);
    }
}
