//! Read-only loadActual inspection across an explicitly approved boundary.
//! Installation, diff and pack scans never acquire this permission.
use super::{
    io_error, load_with_scratch, Arborist, Error, HashMap, ManifestScratch, Node, Path, PathBuf,
    Tree,
};

pub(super) enum LinkPolicy<'a> {
    Local,
    Display,
    Pack(&'a HashMap<String, PathBuf>),
    Inspect(&'a HashMap<PathBuf, String>),
}

impl LinkPolicy<'_> {
    pub(super) fn external_link(
        &self,
        root: &Path,
        location: &str,
        actual: &Path,
        scratch: &mut ManifestScratch,
    ) -> Result<Node, Error> {
        match self {
            Self::Inspect(approved) if approved.contains_key(actual) => {
                load_with_scratch(location, actual, Some(&approved[actual]), scratch)
            }
            Self::Pack(links)
                if actual.parent() == root.parent()
                    && links.get(location).map(PathBuf::as_path) == Some(actual) =>
            {
                let node = load_with_scratch(location, actual, None, scratch)?;
                if !node.errors.is_empty() || node.package["name"] != node.name {
                    return Err(Error::new("EINVALIDLOCATION", location));
                }
                Ok(node)
            }
            _ => Err(Error::new("EINVALIDLOCATION", actual.display().to_string())),
        }
    }
}

fn approved_path(root: &Path, boundary: &Path, location: &str) -> Result<PathBuf, Error> {
    let invalid = || Error::new("EINVALIDLOCATION", location);
    let mut path = root.to_owned();
    let mut descending = false;
    for part in location.split('/') {
        if !descending && part == ".." {
            if path == boundary || !path.pop() {
                return Err(invalid());
            }
        } else {
            descending = true;
            if part.is_empty()
                || part.starts_with('.')
                || part.ends_with([' ', '.'])
                || part.contains(['\\', ':', '\0'])
            {
                return Err(invalid());
            }
            path.push(part);
        }
    }
    if path.starts_with(root) || crate::relpath::relpath(root, &path) != location {
        return Err(invalid());
    }
    // Only the final component may be a link. Its canonical destination
    // needs a second, independent approval before any manifest is read.
    let parent = path.parent().ok_or_else(invalid)?;
    if path != boundary && parent.canonicalize().map_err(|_| invalid())? != parent {
        return Err(invalid());
    }
    let metadata = path.symlink_metadata().map_err(|_| invalid())?;
    if !metadata.is_symlink()
        && (!metadata.is_dir() || path.canonicalize().map_err(|_| invalid())? != path)
    {
        return Err(invalid());
    }
    Ok(path)
}

impl Arborist {
    /// Inspect installed links into sibling projects. The caller selects
    /// both a common ancestor and an exact root-relative list of packages,
    /// including any external providers. An external symlink requires
    /// both its slot and its target. Missing providers stay unresolved.
    /// Never populate this list from a package manifest or lockfile.
    pub fn load_actual_with_external_packages(
        &self,
        boundary: &Path,
        locations: &[&str],
    ) -> Result<Tree, Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        let boundary = boundary.canonicalize().map_err(io_error)?;
        if !root.starts_with(&boundary) || boundary.parent().is_none() {
            return Err(Error::new(
                "EINVALIDLOCATION",
                boundary.display().to_string(),
            ));
        }
        let mut approved = HashMap::new();
        for &location in locations {
            let path = approved_path(&root, &boundary, location)?;
            approved.insert(path, location.to_owned());
        }
        let mut tree = self.scan_with_bundles(
            &root,
            false,
            None,
            LinkPolicy::Inspect(&approved),
            None,
            None,
        )?;
        // External nodes use their own physical ancestors. Do not resolve
        // through the consumer's root or scan unrelated ancestor contents.
        let packages = &mut tree.inventory;
        let mut pending: Vec<_> = packages
            .iter()
            .filter_map(|(_, n)| n.target.as_deref())
            .filter(|target| *target == ".." || target.starts_with("../"))
            .map(str::to_owned)
            .collect();
        let mut incoming = Vec::new();
        let mut scratch = ManifestScratch {
            inspect: true,
            legacy_peer_deps: self.legacy_peer_deps,
            ..Default::default()
        };
        while let Some(location) = pending.pop() {
            if packages.get(&location).is_some() {
                continue;
            }
            let path = approved_path(&root, &boundary, &location)?;
            if !approved.contains_key(&path) {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            if path.is_symlink() {
                let actual = path.canonicalize().map_err(io_error)?;
                let policy = LinkPolicy::Inspect(&approved);
                let link = policy.external_link(&root, &location, &actual, &mut scratch)?;
                if let Some(target) = &link.target {
                    pending.push(target.clone());
                }
                packages.add(link);
                continue;
            }
            let mut node = load_with_scratch(&location, &path, None, &mut scratch)?;
            if location == ".." || location.ends_with("/..") {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    node.name = name.to_owned();
                }
            }
            for (name, edge) in &mut node.edges_out {
                if name.contains(['\\', ':']) || Path::new(name).is_absolute() {
                    continue;
                }
                let target = path
                    .ancestors()
                    .take_while(|parent| parent.starts_with(&boundary))
                    .filter(|parent| !parent.ends_with("node_modules"))
                    .find_map(|parent| approved.get(&parent.join("node_modules").join(name)));
                if let Some(to) = target {
                    pending.push(to.clone());
                    edge.to = Some(to.clone());
                    incoming.push((to.clone(), location.clone(), name.clone()));
                }
            }
            packages.add(node);
        }
        // Populate back references only after every target has been interned.
        // A dependency can lead back to a previously discovered link target.
        for (to, from, name) in incoming {
            packages.nodes[&to].edges_in.push((from, name));
        }
        Ok(tree)
    }
}
