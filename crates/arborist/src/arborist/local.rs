//! Local link targets for a single project. Never extract archives through a link.
mod directories;
use crate::{Arborist, EdgeType, Error, Inventory, Node, Tree};
pub(crate) use directories::Directories;
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

// Only permit an exact sequence of parent components from a known
// workspace to its project. Never normalize a path that leaves the project
// and subsequently comes back in.
pub(crate) fn workspace_root_spec(from: &str, spec: &str) -> bool {
    let Some(raw) = spec.strip_prefix("file:") else {
        return false;
    };
    !from.is_empty()
        && raw
            .trim_end_matches('/')
            .split('/')
            .eq(from.split('/').map(|_| ".."))
}

/// A self-reference in dependencies may point to the project only by its
/// actual name. Neither aliases, overrides nor a lockfile link authorize it.
pub(crate) fn explicit_self_link(root: &Node, edge: &crate::Edge) -> bool {
    edge.from.is_empty()
        && edge.kind == EdgeType::Prod
        && edge.spec == "file:."
        && edge.raw_spec == edge.spec
        && edge.name == root.package_name()
        && root.package["dependencies"][&edge.name] == "file:."
}

// npm/cli #9433. A local package can repeat a root file: request with
// identical text but a different physical base. The root link wins and
// npm keeps the nested leaf as an extraneous fsChild in both lockfiles.
fn same_root_request(root: &Node, edge: &crate::Edge, link: &Node) -> bool {
    !edge.from.is_empty()
        && edge.spec.starts_with("file:")
        && edge.spec == edge.raw_spec
        && root.edges_out.get(&edge.name).is_some_and(|request| {
            request.kind == EdgeType::Prod
                && request.raw_spec == edge.spec
                && request.spec == edge.spec
                && directory_request("", &request.spec)
                    .is_some_and(|target| link.target.as_deref() == Some(target.as_str()))
        })
}

impl Tree {
    /// Add a save-only workspace after resolution, without selecting it for
    /// dependency updates. Existing overlays retain their original snapshot.
    pub fn stage_workspace_ranges(
        &mut self,
        project: &Path,
        location: &str,
        manifest: &Value,
    ) -> Result<(), Error> {
        if !location.is_empty() && !self.overlays.contains_key(location) {
            let staged =
                Arborist::new(project).with_workspace_manifest(location, manifest.clone())?;
            self.overlays.extend(staged.overlays);
        }
        Ok(())
    }

    /// A detached local leaf is not a provider or an extraction target.
    /// Retain it only while both declarations and the canonical root link
    /// remain in the graph. Normal validation still checks its path on disk.
    pub(crate) fn shadowed_local(&self, location: &str, request: Option<&crate::Edge>) -> bool {
        let Some(leaf) = self.inventory.get(location) else {
            return false;
        };
        if !leaf.is_top() || leaf.package["extraneous"] != true || !leaf.edges_out.is_empty() {
            return false;
        }
        let Some(root) = self.root() else {
            return false;
        };
        let name = leaf.package_name();
        let Some(link) = self.inventory.get(&format!("node_modules/{name}")) else {
            return false;
        };
        let Some(target) = link
            .target
            .as_deref()
            .and_then(|target| self.inventory.get(target))
        else {
            return false;
        };
        target.package_name() == name
            && leaf.version.is_some()
            && target.version == leaf.version
            && location.match_indices('/').any(|(end, _)| {
                let parent = &location[..end];
                self.inventory
                    .get(parent)
                    .and_then(|node| node.edges_out.get(name))
                    .is_some_and(|edge| {
                        request.is_none_or(|req| req == edge)
                            && edge.to.as_deref() == Some(link.location.as_str())
                            && same_root_request(root, edge, link)
                            && directory_request(parent, &edge.spec).as_deref() == Some(location)
                    })
            })
    }

    // A local file: package supplies its own bundled dependencies. Keep
    // missing or shadowed bundle edges visible in the graph (npm/cli
    // #problemEdges), without repairing the author's local development tree.
    pub(super) fn local_bundle_edge(&self, edge: &crate::Edge) -> bool {
        use EdgeType::{Dev, Optional, Prod};
        if edge.from.is_empty()
            || edge.from.starts_with("node_modules/")
            || !(matches!(edge.kind, Prod | Optional) || edge.peer() && edge.to.is_none())
            || edge.raw_spec != edge.spec
        {
            return false;
        }
        let Some(owner) = self.inventory.get(&edge.from) else {
            return false;
        };
        if !owner.is_top() || !owner.bundles(&edge.name) || self.is_workspace(owner) {
            return false;
        }
        // Missing registry tags and aliases are bundled by name too.
        // Keep the narrower range check for existing project fallbacks.
        if modpkg_node_semver::Range::parse(&edge.spec).is_err()
            && (edge.to.is_some()
                || !modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.spec, Path::new("."))
                    .is_ok_and(|spec| spec.registry == Some(true)))
        {
            return false;
        }
        let Some(root) = self.root() else {
            return false;
        };
        // Only accept an existing fallback when it is an ordinary,
        // independently valid project dependency, never a link or a
        // nested package inside the directory owner's private tree.
        if let Some(to) = edge.to.as_deref() {
            let Some(direct) = root.edges_out.get(&edge.name) else {
                return false;
            };
            if direct.kind != Prod
                || direct.to.as_deref() != Some(to)
                || modpkg_node_semver::Range::parse(&direct.spec).is_err()
                || !self.edge_valid(direct)
                || !self.inventory.get(to).is_some_and(|provider| {
                    provider.target.is_none() && provider.in_node_modules() == Some("")
                })
            {
                return false;
            }
        }
        root.edges_out.values().any(|request| {
            matches!(request.kind, Prod | Dev | Optional)
                && directory_request("", &request.spec).as_ref() == Some(&edge.from)
                && request
                    .to
                    .as_deref()
                    .and_then(|loc| self.inventory.get(loc))
                    .and_then(|link| link.target.as_ref())
                    == Some(&edge.from)
        })
    }

    /// npm update --save narrows dependency ranges after building the ideal
    /// tree. Keep the reify preview in sync without changing the original
    /// manifest used to detect concurrent edits.
    pub fn refresh_workspace_ranges(&mut self, location: &str) {
        let Some((_, edited)) = self.overlays.get_mut(location) else {
            return;
        };
        let Some(node) = self.inventory.get(location) else {
            return;
        };
        for field in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ] {
            if let Some(entries) = edited[field].as_object_mut() {
                for (name, spec) in entries {
                    if let Some(value) = node.package[field][name.as_str()].as_str() {
                        *spec = Value::from(value);
                    }
                }
            }
        }
    }
}

impl Arborist {
    /// With allow-directory=none npm still reuses matching links already
    /// resolved in the lock. New directory targets must not be loaded.
    pub fn with_locked_directories(mut self, lock: Option<&crate::Tree>) -> Self {
        self.allow_root_directories = false;
        self.locked_directories = Some(
            lock.into_iter()
                .flat_map(|tree| tree.inventory.iter())
                .filter_map(|(location, node)| Some((location.to_owned(), node.target.clone()?)))
                .collect(),
        );
        self
    }

    /// Root manifests and declared workspaces may request new directory
    /// links. Other packages may only reuse an identical locked target.
    pub fn with_root_directories(self, lock: Option<&crate::Tree>) -> Self {
        let mut arb = self.with_locked_directories(lock);
        arb.allow_root_directories = true;
        arb
    }

    pub(super) fn directory_blocked(&self, edge: &crate::Edge, root: &Node) -> bool {
        let Some(locked) = &self.locked_directories else {
            return false;
        };
        if self.allow_root_directories
            && (edge.from.is_empty()
                || root.edges_out.values().any(|member| {
                    member.workspace()
                        && member.spec.strip_prefix("file:") == Some(edge.from.as_str())
                }))
        {
            return false;
        }
        let target = if edge.kind == EdgeType::Workspace && edge.spec == "file:"
            || explicit_self_link(root, edge)
        {
            String::new()
        } else if let Some(target) = edge_directory(edge) {
            target
        } else {
            return true;
        };
        locked.get(&format!("node_modules/{}", edge.name)) != Some(&target)
    }

    pub(super) fn directory_error(&self) -> Error {
        Error::new(
            "EALLOWDIRECTORY",
            if self.allow_root_directories {
                r#"Fetching non-root packages of type "directory" have been disabled"#
            } else {
                r#"Fetching packages of type "directory" have been disabled"#
            },
        )
    }

    fn local_relative(spec: &str) -> Result<PathBuf, Error> {
        let raw = spec.strip_prefix("file:").unwrap_or(spec);
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        if raw.is_empty() || raw.contains(['\\', ':', '\0']) || raw.starts_with('/') {
            return Err(invalid());
        }
        let mut relative = PathBuf::new();
        for component in Path::new(raw).components() {
            match component {
                Component::CurDir => continue,
                Component::Normal(part) => {
                    let text = part.to_str().ok_or_else(invalid)?;
                    if text.starts_with('.')
                        || text.ends_with(['.', ' '])
                        || text.eq_ignore_ascii_case("node_modules")
                    {
                        return Err(invalid());
                    }
                    relative.push(part);
                }
                _ => return Err(invalid()),
            }
        }
        if relative.as_os_str().is_empty() {
            return Err(invalid());
        }
        Ok(relative)
    }

    /// Diagnose in-project manifest path errors for an explicit directory
    /// request. Never follow an alias, or treat a denied target as missing.
    pub fn local_manifest_error(&self, spec: &str) -> Option<(std::io::ErrorKind, PathBuf)> {
        use std::io::ErrorKind;
        let relative = Self::local_relative(spec).ok()?;
        let mut current = self.path.canonicalize().ok()?;
        let manifest = current.join(&relative).join("package.json");
        for part in relative.components() {
            current.push(part);
            match current.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                #[cfg(unix)]
                Ok(meta) if meta.is_file() => return Some((ErrorKind::NotADirectory, manifest)),
                Err(e) if e.kind() == ErrorKind::NotFound => return Some((e.kind(), manifest)),
                _ => return None,
            }
        }
        match manifest.symlink_metadata() {
            Ok(meta) if meta.is_dir() => Some((ErrorKind::IsADirectory, manifest)),
            Err(e) if e.kind() == ErrorKind::NotFound => Some((e.kind(), manifest)),
            _ => None,
        }
    }

    pub(super) fn local_path(&self, spec: &str) -> Result<(String, PathBuf), Error> {
        let relative = Self::local_relative(spec)?;
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        let root = self
            .path
            .canonicalize()
            .map_err(|e| Error::new("EIO", e.to_string()))?;
        let path = root.join(&relative);
        if path.canonicalize().map_err(|_| invalid())? != path {
            return Err(invalid());
        }
        Ok((relative.to_string_lossy().replace('\\', "/"), path))
    }

    pub(super) fn validate_tarball(&self, spec: &str) -> Result<(), Error> {
        let (_, path) = self.local_path(spec)?;
        if !is_tarball(spec) || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(Error::new("EINVALIDLOCATION", spec));
        }
        Ok(())
    }

    /// Return a canonical project-relative target plus the manifest on disk.
    pub fn local_package(&self, spec: &str) -> Result<(String, Value), Error> {
        let (relative, path) = match self
            .directories
            .as_ref()
            .and_then(|d| d.source(&self.path, spec))
        {
            Some(source) => source?,
            None => self.local_path(spec)?,
        };
        let invalid = || Error::new("EINVALIDLOCATION", spec);
        let manifest = path.join("package.json");
        if !manifest.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(invalid());
        }
        let bytes = fs::read(manifest).map_err(|e| Error::new("EIO", e.to_string()))?;
        let input = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        // Match the UTF-8 read used for workspace discovery. This read is
        // for the ideal tree only and must never rewrite the source file.
        let text = String::from_utf8_lossy(input);
        let pkg: Value = serde_json::from_str(&text).map_err(|e| {
            let message = modpkg_package_json::syntax_error(text.as_bytes(), &e);
            Error::new("EJSONPARSE", message)
        })?;
        if !pkg.is_object() {
            let detail = if modpkg_package_json::has_content(&pkg) {
                spec
            } else {
                modpkg_package_json::NO_CONTENT
            };
            return Err(Error::new("EINVALIDPACKAGEDATA", detail));
        }
        modpkg_package_json::PackageJson::validate_bin_declarations(&pkg)
            .map_err(|message| Error::new("EINVALIDPACKAGEDATA", message))?;
        Ok((relative, pkg))
    }

    /// A bare install without a project lock retains existing in-project
    /// directory links. Do not trust metadata read from a lockfile, import
    /// undeclared dependencies or promote a link to a workspace.
    pub fn with_retained_links(mut self, actual: &Tree) -> Self {
        use crate::case_insensitive_map::normalize;
        // An old symlink that differs only in spelling is not an unrelated
        // local package. Its replacement owns this logical child slot.
        let requested: std::collections::HashMap<_, _> = actual
            .root()
            .into_iter()
            .flat_map(|root| root.edges_out.keys())
            .map(|key| (normalize(key), key.as_str()))
            .collect();
        for (loc, node) in actual.inventory.iter() {
            let Some(target) = node.target.as_deref() else {
                continue;
            };
            if loc != format!("node_modules/{}", node.name)
                || requested
                    .get(&normalize(&node.name))
                    .is_some_and(|name| *name != node.name)
                || super::reify::validate_parents(loc, |_| true).is_err()
                || !self.path.join(loc).is_symlink()
                || !node.errors.is_empty()
            {
                continue;
            }
            let Ok((_, pkg)) = self.local_package(target) else {
                continue;
            };
            if pkg["name"] != node.name {
                continue;
            }
            let mut link = node.clone();
            link.package = pkg;
            link.edges_in.clear();
            link.edges_out.clear();
            self.retained_links.push(link);
        }
        self
    }

    /// Preview workspace dependency edits without writing package.json.
    /// Paths are directory names, absolute or relative to this project.
    pub fn with_workspace_manifest(
        mut self,
        path: impl AsRef<Path>,
        manifest: Value,
    ) -> Result<Self, Error> {
        let path = path.as_ref();
        let invalid = || Error::new("EINVALIDLOCATION", path.display().to_string());
        let relative = if path.is_absolute() {
            let base = self.path.canonicalize().map_err(|_| invalid())?;
            path.strip_prefix(&self.path)
                .or_else(|_| path.strip_prefix(&base))
                .map_err(|_| invalid())?
        } else {
            path
        };
        let (target, original) =
            self.local_package(&relative.to_str().ok_or_else(invalid)?.replace('\\', "/"))?;
        if !manifest.is_object()
            || manifest["name"] != original["name"]
            || manifest["version"] != original["version"]
        {
            return Err(Error::new("EINVALIDPACKAGEDATA", target));
        }
        let mut edited = original.clone();
        for field in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
            "optionalDependencies",
        ] {
            match manifest.get(field) {
                Some(value) if value.is_object() => edited[field] = value.clone(),
                None => {
                    edited.as_object_mut().unwrap().shift_remove(field);
                }
                _ => return Err(Error::new("EINVALIDPACKAGEDATA", field)),
            }
        }
        self.overlays.insert(target, (original, edited));
        Ok(self)
    }

    pub(super) fn load_local_nodes(
        &self,
        root: &mut Node,
        overlays: &super::Overlays,
    ) -> Result<Inventory, Error> {
        self.load_locked_local_nodes(root, overlays, None)
    }

    pub(super) fn load_locked_local_nodes(
        &self,
        root: &mut Node,
        overlays: &super::Overlays,
        frozen: Option<&crate::Shrinkwrap>,
    ) -> Result<Inventory, Error> {
        root.set_directories(self.directories.clone());
        let mut locals = Inventory::default();
        if self.legacy_peer_deps {
            root.ignore_peers();
        }
        if !root.package["workspaces"].is_null() {
            let workspaces = modpkg_map_workspaces::map_workspaces(&root.package, &self.path, &[])
                .map_err(|e| Error::new(e.code, e.message))?;
            root.load_workspaces(workspaces, &self.path)?;
        }
        let mut applied = std::collections::HashSet::new();
        let overrides = crate::override_set::Context::root(&root.package)?;
        let mut root_link = false;
        // build-ideal-tree places a parent's resolved tasks in English
        // name order. Directory and workspace requests are resolved here
        // before the general queue, but share that placement order.
        let mut local_requests: Vec<_> = root
            .edges_out
            .values()
            .filter(|edge| {
                edge.kind == EdgeType::Workspace
                    || edge.spec.starts_with("file:")
                    || edge.spec.starts_with("./")
            })
            .collect();
        if frozen.is_none() {
            local_requests.sort_by(|a, b| crate::printable::compare_english(&a.name, &b.name));
        }
        for edge in local_requests {
            // A peerOptional declaration alone does not request a link,
            // even when its target already exists in the project.
            if edge.kind == EdgeType::PeerOptional
                && edge.override_key.is_none()
                && edge.spec == edge.raw_spec
                && !self.install_links
                && optional_directory_peer(&root.package, &edge.name, &edge.spec)
                && frozen.is_some_and(|lock| {
                    !lock
                        .packages
                        .contains_key(&format!("node_modules/{}", edge.name))
                })
            {
                continue;
            }
            if edge.kind == EdgeType::Workspace
                && edge.spec == "file:"
                && edge.name == root.package_name()
            {
                root_link = true;
                continue;
            }
            if is_tarball(&edge.spec) && edge.kind != EdgeType::Workspace {
                self.validate_tarball(&edge.spec)?;
                continue;
            }
            if self.directory_blocked(edge, root) {
                if edge.optional() {
                    continue;
                }
                return Err(self.directory_error());
            }
            if explicit_self_link(root, edge) {
                root_link = true;
                continue;
            }
            let (target, mut pkg) = self.local_package(&edge.spec)?;
            if let Some((original, edited)) = overlays.get(&target) {
                if &pkg != original {
                    return Err(Error::new("ESTALE", format!("Workspace changed: {target}")));
                }
                if edge.kind == EdgeType::Workspace {
                    applied.insert(target.clone());
                }
                pkg = edited.clone();
            }
            // Normalize the source manifest before Node::new supplies a name
            // from the install location. That fallback is not a bin name.
            // normalize.js tests !data.bin before expanding directories.bin.
            // An empty object suppresses the fallback, but false, "" and 0 do not.
            let directory_bins = !modpkg_package_json::has_content(&pkg["bin"])
                && pkg["directories"]["bin"].is_string();
            if directory_bins || !edge.workspace() && pkg.get("bin").is_some() {
                let mut manifest =
                    modpkg_package_json::PackageJson::create(&self.path.join(&target));
                manifest.content = pkg;
                manifest
                    .normalize_steps(&["binDir"], None)
                    .map_err(|message| Error::new("EINVALIDPACKAGEDATA", message))?;
                pkg = manifest.content;
            }
            let location = format!("node_modules/{}", edge.name);
            // A frozen install may replay the link chosen by an explicit
            // file: argument. Its source has already passed local_package
            // validation against the project declaration above.
            let linked = frozen
                .and_then(|lock| lock.packages.get(&location))
                .is_some_and(|record| record["link"] == true && record["resolved"] == target);
            if self.install_links
                && !edge.workspace()
                && (target.starts_with("../") || self.directories.is_none() && !linked)
            {
                locals.add(self.directory_copy(&location, &target, pkg)?);
                continue;
            }
            let link = Node::with_target_mode(
                &location,
                pkg.clone(),
                Some(target.clone()),
                self.legacy_peer_deps,
            )?;
            let unnamed = pkg["name"].as_str().is_none_or(str::is_empty);
            let mut member = Node::for_install(&target, pkg, self.legacy_peer_deps)?;
            if let Some(folder) = self.external_name(&target) {
                member.name = member.package["name"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .unwrap_or(folder)
                    .to_owned();
            }
            member.unnamed_local = unnamed;
            if unnamed && !edge.workspace() && !super::bundles::names(&member.package)?.is_empty() {
                member.name.clone_from(&edge.name);
                member.package["name"] = edge.name.clone().into();
            }
            // Resolve workspace directory overrides before inspecting paths.
            // The manifest may refer to a directory that does not exist.
            if edge.kind == EdgeType::Workspace {
                if let Some(context) = &overrides {
                    member.install_context(Some(context.child(edge)), Some(&root.package))?;
                }
            }
            if edge.kind == EdgeType::Workspace
                && member
                    .edges_out
                    .get(root.package_name())
                    .is_some_and(|request| workspace_root_spec(&target, &request.raw_spec))
            {
                root_link = true;
            }
            locals.add(member);
            locals.add(link);
        }
        if root_link {
            let location = format!("node_modules/{}", root.package_name());
            if root.edges_out.get(root.package_name()).is_some_and(|edge| {
                (edge.kind != EdgeType::Workspace || edge.spec != "file:")
                    && !explicit_self_link(root, edge)
            }) {
                return Err(Error::new(
                    "ERESOLVE",
                    format!("Conflicting root link: {location}"),
                ));
            }
            super::reify::validate_parents(&location, |key| key == location)?;
            let link = Node::with_target_mode(
                &location,
                root.package.clone(),
                Some(String::new()),
                self.legacy_peer_deps,
            )?;
            locals.add(link);
        }
        if applied.len() != overlays.len() {
            return Err(Error::new(
                "EWORKSPACES",
                "Edited package is not a declared workspace",
            ));
        }
        if self.install_links && self.directories.is_some() {
            self.load_copy_dependencies(&mut locals, root)?;
        }
        self.load_link_dependencies(&mut locals, root, frozen)?;
        Ok(locals)
    }

    pub(super) fn directory_copy(
        &self,
        location: &str,
        target: &str,
        mut pkg: Value,
    ) -> Result<Node, Error> {
        super::reify::validate_parents(location, |key| key == location)?;
        if !super::bundles::names(&pkg)?.is_empty() {
            return Err(Error::new("ENOTSUP", "Bundled local directory copy"));
        }
        // A directory manifest is not itself a trusted lock entry.
        let fields = pkg.as_object_mut().expect("local_package checks objects");
        for key in [
            "integrity",
            "inBundle",
            "patched",
            "link",
            "devDependencies",
            "packageExtensionsApplied",
        ] {
            fields.remove(key);
        }
        pkg["resolved"] = format!("file:{target}").into();
        Node::for_install(location, pkg, self.legacy_peer_deps)
    }

    // Follow only sibling requests from explicitly authorized copies.
    // Never read arbitrary directories named by their manifests.
    fn load_copy_dependencies(&self, locals: &mut Inventory, root: &Node) -> Result<(), Error> {
        let mut pending: Vec<_> = locals
            .iter()
            .filter(|(_, node)| !node.is_top() && node.target.is_none())
            .map(|(loc, _)| loc.to_owned())
            .collect();
        while let Some(from) = pending.pop() {
            let edges: Vec<_> = locals.nodes[&from]
                .edges_out
                .values()
                .filter(|edge| edge.spec.starts_with("file:../") && !is_tarball(&edge.spec))
                .cloned()
                .collect();
            for edge in edges {
                let location = format!("node_modules/{}", edge.name);
                if locals.get(&location).is_some() {
                    continue;
                }
                if self.directory_blocked(&edge, root) {
                    return Err(self.directory_error());
                }
                if root.edges_out.contains_key(&edge.name) {
                    return Err(Error::new("ERESOLVE", &edge.name));
                }
                let (target, pkg) = self.local_package(&edge.spec)?;
                locals.add(self.directory_copy(&location, &target, pkg)?);
                pending.push(location);
            }
        }
        Ok(())
    }

    // npm/cli 7acc3775 build-ideal-tree.js #resolveLinks leaves external
    // dependencies in the manifest, without scheduling their installation.
    pub(super) fn unfollowed_sibling(&self, location: &str) -> bool {
        self.linked
            && !self.install_links
            && location.starts_with("../")
            && self
                .directories
                .as_ref()
                .is_some_and(|dirs| !dirs.follow && dirs.sibling(location).is_some())
    }

    // Follow local directory requests only from manifests already validated
    // under this project. Registry and archive nodes never enter this queue.
    fn load_link_dependencies(
        &self,
        locals: &mut Inventory,
        root: &Node,
        frozen: Option<&crate::Shrinkwrap>,
    ) -> Result<(), Error> {
        let mut pending: Vec<_> = locals
            .iter()
            .filter(|(_, node)| node.target.is_none() && node.is_top())
            .map(|(loc, _)| loc.to_owned())
            .collect();
        while let Some(from) = pending.pop() {
            if self.unfollowed_sibling(&from) {
                continue;
            }
            let requests: Vec<_> = locals.nodes[&from]
                .edges_out
                .values()
                .filter(|e| {
                    !is_tarball(&e.spec)
                        && (e.spec.starts_with("file:")
                            || e.spec.starts_with("./")
                            || e.spec.starts_with("../"))
                })
                .cloned()
                .collect();
            for edge in requests {
                let loc = format!("node_modules/{}", edge.name);
                super::reify::validate_parents(&loc, |key| key == loc)?;
                // An optional peer does not install its own directory.
                // A direct registry request can still provide the slot.
                if edge.kind == EdgeType::PeerOptional
                    && edge.override_key.is_none()
                    && edge.raw_spec == edge.spec
                    && !from.starts_with("../")
                    && !self.install_links
                    && optional_directory_peer(&locals.nodes[&from].package, &edge.name, &edge.spec)
                    && locals.get(&loc).is_none()
                    && frozen.is_some_and(|lock| {
                        !lock.packages.contains_key(&format!("{from}/{loc}"))
                            && optional_peer_slot(root, lock, &edge.name, &loc)
                    })
                {
                    continue;
                }
                if locals
                    .get(&loc)
                    .is_some_and(|link| link.target.as_deref() == Some(""))
                    && workspace_root_spec(&from, &edge.spec)
                {
                    continue;
                }
                let target = edge_directory(&edge)
                    .or_else(|| {
                        let dirs = self.directories.as_ref()?;
                        if !self.linked || self.install_links {
                            return None;
                        }
                        dirs.workspace_sibling(root, &edge).map(str::to_owned)
                    })
                    .ok_or_else(|| Error::new("EINVALIDLOCATION", &edge.spec))?;
                if let Some(existing) = locals.get(&loc) {
                    if existing.target.as_deref() == Some(&target) {
                        continue;
                    }
                    if same_root_request(root, &edge, existing)
                        && !self.directory_blocked(&edge, root)
                        && locals.get(&target).is_none()
                    {
                        let (_, pkg) = self.local_package(&target)?;
                        let mut leaf = Node::for_install(&target, pkg, self.legacy_peer_deps)?;
                        if leaf.package_name() == edge.name
                            && existing.package_name() == edge.name
                            && leaf.version.is_some()
                            && leaf.version == existing.version
                            && leaf.edges_out.is_empty()
                        {
                            leaf.package["extraneous"] = true.into();
                            locals.add(leaf);
                            continue;
                        }
                    }
                    return Err(Error::new(
                        "ERESOLVE",
                        format!("Conflicting local link: {loc}"),
                    ));
                }
                if root.edges_out.contains_key(&edge.name) {
                    // An explicit dev self-reference below a linked project
                    // can coexist with the root's registry copy. Never let
                    // an arbitrary transitive directory claim a nested slot.
                    let owner = &locals.nodes[&from];
                    if !self.linked
                        && target == from
                        && edge.kind == EdgeType::Dev
                        && edge.spec == "file:."
                        && edge.raw_spec == edge.spec
                        && owner.package_name().rsplit('/').next() == Some(edge.name.as_str())
                        && root.edges_out.values().any(|request| {
                            !request.workspace()
                                && directory_request("", &request.spec).as_ref() == Some(&from)
                        })
                        && !self.directory_blocked(&edge, root)
                    {
                        let nested = format!("{from}/{loc}");
                        let link = Node::with_target_mode(
                            &nested,
                            owner.package.clone(),
                            Some(from.clone()),
                            self.legacy_peer_deps,
                        )?;
                        locals.add(link);
                        continue;
                    }
                    return Err(Error::new(
                        "ERESOLVE",
                        format!("Conflicting root declaration: {loc}"),
                    ));
                }
                if self.directory_blocked(&edge, root) {
                    if edge.optional() {
                        continue;
                    }
                    return Err(self.directory_error());
                }
                if locals.get(&target).is_none() {
                    let (_, pkg) = self.local_package(&target)?;
                    locals.add(Node::for_install(&target, pkg, self.legacy_peer_deps)?);
                    pending.push(target.clone());
                }
                let link = Node::with_target_mode(
                    &loc,
                    locals.nodes[&target].package.clone(),
                    Some(target),
                    self.legacy_peer_deps,
                )?;
                locals.add(link);
            }
        }
        Ok(())
    }
}

pub(super) fn link_directory(
    location: &str,
    target: &str,
    stage: &Path,
    temporary: bool,
) -> Result<(), Error> {
    let dest = stage.join(location);
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| Error::new("EIO", e.to_string()))?;
    let mut relative = PathBuf::new();
    for _ in location.split('/').skip(1) {
        relative.push("..");
    }
    // During the rebuild queues node_modules is still one directory deeper
    // than its final destination. Bin targets are relative to the link.
    if temporary {
        relative.push("..");
    }
    if !target.is_empty() {
        // A Windows symlink stores the target verbatim. Build each component
        // separately so a lock path cannot embed POSIX separators in it.
        relative.extend(target.split('/'));
    }
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(relative, dest);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_dir(relative, dest);
    result.map_err(|e| Error::new("EIO", e.to_string()))
}

pub(crate) fn is_tarball(spec: &str) -> bool {
    (spec.starts_with("file:") || spec.starts_with("./"))
        && modpkg_pacote::file::archive_suffix(spec)
}

// A file dependency of an archive is relative to the archive's containing
// directory. Keep raw_spec intact for serialization and override matching.
pub(crate) fn archive_request(from: &str, package: &Value, raw: &str) -> Option<String> {
    if from.is_empty() || !is_tarball(raw) {
        return None;
    }
    // A linked workspace is rooted at the package directory itself. This
    // only normalizes an edge. The ideal and frozen paths authorize it
    // separately, using the verified workspace membership and archive path.
    if !from
        .split('/')
        .any(|part| part.eq_ignore_ascii_case("node_modules"))
    {
        return relative_request(Path::new(from), raw).map(|path| format!("file:{path}"));
    }
    let parent = package["resolved"].as_str()?.strip_prefix("file:")?;
    if !is_tarball(package["resolved"].as_str()?) {
        return None;
    }
    let path = relative_request(Path::new(parent).parent()?, raw)?;
    Some(format!("file:{path}"))
}

// file: overrides are declared in the root package, even when the
// overridden request belongs to a deeply nested workspace.
pub(crate) fn edge_directory(edge: &crate::Edge) -> Option<String> {
    let base = if edge.override_key.is_some() {
        ""
    } else {
        &edge.from
    };
    directory_request(base, &edge.spec)
}

pub(crate) fn directory_request(from: &str, spec: &str) -> Option<String> {
    if !(spec.starts_with("file:") || spec.starts_with("./") || spec.starts_with("../"))
        || is_tarball(spec)
    {
        return None;
    }
    relative_request(Path::new(from), spec).filter(|p| {
        !p.is_empty()
            && p.split('/')
                .all(|part| !part.eq_ignore_ascii_case("node_modules") && !part.starts_with('.'))
    })
}

// npm-package-arg also recognizes unprefixed filenames. Check its
// classification before treating paths like owner/repo.tgz as files.
// This predicate is for virtual comparisons only, never extraction.
pub(crate) fn inspected_tarball(spec: &str) -> bool {
    use modpkg_npm_package_arg::{resolve, Kind};

    is_tarball(spec)
        || !spec.contains(':')
            && modpkg_pacote::file::archive_suffix(spec)
            && resolve(None, spec, Path::new(".")).is_ok_and(|arg| arg.kind == Kind::File)
}

// A slash can introduce either a directory or a hosted Git shorthand.
// Keep npm-package-arg classification separate from directory grants.
pub(crate) fn inspected_directory(spec: &str) -> bool {
    use modpkg_npm_package_arg::{resolve, Kind};

    if spec.starts_with("file:") || spec.starts_with("./") || spec.starts_with("../") {
        return !modpkg_pacote::file::archive_suffix(spec);
    }
    !spec.contains(':')
        && !spec.starts_with("~/")
        && (spec.starts_with('.') || spec.contains('/'))
        && resolve(None, spec, Path::new(".")).is_ok_and(|arg| arg.kind == Kind::Directory)
}

// lib/from-path.js and dep-valid.js linkValid. This is only a comparison
// of inventory identities. Never return a path that could authorize I/O.
pub(crate) fn inspected_directory_matches(
    project: &Path,
    source: &Node,
    edge: &crate::Edge,
    request: &str,
    target: &str,
) -> bool {
    inspected_request(project, source, edge, request).is_some_and(|location| {
        location == target || cfg!(windows) && location.eq_ignore_ascii_case(target)
    })
}

// A loadActual scan canonicalizes the project, which adds a verbatim
// drive prefix on Windows. A file URL for the same drive omits it.
#[cfg(windows)]
pub(super) fn drive_path(path: &Path) -> &Path {
    let Some(text) = path.to_str() else {
        return path;
    };
    text.strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix("//?/"))
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .unwrap_or(path)
}

// npm-package-arg resolves dot components lexically. This helper is
// confined to read-only comparisons. Physical paths still go
// through relative_request, which rejects cancellation across symlinks.
fn inspected_location(project: &Path, base: &Path, raw: &str) -> Option<String> {
    use modpkg_npm_package_arg::{resolve, Kind};

    // In particular file:///./ and file://../ resolve from the requestor,
    // even though the text following the scheme starts with a separator.
    #[cfg(windows)]
    let project = drive_path(project);
    let spec = resolve(None, raw, &project.join(base)).ok()?;
    if !matches!(spec.kind, Kind::File | Kind::Directory) {
        return None;
    }
    let input = Path::new(spec.fetch_spec.as_deref()?);
    #[cfg(windows)]
    let input = drive_path(input);
    Some(crate::relpath::relpath(project, input))
}

fn inspected_request(
    project: &Path,
    source: &Node,
    edge: &crate::Edge,
    request: &str,
) -> Option<String> {
    let base = if edge.override_key.is_some() {
        Path::new("")
    } else {
        Path::new(&source.location)
    };
    let archive = source.package["resolved"]
        .as_str()
        .filter(|spec| edge.override_key.is_none() && inspected_tarball(spec));
    if let Some(file) = archive {
        // loadVirtual normalizes the lock resolution before fromPath
        // takes its parent, including ./ and file:./ spellings.
        inspected_location(project, Path::new(""), file).and_then(|path| {
            let parent = Path::new(&path).parent()?;
            inspected_location(project, parent, request)
        })
    } else {
        inspected_location(project, base, request)
    }
}

// lib/dep-valid.js tarballValid compares the normalized file locations.
// Edge.spec may already be rebased for installation, while its alternate
// is still relative to the declaring package. Compare their declarations
// without producing a filename that can be used to open the archive.
pub(crate) fn inspected_tarball_matches(
    project: &Path,
    source: &Node,
    edge: &crate::Edge,
    request: &str,
    resolved: &str,
) -> Option<bool> {
    if !inspected_tarball(request) {
        return None;
    }
    let location = inspected_location(project, Path::new(""), resolved)?;
    let raw = if edge.override_key.is_none() && request == edge.spec {
        &edge.raw_spec
    } else {
        request
    };
    let expected = inspected_request(project, source, edge, raw);
    Some(expected.as_ref() == Some(&location))
}

fn relative_request(base: &Path, raw: &str) -> Option<String> {
    if !base.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let mut path = base.to_owned();
    let relative = raw.strip_prefix("file:").unwrap_or(raw);
    if relative.contains([':', '\\']) {
        return None;
    }
    // Allow a leading ../ to reference a project sibling.
    // Never collapse a user-specified directory followed by .., which may
    // otherwise hide a symlink. The caller validates paths before use.
    let mut ascending = true;
    for component in Path::new(relative).components() {
        match component {
            Component::CurDir => (),
            Component::ParentDir if ascending && path.pop() => (),
            Component::Normal(name) => {
                ascending = false;
                path.push(name);
            }
            _ => return None,
        }
    }
    Some(path.to_str()?.replace('\\', "/"))
}

pub(super) fn optional_directory_peer(pkg: &Value, name: &str, spec: &str) -> bool {
    let Some(path) = spec.strip_prefix("file:") else {
        return false;
    };
    let path = path.strip_prefix("./").unwrap_or(path);
    crate::node::optional_peer(&pkg["peerDependenciesMeta"][name])
        && !is_tarball(spec)
        && path.split('/').all(super::reify::valid_part)
}

fn optional_peer_slot(root: &Node, lock: &crate::Shrinkwrap, name: &str, loc: &str) -> bool {
    match (root.edges_out.get(name), lock.packages.get(loc)) {
        (None, None) => true,
        (Some(edge), Some(pin)) => {
            edge.kind == EdgeType::Prod
                && edge.override_key.is_none()
                && edge.raw_spec == edge.spec
                && pin["link"] != true
                && pin["version"]
                    .as_str()
                    .is_some_and(|v| modpkg_node_semver::satisfies(v, &edge.spec))
        }
        _ => false,
    }
}

#[test]
fn directory_diagnostics_preserve_location_errors_for_disallowed_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let arb = Arborist::new(&root);
    let missing = root.join("lib/package.json");
    assert_eq!(
        arb.local_manifest_error("./lib"),
        Some((std::io::ErrorKind::NotFound, missing))
    );
    for spec in ["file:../lib", "./node_modules/a", "./.hidden", "./a/../b"] {
        assert!(arb.local_manifest_error(spec).is_none(), "{spec}");
    }
    #[cfg(unix)]
    {
        fs::write(root.join("file"), "").unwrap();
        assert_eq!(
            arb.local_manifest_error("./file/sub"),
            Some((
                std::io::ErrorKind::NotADirectory,
                root.join("file/sub/package.json")
            ))
        );
        std::os::unix::fs::symlink(root.join("absent"), root.join("alias")).unwrap();
        assert!(arb.local_manifest_error("./alias/child").is_none());
        fs::create_dir(root.join("lib")).unwrap();
        std::os::unix::fs::symlink(root.join("absent"), root.join("lib/package.json")).unwrap();
        assert!(arb.local_manifest_error("./lib").is_none());
    }
}
