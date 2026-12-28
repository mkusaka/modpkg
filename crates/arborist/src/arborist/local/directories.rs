//! Per-invocation authorization for explicit file: package arguments.
use super::{Arborist, Error, Node, Path, PathBuf, Tree};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Directories {
    root: PathBuf,
    siblings: BTreeMap<String, PathBuf>,
    arguments: BTreeMap<PathBuf, String>,
    pub(in crate::arborist) follow: bool,
}

impl Directories {
    pub(in crate::arborist) fn sibling(&self, spec: &str) -> Option<(&str, &Path)> {
        let raw = spec.strip_prefix("file:").unwrap_or(spec);
        self.siblings
            .get_key_value(raw.trim_end_matches('/'))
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

    // A workspace path is relative to the member. Strip only its exact
    // number of parent steps before matching an explicitly authorized
    // sibling. Never normalize a segment away or infer authority from a link.
    pub(crate) fn workspace_sibling(&self, root: &Node, edge: &crate::Edge) -> Option<&str> {
        if edge.from.is_empty()
            || edge.raw_spec != edge.spec
            || edge.override_key.is_some()
            || edge.workspace()
            || !root.edges_out.values().any(|member| {
                member.workspace() && member.spec.strip_prefix("file:") == Some(edge.from.as_str())
            })
        {
            return None;
        }
        let mut spec = edge.spec.strip_prefix("file:")?;
        for _ in edge.from.split('/') {
            spec = spec.strip_prefix("../")?;
        }
        if spec.strip_prefix("../")? != edge.name {
            return None;
        }
        self.sibling(spec).map(|(key, _)| key)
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
        if let Some(dirs) = &self.directories {
            if let Some(target) = dirs.arguments.get(path) {
                let expected = dirs.siblings.get(target).ok_or_else(invalid)?;
                if !path.is_symlink() || path.canonicalize().ok().as_ref() != Some(expected) {
                    return Err(invalid());
                }
                return Ok(target.clone());
            }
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
        self.authorize_directory_source(spec, self.install_links)
    }

    fn authorize_directory_source(&mut self, spec: &str, copy: bool) -> Result<String, Error> {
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
            let location = self.local_path(&relative)?.0;
            // In-project copies need no sibling authorization. Creating an
            // empty external-directory context here would incorrectly turn
            // an explicit file: request into a link under --install-links.
            if copy {
                return Ok(location);
            }
            location
        };
        let dirs = self.directories.get_or_insert_with(|| {
            Arc::new(Directories {
                root,
                siblings: BTreeMap::new(),
                arguments: BTreeMap::new(),
                follow: false,
            })
        });
        if let Some(source) = sibling {
            Arc::make_mut(dirs)
                .siblings
                .insert(location.clone(), source);
        }
        Ok(location)
    }

    /// Resolve one parent-relative directory within a caller-selected
    /// workspace boundary. The argument is explicit; neither a manifest
    /// nor a lockfile selects the boundary or authorizes another package.
    pub fn authorize_directory_within(
        &mut self,
        boundary: &Path,
        spec: &str,
    ) -> Result<String, Error> {
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        let root = self.path.canonicalize().map_err(|_| invalid())?;
        let boundary = boundary.canonicalize().map_err(|_| invalid())?;
        let relative = spec
            .strip_prefix("file:")
            .unwrap_or(spec)
            .trim_end_matches('/');
        let external = relative == ".." || relative.starts_with("../");
        if !root.starts_with(&boundary) || !external || self.install_links {
            return Err(invalid());
        }
        let mut source = root.clone();
        let mut ascending = true;
        for part in relative.split('/') {
            if part == ".." && ascending {
                if source == boundary || !source.pop() {
                    return Err(invalid());
                }
            } else {
                ascending = false;
                if part.is_empty()
                    || part.starts_with('.')
                    || part.ends_with([' ', '.'])
                    || part.contains(['\\', ':', '\0'])
                    || part.eq_ignore_ascii_case("node_modules")
                {
                    return Err(invalid());
                }
                source.push(part);
            }
        }
        if source.parent().is_none()
            || source.starts_with(&root)
            || crate::relpath::relpath(&root, &source) != relative
            || source.canonicalize().map_err(|_| invalid())? != source
            || !source.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            return Err(invalid());
        }
        let dirs = self.directories.get_or_insert_with(|| {
            Arc::new(Directories {
                root,
                siblings: BTreeMap::new(),
                arguments: BTreeMap::new(),
                follow: false,
            })
        });
        Arc::make_mut(dirs).siblings.insert(relative.into(), source);
        Ok(relative.into())
    }

    /// npm link can pass an absolute argument naming a symlink in a
    /// global prefix. Authorize only that argument and its specific final
    /// destination, never an implicit manifest or lockfile symlink.
    pub fn authorize_link_argument(
        &mut self,
        boundary: &Path,
        argument: &Path,
    ) -> Result<String, Error> {
        let invalid = || Error::new("EINVALIDLOCATION", argument.display().to_string());
        if !argument.is_absolute() || !argument.is_symlink() {
            return Err(invalid());
        }
        let boundary = boundary.canonicalize().map_err(|_| invalid())?;
        let parent = argument.parent().ok_or_else(invalid)?;
        let parent = parent.canonicalize().map_err(|_| invalid())?;
        let root = self.path.canonicalize().map_err(|_| invalid())?;
        let target = argument.canonicalize().map_err(|_| invalid())?;
        if !parent.starts_with(&boundary)
            || !root.starts_with(&boundary)
            || !target.starts_with(&boundary)
            || root.starts_with(&target)
            || !target.is_dir()
        {
            return Err(invalid());
        }
        let relative = crate::relpath::relpath(&root, &target);
        if relative.starts_with("../") {
            self.authorize_directory_within(&boundary, &relative)?;
        } else {
            // An explicit link argument still needs its validated mapping,
            // even if ordinary file requests would be packed as copies.
            self.authorize_directory_source(&relative, false)?;
        }
        let dirs = Arc::make_mut(self.directories.as_mut().ok_or_else(invalid)?);
        dirs.siblings.insert(relative.clone(), target);
        dirs.arguments.insert(argument.to_owned(), relative.clone());
        Ok(relative)
    }

    pub(super) fn external_name(&self, target: &str) -> Option<&str> {
        self.directories
            .as_ref()?
            .sibling(target)?
            .1
            .file_name()?
            .to_str()
    }

    /// Follow dependencies inside explicitly authorized external packages
    /// during inspection. Each destination still needs its own permission.
    pub fn follow_authorized_directories(&mut self, enabled: bool) -> Result<(), Error> {
        let dirs = self
            .directories
            .as_mut()
            .ok_or_else(|| Error::new("EALLOWDIRECTORY", "No approved directories"))?;
        Arc::make_mut(dirs).follow = enabled;
        Ok(())
    }

    /// A validated ideal tree can pass its caller's directory permissions
    /// to reification. A tree loaded from a lock has no such permissions.
    pub fn with_ideal_directories(mut self, ideal: Option<&Tree>) -> Self {
        self.directories = ideal
            .and_then(Tree::root)
            .and_then(Node::directories)
            .cloned();
        self
    }
}

#[test]
fn store_requests_and_local_directory_grants_remain_independent() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("dep")).unwrap();
    let mut arb = Arborist::new(root.path());
    arb.authorize_directory("file:dep").unwrap();
    let mut owner = Node::new("", serde_json::json!({})).unwrap();
    let mut store = Node::new("node_modules/pkg", serde_json::json!({})).unwrap();
    let empty = owner.clone();
    owner.set_directories(arb.directories.clone());
    let url = "https://example.test/pkg.tgz";
    owner.set_workspace_source(Some(Arc::new(url.into())));
    owner.carry_registry_names_to(&mut store);
    assert_eq!(store.workspace_source(), Some(url));
    assert!(store.directories().is_none());
    owner.set_workspace_source(None);
    assert_eq!(owner.directories(), arb.directories.as_ref());
    assert_eq!(store.workspace_source(), Some(url));
    owner.carry_registry_names_to(&mut store);
    assert!(store.workspace_source().is_none());
    assert!(store.directories().is_none());
    owner.set_directories(None);
    assert_eq!(owner, empty);
}
