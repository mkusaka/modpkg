//! Per-invocation authorization for explicit file: package arguments.
use super::{Arborist, Error, Node, Path, PathBuf, Tree};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Directories {
    root: PathBuf,
    siblings: BTreeMap<String, PathBuf>,
}

impl Directories {
    fn sibling(&self, spec: &str) -> Option<(&str, &Path)> {
        let raw = spec.strip_prefix("file:").unwrap_or(spec);
        self.siblings
            .get_key_value(raw)
            .map(|(key, path)| (key.as_str(), path.as_path()))
    }

    pub(super) fn source(
        &self,
        project: &Path,
        spec: &str,
    ) -> Option<Result<(String, PathBuf), Error>> {
        let (relative, expected) = self.sibling(spec)?;
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        if project.canonicalize().ok().as_ref() != Some(&self.root)
            || expected.canonicalize().ok().as_deref() != Some(expected)
            || !expected.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            return Some(Err(invalid()));
        }
        Some(Ok((relative.to_owned(), expected.to_owned())))
    }

    pub(in crate::arborist) fn allows_location(&self, root: &Path, location: &str) -> bool {
        self.source(root, location).is_some_and(|s| s.is_ok())
    }

    // Only a direct root request or a previously approved copy may
    // reference another explicitly allowed sibling. Never grant access
    // based on the requesting package's own resolved URL.
    pub(crate) fn matches(&self, edge: &crate::Edge, parent: &Node, target: &Node) -> bool {
        if edge.raw_spec != edge.spec || edge.workspace() || edge.override_key.is_some() {
            return false;
        }
        let Some((key, _)) = self.sibling(&edge.spec) else {
            return false;
        };
        if !parent.location.is_empty()
            && !parent.package["resolved"]
                .as_str()
                .is_some_and(|url| self.sibling(url).is_some() && url.starts_with("file:"))
        {
            return false;
        }
        target.location == format!("node_modules/{}", edge.name)
            && (target.target.as_deref() == Some(key)
                || target.target.is_none()
                    && target.package["resolved"]
                        .as_str()
                        .and_then(|url| url.strip_prefix("file:"))
                        == Some(key))
    }
}

impl Arborist {
    pub(in crate::arborist) fn directory_argument(&self, spec: &str) -> Result<String, Error> {
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        let raw = spec.strip_prefix("file:").unwrap_or(spec);
        let path = Path::new(raw);
        if !path.is_absolute() {
            return Ok(raw.to_owned());
        }
        let project = std::path::absolute(&self.path).map_err(|_| invalid())?;
        let root = self.path.canonicalize().map_err(|_| invalid())?;
        if let Ok(value) = path
            .strip_prefix(&project)
            .or_else(|_| path.strip_prefix(&root))
        {
            return Ok(value.to_str().ok_or_else(invalid)?.replace('\\', "/"));
        }
        let outer = project.parent().ok_or_else(invalid)?;
        let name = path.strip_prefix(outer).map_err(|_| invalid())?;
        Ok(format!("../{}", name.to_str().ok_or_else(invalid)?))
    }

    /// Authorize one package directory for this operation. A sibling must
    /// be named explicitly and cannot grant access to any other directory.
    /// Absolute arguments are returned as portable file: request paths.
    pub fn authorize_directory(&mut self, spec: &str) -> Result<String, Error> {
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        let root = self.path.canonicalize().map_err(|_| invalid())?;
        let relative = self.directory_argument(spec)?;
        let mut sibling = None;
        let location = if let Some(name) = relative.strip_prefix("../") {
            if name.is_empty()
                || name.starts_with('.')
                || name.ends_with([' ', '.'])
                || name.contains(['/', '\\', ':', '\0'])
                || name.eq_ignore_ascii_case("node_modules")
            {
                return Err(invalid());
            }
            let source = root.parent().ok_or_else(invalid)?.join(name);
            if source == root
                || source.canonicalize().map_err(|_| invalid())? != source
                || !source.symlink_metadata().is_ok_and(|m| m.is_dir())
            {
                return Err(invalid());
            }
            sibling = Some(source);
            relative
        } else {
            self.local_path(&relative)?.0
        };
        let dirs = self.directories.get_or_insert_with(|| {
            Arc::new(Directories {
                root,
                siblings: BTreeMap::new(),
            })
        });
        if let Some(source) = sibling {
            Arc::make_mut(dirs).siblings.insert(location.clone(), source);
        }
        Ok(location)
    }

    /// A validated ideal tree can pass its caller's directory permissions
    /// to reification. A tree loaded from a lock has no such permissions.
    pub fn with_ideal_directories(mut self, ideal: Option<&Tree>) -> Self {
        self.directories = ideal
            .and_then(Tree::root)
            .and_then(|n| n.directories.clone());
        self
    }
}
