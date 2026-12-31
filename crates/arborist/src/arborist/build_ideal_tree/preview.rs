//! Registry manifests can refer to subdirectories of their own tarball.
//! npm represents these as links before extraction. Never resolve such
//! requests against local files or use them to authorize an install.
mod directories;
use super::IdealPreview;
use crate::{Arborist, Edge, Error, Node, Tree};
use serde_json::json;

impl Error {
    /// The manifest fetcher also extracts local and explicit remote archives.
    /// Keep archive failures distinct from ordinary metadata fetch failures.
    pub fn archive_manifest(message: String) -> Self {
        match message.split_once(": ") {
            Some(("ETAR", detail))
                if detail == "unrecognized archive" || detail.starts_with("Truncated input (") =>
            {
                Self::new("ETAR", detail)
            }
            Some(("ENOENT", detail)) if detail.starts_with("no such file or directory, open ") => {
                Self::new("ENOENT", detail)
            }
            Some(("ENOTDIR", detail)) if detail.starts_with("not a directory, open ") => {
                Self::new("ENOTDIR", detail)
            }
            Some(("EISDIR", detail @ "illegal operation on a directory, read")) => {
                Self::new("EISDIR", detail)
            }
            Some(("Z_DATA_ERROR", detail)) => Self::new("Z_DATA_ERROR", detail),
            Some(("Z_BUF_ERROR", detail)) => Self::new("Z_BUF_ERROR", detail),
            _ => Self::new("EFETCH", message),
        }
    }
}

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
        if self.0.edge_valid(edge) || self.directory_link_matches(edge) {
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

impl Arborist {
    /// Resolve a global tarball from the invocation directory, independently
    /// of the installation prefix. Return the same verified bytes for staging.
    pub fn resolve_global_archive(
        cwd: &std::path::Path,
        raw: &str,
    ) -> Result<(Node, Vec<u8>), Error> {
        let manifest = modpkg_pacote::file::global_manifest(cwd, raw);
        let mut pkg = manifest.map_err(Error::archive_manifest)?;
        let request = pkg["resolved"]
            .as_str()
            .ok_or_else(|| Error::new("EINVALIDFILE", raw))?;
        let bytes = modpkg_pacote::file::tarball(
            cwd,
            request,
            pkg["integrity"]
                .as_str()
                .ok_or_else(|| Error::new("EINTEGRITY", raw))?,
        )
        .map_err(|e| Error::new("EFETCH", e.to_string()))?;
        let arg = modpkg_npm_package_arg::resolve(None, request, cwd)
            .map_err(|e| Error::new(e.code, e.message))?;
        let absolute = arg
            .fetch_spec
            .ok_or_else(|| Error::new("EINVALIDFILE", raw))?;
        let name = pkg["name"]
            .as_str()
            .ok_or_else(|| Error::new("EINVALIDPACKAGEDATA", raw))?;
        let location = format!("node_modules/{name}");
        crate::arborist::reify::validate_parents(&location, |key| key == location)?;
        pkg["resolved"] = format!("file:{}", absolute.replace('\\', "/")).into();
        Ok((Node::new(&location, pkg)?, bytes))
    }

    /// Keep the lexical prefix as a link while resolving package locations
    /// under its real directory, independently of the archive's source.
    pub fn preview_global_project(
        &self,
        cwd: &std::path::Path,
        raw: &str,
        fetch: impl FnMut(&Edge) -> Result<serde_json::Value, Error>,
    ) -> Result<crate::arborist::IdealProject, Error> {
        let (path, realpath) = self.project_paths()?;
        let mut preview = self.preview_global_archive(cwd, raw, fetch)?;
        preview.0.inventory.nodes[""].name = realpath
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        crate::arborist::IdealProject::from_tree(path, realpath, preview.0)
    }

    /// Plan a global file argument against the caller's filesystem. The
    /// global installer stages these bytes under a private name before reify.
    pub fn preview_global_archive(
        &self,
        cwd: &std::path::Path,
        raw: &str,
        mut fetch: impl FnMut(&Edge) -> Result<serde_json::Value, Error>,
    ) -> Result<IdealPreview, Error> {
        let (source, _) = Self::resolve_global_archive(cwd, raw)?;
        let name = source.name;
        let absolute = source.package["resolved"]
            .as_str()
            .ok_or_else(|| Error::new("EINVALIDFILE", raw))?;
        let request = modpkg_npm_package_arg::resolve(None, raw, cwd)
            .map_err(|e| Error::new(e.code, e.message))?
            .save_spec
            .ok_or_else(|| Error::new("EINVALIDFILE", raw))?;
        let mut relative = source.package.clone();
        relative["resolved"] = request.clone().into();
        let root = json!({"private":true,"dependencies":{&name:request}});
        let mut preview = Self::new_global(cwd, &[])?
            .with_legacy_peer_deps(self.legacy_peer_deps)
            .with_strict_peer_deps(self.strict_peer_deps)
            .with_force_peer_deps(self.force_peer_deps)
            .with_prefer_dedupe(self.prefer_dedupe)
            .preview_ideal_tree(root, None, &[], |edge| {
                if edge.from.is_empty() && edge.name == name && edge.spec == request {
                    Ok(relative.clone())
                } else {
                    fetch(edge)
                }
            })?;
        let nodes = &mut preview.0.inventory.nodes;
        let child = nodes
            .get_mut(&source.location)
            .ok_or_else(|| Error::new("ERESOLVE", &name))?;
        child.package["resolved"] = absolute.into();
        let root = &mut nodes[""];
        root.package["dependencies"][&name] = absolute.into();
        let edge = root
            .edges_out
            .get_mut(&name)
            .ok_or_else(|| Error::new("ERESOLVE", &name))?;
        edge.spec = absolute.to_owned();
        edge.raw_spec = absolute.to_owned();
        preview.0.explicit_requests.insert(name);
        Ok(preview)
    }
}

impl Arborist {
    /// Plan a dry reify against the installed tree. Bundle discovery uses
    /// the caller's verified extractor in a temporary directory only. No
    /// lifecycle events, publication or project lock writes occur here.
    pub fn preview_reify(
        &self,
        project: serde_json::Value,
        lock: Option<&Tree>,
        updates: &[String],
        fetch: impl FnMut(&Edge) -> Result<serde_json::Value, Error>,
        mut extract: impl FnMut(&Node, &std::path::Path) -> Result<(), Error>,
    ) -> Result<(IdealPreview, crate::FilteredDiff), Error> {
        let loading = crate::timing::start_load_trees();
        let actual = self.load_actual_for_diff()?;
        let mut preview = self.preview_ideal_tree(project, lock, updates, fetch)?;
        drop(loading);
        let mut archives = Vec::new();
        for (location, node) in preview.inventory.iter() {
            if !node.inert() && preview.incomplete_bundle(node, false)? {
                archives.push(location.to_owned());
            }
        }
        let mut loads = None;
        for location in archives {
            preview
                .0
                .load_bundle(&location, &mut extract, false, None, &mut loads)?;
        }
        drop(loads);
        preview.validate_bundle_layout(false, false)?;
        let _diff = crate::timing::start_diff_trees();
        let diff = crate::FilteredDiff::calculate(&actual, &preview, &[], &self.path)?;
        Ok((preview, diff))
    }
}
