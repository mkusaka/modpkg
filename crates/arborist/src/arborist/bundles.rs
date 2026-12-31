//! Bundled archives from build-ideal-tree.js and reify.js. The parent tarball
//! provides the bytes for its bundled descendants. Project-level bundle flags
//! describe the next pack and still require materializing dependencies.
use crate::{Error, Node, Tree};
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};

fn invalid(location: impl Into<String>) -> Error {
    Error::new("EINVALIDBUNDLE", location)
}
pub(super) fn names(pkg: &Value) -> Result<Vec<String>, Error> {
    let declared = pkg
        .get("bundleDependencies")
        .unwrap_or(&pkg["bundledDependencies"]);
    match declared {
        Value::Array(items) => items
            .iter()
            .map(|s| {
                s.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("Invalid bundled dependency name"))
            })
            .collect(),
        // PackageJson.syncNormalize takes the keys of object declarations
        // regardless of their values. Only accept direct package slots.
        Value::Object(map) => {
            for name in map.keys() {
                let slot = format!("node_modules/{name}");
                super::reify::validate_parents(&slot, |path| path == slot)
                    .map_err(|_| invalid("Invalid bundled dependency name"))?;
            }
            Ok(crate::node::declaration_entries(map)
                .map(|(name, _)| name.clone())
                .collect())
        }
        Value::Bool(true) => Ok(crate::node::dependency_entries(&pkg["dependencies"])
            .map(|(name, _)| name.into_owned())
            .collect()),
        Value::Null | Value::Bool(false) => Ok(vec![]),
        _ => Err(invalid("Invalid bundleDependencies")),
    }
}

fn directory(path: &Path) -> Result<Vec<String>, Error> {
    let error = || invalid(path.display().to_string());
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(error());
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(path).map_err(|_| error())? {
        let entry = item.map_err(|_| error())?;
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            return Err(error());
        }
        entries.push(entry.file_name().into_string().map_err(|_| error())?);
    }
    entries.sort();
    Ok(entries)
}

pub(super) fn children(path: &Path, parent: &str) -> Result<Vec<String>, Error> {
    let modules = path.join("node_modules");
    if modules
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for name in directory(&modules)? {
        if name.starts_with('@') {
            let entries = directory(&modules.join(&name))?;
            if entries.is_empty() {
                return Err(invalid(parent));
            }
            for leaf in entries {
                out.push(format!("{name}/{leaf}"));
            }
        } else {
            out.push(name);
        }
    }
    for name in &out {
        super::reify::validate_parents(&format!("node_modules/{name}"), |_| true)?;
    }
    Ok(out)
}

impl Tree {
    // A lock entry alone cannot grant permission to read a local file or
    // check out a repository. Require an exact project declaration and pin.
    fn direct_bundle_source(&self, node: &Node, resolved: &str) -> bool {
        if node.location != format!("node_modules/{}", node.name) {
            return false;
        }
        let Some(edge) = self.inventory.nodes[""].edges_out.get(&node.name) else {
            return false;
        };
        if edge.raw_spec != resolved || edge.spec != resolved || !node.dep_valid(resolved) {
            return false;
        }
        if resolved.starts_with("file:") && super::local::is_tarball(resolved) {
            return node.package["integrity"]
                .as_str()
                .is_some_and(|raw| modpkg_ssri::Integrity::parse(raw).is_ok());
        }
        resolved.starts_with("git+https://")
            && resolved.rsplit_once('#').is_some_and(|(_, rev)| {
                matches!(rev.len(), 40 | 64) && rev.bytes().all(|c| c.is_ascii_hexdigit())
            })
    }

    // Only ideal-tree completion may hydrate a direct non-registry archive.
    // Frozen linked installs use their own implicit-bundle authorization.
    pub(super) fn incomplete_bundle(&self, node: &Node, direct: bool) -> Result<bool, Error> {
        let pkg = &node.package;
        if node.is_top()
            || node.target.is_some()
            || (pkg.get("bundleDependencies").is_none() && pkg.get("bundledDependencies").is_none())
            || self.is_archive_member(node)
        {
            return Ok(false);
        }
        let Some(url) = pkg["resolved"].as_str() else {
            return Ok(false);
        };
        let registry = (url.starts_with("https://") || url.starts_with("http://"))
            && pkg["integrity"].as_str().is_some_and(|s| !s.is_empty());
        if !(registry || direct && self.direct_bundle_source(node, url)) {
            return Ok(false);
        }
        let missing = names(pkg)?.into_iter().any(|name| {
            node.edges_out
                .get(&name)
                .is_some_and(|edge| !edge.optional())
                && self
                    .inventory
                    .get(&format!("{}/node_modules/{name}", node.location))
                    .is_none()
        });
        Ok(missing && (!registry || !self.registry_package_names(node).is_empty()))
    }

    // npm linked locks describe bundled archives without their embedded
    // packages. Never treat a partially populated bundle as implicit.
    pub(super) fn implicit_bundle(&self, node: &Node) -> Result<bool, Error> {
        if node.is_top()
            || node.target.is_some()
            || self.is_archive_member(node)
            || !node.package["integrity"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        {
            return Ok(false);
        }
        let bundled = names(&node.package)?;
        if bundled.is_empty()
            || !bundled.iter().all(|name| {
                node.edges_out.contains_key(name)
                    && self
                        .inventory
                        .get(&format!("{}/node_modules/{name}", node.location))
                        .is_none()
            })
        {
            return Ok(false);
        }
        if self.incomplete_bundle(node, false)? {
            return Ok(true);
        }
        if !node.package["resolved"]
            .as_str()
            .is_some_and(super::local::is_tarball)
        {
            return Ok(false);
        }
        // No permission to read a local archive can originate from a lock
        // URL or registry manifest alone, including in incremental installs.
        Ok(node.edges_in.iter().any(|(from, name)| {
            let parent = &self.inventory.nodes[from];
            let edge = &parent.edges_out[name];
            (from.is_empty() || parent.is_top() && self.is_workspace(parent))
                && super::local::is_tarball(&edge.raw_spec)
                && node.dep_valid(&edge.spec)
                && (from.is_empty() && edge.spec == edge.raw_spec
                    || super::local::archive_request(from, &parent.package, &edge.raw_spec)
                        .as_deref()
                        == Some(edge.spec.as_str()))
        }))
    }

    pub(super) fn load_bundle(
        &mut self,
        location: &str,
        extract: &mut impl FnMut(&Node, &Path) -> Result<(), Error>,
        global_archive: bool,
        replacements: Option<&mut HashSet<String>>,
        loads: &mut Option<crate::timing::Batch>,
    ) -> Result<(), Error> {
        let node = &self.inventory.nodes[location];
        if names(&node.package)?.is_empty() {
            return Ok(());
        }
        // npm reports one loadBundles timer across all archive depths.
        // Measure only each actual extraction, graph import and validation.
        let _loading = loads
            .get_or_insert_with(|| crate::timing::Batch::new("reify:loadBundles"))
            .interval();
        let tmp = tempfile::tempdir().map_err(|e| Error::new("EIO", e.to_string()))?;
        let mut source = node.clone();
        source.registry_names = self.registry_package_names(node);
        source.set_workspace_source(self.workspace_source(node));
        extract(&source, tmp.path())?;
        let mut pending = vec![(location.to_owned(), tmp.path().to_owned())];
        let mut extracted = Vec::new();
        while let Some((parent, dir)) = pending.pop() {
            for name in children(&dir, &parent)? {
                let child = dir.join("node_modules").join(&name);
                let loc = format!("{parent}/node_modules/{name}");
                let mut pkg = super::reify::read_manifest(&child)?;
                let fields = pkg.as_object_mut().ok_or_else(|| invalid(&loc))?;
                for field in [
                    "resolved",
                    "integrity",
                    "_integrity",
                    "_resolved",
                    "patched",
                    "link",
                ] {
                    fields.shift_remove(field);
                }
                fields.insert("inBundle".into(), true.into());
                if !pkg["version"].is_string()
                    && (pkg.get("version").is_some() || pkg["name"] != name)
                {
                    return Err(invalid(loc));
                }
                let child_node = Node::new(&loc, pkg)?;
                self.inventory.add(child_node);
                extracted.push(loc.clone());
                pending.push((loc, child));
            }
        }
        self.resolve_edges();
        // Validate the extracted archive before walking its dependencies.
        // Other partial archives may still be waiting for their own turn.
        let mut reached = HashSet::new();
        self.validate_archive(
            &self.inventory.nodes[location],
            &mut reached,
            global_archive,
        )?;
        // A carrier can include a copy of a direct dependency that is
        // outside its declared bundle closure. Discard its metadata and
        // reserve the same slot for a fresh registry resolution. Frozen
        // loads cannot invent additional requests.
        let mut changed = false;
        let mut replacements = replacements;
        for extra in extracted.into_iter().filter(|loc| !reached.contains(loc)) {
            let Some(slots) = &mut replacements else {
                return Err(invalid(extra));
            };
            let child = &self.inventory.nodes[&extra];
            let owner = &self.inventory.nodes[location];
            if extra != format!("{location}/node_modules/{}", child.name)
                || !owner
                    .edges_out
                    .get(&child.name)
                    .is_some_and(|edge| edge.prod())
                || owner.bundles(&child.name)
                || child.package_name() != child.name
            {
                return Err(invalid(extra));
            }
            self.inventory.delete(&extra);
            slots.insert(extra);
            changed = true;
        }
        if changed {
            self.resolve_edges();
        }
        Ok(())
    }

    /// Project-level bundleDependencies mark packages for a future pack. Only
    /// dependencies bundled inside an ancestor archive skip extraction.
    pub fn is_archive_member(&self, node: &Node) -> bool {
        node.package["inBundle"] == true
            && node.location.match_indices("/node_modules/").any(|(i, _)| {
                self.inventory
                    .get(&node.location[..i])
                    .is_some_and(|parent| {
                        !parent.is_top() && names(&parent.package).is_ok_and(|n| !n.is_empty())
                    })
            })
    }

    pub(super) fn mark_project_bundle_members(&mut self) -> Result<(), Error> {
        for location in self.project_bundle_members()? {
            self.inventory
                .nodes
                .get_mut(location.as_str())
                .unwrap()
                .package["inBundle"] = true.into();
        }
        Ok(())
    }

    // A root bundle includes the hoisted dependencies of each selected
    // package. Unlike archive members these retain registry metadata.
    pub(super) fn project_bundle_members(&self) -> Result<HashSet<String>, Error> {
        let mut reached = HashSet::new();
        if let Some(root) = self.root() {
            let mut queue: Vec<_> = names(&root.package)?
                .iter()
                .filter_map(|name| root.edges_out.get(name)?.to.clone())
                .collect();
            let mut seen = HashSet::new();
            while let Some(location) = queue.pop() {
                if !seen.insert(location.clone()) {
                    continue;
                }
                let package = &self.inventory.nodes[&location];
                // A link's target has no physical node_modules parent.
                // Bundling a workspace link does not bundle the workspace's
                // registry dependencies (npm/cli's @npmcli/query case).
                if package.is_top() || package.target.is_some() {
                    continue;
                }
                if !self.is_archive_member(package) {
                    reached.insert(location);
                }
                queue.extend(
                    package
                        .edges_out
                        .values()
                        .filter(|e| e.kind != crate::EdgeType::Dev)
                        .filter_map(|e| e.to.clone()),
                );
            }
        }
        Ok(reached)
    }

    // Legacy locks lack peer declarations that Arborist discovers when
    // unpacking dependencies. Only complete missing peer maps;
    // never replace existing edges or trigger resolution of new packages.
    pub(super) fn restore_payload_peers(
        &mut self,
        peers: Vec<(String, Value, Value)>,
    ) -> Result<(), Error> {
        let mut added = Vec::new();
        for (location, deps, meta) in peers {
            let node = &mut self.inventory.nodes[&location];
            node.package["peerDependencies"] = deps;
            if !meta.is_null() {
                node.package["peerDependenciesMeta"] = meta;
            }
            let hydrated = Node::new(&location, node.package.clone())?;
            for (name, edge) in hydrated.edges_out {
                if !edge.peer() || node.edges_out.contains_key(&name) {
                    continue;
                }
                if modpkg_node_semver::Range::parse(&edge.spec).is_err() {
                    return Err(Error::new("EINVALIDPACKAGEDATA", location));
                }
                added.push((location.clone(), name.clone()));
                node.edges_out.insert(name, edge);
            }
        }
        self.reload_edges()?;
        for (location, name) in added {
            let edge = &self.inventory.nodes[&location].edges_out[&name];
            if !(edge.optional() && edge.to.is_none() || self.edge_valid(edge)) {
                let node = &self.inventory.nodes[&location];
                return Err(if self.is_archive_member(node) {
                    invalid(location)
                } else {
                    Error::new("EINVALIDPACKAGEDATA", location)
                });
            }
        }
        Ok(())
    }

    // npm v1 sometimes retained the original registry tarball metadata on
    // embedded packages. It describes an identity, never a source to fetch.
    // Only accept unmodified pins at the same location in the input lock.
    pub(super) fn legacy_registry_pin(&self, node: &Node) -> bool {
        let Some(pin) = self
            .original
            .as_ref()
            .filter(|lock| lock.version == 1)
            .and_then(|lock| lock.packages.get(&node.location))
        else {
            return false;
        };
        let name = node.package_name();
        let base = name.rsplit('/').next().unwrap_or_default();
        let Some(version) = node.version.as_deref() else {
            return false;
        };
        let url = format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz");
        pin["resolved"] == url
            && pin["integrity"]
                .as_str()
                .is_some_and(|sri| modpkg_ssri::Integrity::parse(sri).is_ok())
            && ["resolved", "integrity", "version"]
                .into_iter()
                .all(|key| pin[key] == node.package[key])
            && self.registry_package_names(node) == [name]
    }

    // Some v1 locks omitted the bundled flag even on a complete nested
    // tree. Recover it only from a matching, pinned supplemental manifest.
    // Never add a dependency or traverse outside the enclosing archive.
    pub(super) fn restore_legacy_bundle(&mut self, location: &str, manifest: &Value) {
        let owner = &self.inventory.nodes[location];
        let Ok(roots) = names(manifest) else {
            return;
        };
        if roots.is_empty() || !self.legacy_registry_pin(owner) {
            return;
        }

        // A v1 lock marks members, not entry points. A hoisted transitive
        // member can also satisfy a direct request. Refine the inferred
        // list only if the pinned manifest describes the very same archive.
        let inferred = owner.package.get("bundleDependencies");
        if let Some(list) = inferred {
            let Some(previous) = list.as_array() else {
                return;
            };
            if !crate::diff::same_source(manifest, &owner.package)
                || roots
                    .iter()
                    .any(|name| !previous.iter().any(|v| v == name.as_str()))
            {
                return;
            }
        }
        let prefix = format!("{location}/node_modules/");
        let mut queue = Vec::new();
        for name in &roots {
            let path = format!("{prefix}{name}");
            let Some(edge) = owner.edges_out.get(name) else {
                return;
            };
            if edge.to.as_ref() != Some(&path) || !self.edge_valid(edge) {
                return;
            }
            queue.push(path);
        }
        let mut members = HashSet::new();
        while let Some(key) = queue.pop() {
            if !members.insert(key.clone()) {
                continue;
            }
            let child = &self.inventory.nodes[&key];
            if child.target.is_some() {
                return;
            }
            if inferred.is_some() {
                if child.package["inBundle"] != true {
                    return;
                }
            } else if !self.legacy_registry_pin(child) {
                return;
            }
            for edge in child.edges_out.values().filter(|edge| !edge.peer()) {
                if let Some(next) = edge.to.as_ref().filter(|s| s.starts_with(&prefix)) {
                    queue.push(next.clone());
                }
            }
        }
        if inferred.is_some() {
            if self.inventory.iter().any(|(loc, node)| {
                loc.starts_with(&prefix)
                    && node.package["inBundle"] == true
                    && !members.contains(loc)
            }) {
                return;
            }
            self.inventory.nodes[location].package["bundleDependencies"] = roots.into();
            return;
        }
        self.inventory.nodes[location].package["bundleDependencies"] = roots.into();
        for member in members {
            self.inventory.nodes[&member].package["inBundle"] = true.into();
        }
    }

    // A versionless child must be a direct payload of an unversioned
    // global file install. Its containing archive supplies the integrity pin.
    fn unversioned_child(&self, owner: &Node, child: &Node) -> bool {
        owner.name == owner.package_name()
            && owner.package.get("version").is_none()
            && child.package.get("version").is_none()
            && child.name == child.package_name()
            && child.location == format!("{}/node_modules/{}", owner.location, child.name)
            && owner.bundles(&child.name)
            && owner.edges_out.get(&child.name).is_some_and(|edge| {
                edge.kind == crate::EdgeType::Prod
                    && matches!(edge.raw_spec.as_str(), "" | "*")
                    && edge.raw_spec == edge.spec
                    && edge.to.as_deref() == Some(child.location.as_str())
            })
            && owner.package["resolved"].as_str().is_some_and(|source| {
                source.starts_with("file:") && self.direct_bundle_source(owner, source)
            })
    }

    fn validate_archive(
        &self,
        node: &Node,
        reached: &mut HashSet<String>,
        global_archive: bool,
    ) -> Result<(), Error> {
        let loc = &node.location;
        let bundled = names(&node.package)?;
        if bundled.is_empty() {
            return Ok(());
        }
        let prefix = format!("{loc}/node_modules/");
        let mut queue = Vec::new();
        for name in bundled {
            let child = format!("{prefix}{name}");
            if self.inventory.get(&child).is_none()
                && node
                    .edges_out
                    .get(&name)
                    .is_some_and(|edge| edge.optional())
            {
                continue;
            }
            if !node.edges_out.contains_key(&name) {
                return Err(invalid(&child));
            }
            queue.push(child);
        }
        while let Some(key) = queue.pop() {
            if !reached.insert(key.clone()) {
                continue;
            }
            let child = self.inventory.get(&key).ok_or_else(|| invalid(&key))?;
            if child.package["inBundle"] != true
                || child.target.is_some()
                || (child.version.is_none()
                    && !(global_archive && self.unversioned_child(node, child)))
                || !child.package["patched"].is_null()
                || ((!child.package["integrity"].is_null() || !child.package["resolved"].is_null())
                    && !self.legacy_registry_pin(child))
            {
                return Err(invalid(key));
            }
            for next in child.edges_out.values().filter_map(|e| e.to.as_ref()) {
                if next.starts_with(&prefix)
                    && self.inventory.nodes[next].package["inBundle"] == true
                {
                    queue.push(next.clone());
                }
            }
        }
        Ok(())
    }

    // A lockfile cannot make an arbitrary package a bundle member by setting
    // inBundle. It must be reachable from one of the archive's selected roots.
    pub(super) fn validate_bundle_layout(
        &self,
        linked: bool,
        global_archive: bool,
    ) -> Result<HashSet<String>, Error> {
        let mut deferred = HashSet::new();
        let mut reached = HashSet::new();
        for (_, node) in self.inventory.iter() {
            if node.is_top() || node.target.is_some() || self.is_archive_member(node) {
                continue;
            }
            if linked && self.implicit_bundle(node)? {
                deferred.insert(node.location.clone());
                continue;
            }
            self.validate_archive(node, &mut reached, global_archive)?;
        }
        reached.extend(self.project_bundle_members()?);
        for (loc, node) in self.inventory.iter() {
            if node.package["inBundle"] == true && !reached.contains(loc) {
                return Err(invalid(loc));
            }
        }
        Ok(deferred)
    }
}

// Edge.bundled only describes an explicit bundle declaration. Node.inBundle
// also accounts for nested and hoisted dependencies of the bundled package.
impl Node {
    pub fn bundles(&self, name: &str) -> bool {
        let fields = self
            .package
            .get("bundleDependencies")
            .unwrap_or(&self.package["bundledDependencies"]);
        match fields {
            Value::Bool(true) => {
                crate::node::dependency_metadata(&self.package["dependencies"], name).is_some()
            }
            Value::Array(list) => list.iter().any(|item| item == name),
            Value::Object(map) => map.contains_key(name),
            _ => false,
        }
    }
}

impl Tree {
    /// Read-only bundle membership for explain and query. Installation uses
    /// is_archive_member because root bundles must still be installed.
    pub fn bundled_locations(&self) -> HashSet<&str> {
        self.bundle_members(true)
    }

    // The forward bundle walk is a superset. getBundler shares its
    // visited set across the parent and incoming-edge walks, so a
    // cycle through the owner can exclude a hoisted dependency.
    pub(crate) fn inspected_bundle_members(&self) -> HashSet<&str> {
        let mut bundled = self.bundle_members(false);
        bundled.retain(|loc| self.bundler(loc).is_some());
        bundled
    }

    // Lock projection may infer missing flags from live declarations.
    // A stored inBundle marker alone cannot confer membership on others.
    pub(crate) fn bundle_members(&self, include_recorded: bool) -> HashSet<&str> {
        let mut children = std::collections::HashMap::<&str, Vec<&str>>::new();
        let mut pending = vec![];
        for (loc, node) in self.inventory.iter() {
            // A physical subdirectory inside an installed package can
            // have an fsParent without belonging to that parent's bundle.
            let Some(parent) = node.in_node_modules() else {
                continue;
            };
            children.entry(parent).or_default().push(loc);
            if include_recorded && node.package["inBundle"] == true
                || self
                    .inventory
                    .get(parent)
                    .is_some_and(|p| p.bundles(&node.name))
            {
                pending.push((parent, loc));
            }
        }
        let mut seen = HashSet::new();
        let mut bundled = HashSet::new();
        while let Some((owner, location)) = pending.pop() {
            if !seen.insert((owner, location)) {
                continue;
            }
            bundled.insert(location);
            if let Some(nested) = children.get(location) {
                pending.extend(nested.iter().map(|&child| (owner, child)));
            }
            if let Some(node) = self.inventory.get(location) {
                for to in node
                    .edges_out
                    .values()
                    .filter_map(|edge| edge.to.as_deref())
                {
                    if self.inventory.get(to).and_then(Node::in_node_modules) == Some(owner) {
                        pending.push((owner, to));
                    }
                }
            }
        }
        bundled
    }
}

impl crate::Arborist {
    pub fn lockfile_for_install(
        &self,
        tree: &Tree,
        requested: Option<u64>,
        omit_registry_resolved: bool,
    ) -> Result<Value, Error> {
        tree.lockfile_for_strategy(requested, omit_registry_resolved, self.linked)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Arborist, Shrinkwrap};
    use serde_json::json;

    // npm/cli 7acc3775 lib/node.js getBundler after PackageJson.syncNormalize.
    // Object keys count even when their values are false or null.
    #[test]
    fn object_bundle_declarations_match_their_array_form() {
        for field in ["bundleDependencies", "bundledDependencies"] {
            let pkg = json!({
                "name":"project",
                "dependencies":{"a":"1","@scope/b":"1","c":"1"},
                (field):{"a":false,"@scope/b":null}
            });
            assert_eq!(super::names(&pkg).unwrap(), ["a", "@scope/b"]);
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{
                    "":pkg,
                    "node_modules/a":{"version":"1.0.0"},
                    "node_modules/@scope/b":{"version":"1.0.0"},
                    "node_modules/c":{"version":"1.0.0"}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let members = tree.project_bundle_members().unwrap();
            assert_eq!(members.len(), 2);
            assert!(members.contains("node_modules/a"));
            assert!(members.contains("node_modules/@scope/b"));
            for key in ["../a", "a/node_modules/b", "@scope"] {
                let invalid = json!({(field):{(key):true}});
                assert_eq!(super::names(&invalid).unwrap_err().code, "EINVALIDBUNDLE");
            }
        }
    }

    // npm 11.21.3 PackageJson.syncNormalize expands bundleDependencies
    // before optionalDedupe deletes the matching production declaration.
    #[test]
    fn true_bundle_keeps_numeric_names_before_optional_deduplication() {
        for field in ["bundleDependencies", "bundledDependencies"] {
            let pkg = json!({
                "name":"project","dependencies":["1","2"],
                "optionalDependencies":["3"],(field):true
            });
            assert_eq!(super::names(&pkg).unwrap(), ["0", "1"]);
            let node = crate::Node::new("", pkg).unwrap();
            assert!(node.bundles("0"));
            assert!(node.bundles("1"));
            assert!(!node.bundles("01"));
            let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
            assert_eq!(meta["bundleDependencies"], json!(["0", "1"]));
            assert_eq!(meta["dependencies"], json!([null, "2"]));
        }
    }

    // npm/cli 7acc3775 lib/node.js inBundle vs inDepBundle and
    // lib/shrinkwrap.js metaFromNode vs #buildLegacyLockfile.
    #[test]
    fn project_bundles_and_dependency_bundles_have_distinct_legacy_flags() {
        let inner = "node_modules/host/node_modules/inner";
        for marked in [false, true] {
            let mut packages = json!({
                "":{"name":"root","dependencies":{"a":"1","b":"1","host":"1"},
                    "bundleDependencies":["a"]},
                "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}},
                "node_modules/b":{"version":"1.0.0"},
                "node_modules/host":{"version":"1.0.0","dependencies":{"inner":"1"},
                    "bundleDependencies":["inner"]},
                (inner):{"version":"1.0.0"}
            });
            let members = ["node_modules/a", "node_modules/b", inner];
            if marked {
                for loc in members {
                    packages[loc]["inBundle"] = true.into();
                }
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":packages}));
            let tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let v2 = tree.lockfile_with_version(Some(2)).unwrap();
            let hidden = tree.hidden_lockfile().unwrap();
            for table in [&v2, &hidden] {
                for loc in members {
                    assert_eq!(table["packages"][loc]["inBundle"], true);
                }
                let host = &table["packages"]["node_modules/host"];
                assert!(host.get("inBundle").is_none());
            }
            let v1 = tree.lockfile_with_version(Some(1)).unwrap();
            for deps in [&v1["dependencies"], &v2["dependencies"]] {
                for name in ["a", "b"] {
                    assert!(deps[name].get("bundled").is_none());
                }
                assert_eq!(deps["host"]["dependencies"]["inner"]["bundled"], true);
            }
        }
    }

    // npm/cli 7acc3775 lib/node.js getBundler follows parent, not fsParent.
    #[test]
    fn a_physical_top_inside_a_bundle_can_own_an_independent_bundle() {
        let owner = "node_modules/owner";
        let data = "node_modules/owner/data";
        let dep = "node_modules/owner/data/node_modules/dep";
        for independent in [false, true] {
            let mut packages = json!({
                "":{"name":"project","bundleDependencies":["owner","data"]},
                (owner):{"version":"1.0.0"},
                (data):{"name":"data","version":"1.0.0"},
                (dep):{"version":"1.0.0"}
            });
            if independent {
                packages[data]["bundleDependencies"] = json!(["dep"]);
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let bundled = tree.bundled_locations();
            for (location, expected) in [(owner, true), (data, false), (dep, independent)] {
                assert_eq!(tree.bundler(location).is_some(), expected);
                assert_eq!(bundled.contains(location), expected);
            }
        }
    }

    #[test]
    fn inferred_entry_points_can_shrink_without_losing_archive_members() {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion": 1,
            "requires": true,
            "dependencies": {"owner": {
                "version": "1.0.0",
                "resolved": "https://registry.npmjs.org/owner/-/owner-1.0.0.tgz",
                "integrity": "sha1-hX/Kv8M5fSYluCKCYuhqp6ARsF0=",
                "requires": {"a": "1", "b": "1", "z": "1"},
                "dependencies": {
                    "a": {"version": "1.0.0", "bundled": true},
                    "b": {"version": "1.0.0", "bundled": true},
                    "z": {"version": "1.0.0", "bundled": true, "requires": {"a": "1"}}
                }
            }}
        }))
        .unwrap();
        let root = json!({"name": "root", "dependencies": {"owner": "1"}});
        let mut tree = Arborist::load_from_shrinkwrap(lock, Some(root)).unwrap();
        let owner = "node_modules/owner";
        let mut manifest = tree.inventory.nodes[owner].package.clone();
        let inferred = json!(["a", "b", "z"]);
        assert_eq!(manifest["bundleDependencies"], inferred);
        for rejected in [json!(["z"]), json!(["z", "b", "missing"])] {
            manifest["bundleDependencies"] = rejected;
            tree.restore_legacy_bundle(owner, &manifest);
            let package = &tree.inventory.nodes[owner].package;
            assert_eq!(package["bundleDependencies"], inferred);
        }
        manifest["bundleDependencies"] = json!(["z", "b"]);
        tree.restore_legacy_bundle(owner, &manifest);
        let package = &tree.inventory.nodes[owner].package;
        assert_eq!(package["bundleDependencies"], json!(["z", "b"]));
        for name in ["a", "b", "z"] {
            let path = format!("{owner}/node_modules/{name}");
            let member = tree.inventory.get(&path).unwrap();
            assert_eq!(member.package["inBundle"], true);
        }
    }
}

#[cfg(test)]
#[test]
fn early_bundle_extraction_checks_direct_workspace_sources() {
    let url = "https://workspace.invalid/demo.tgz";
    let data = serde_json::json!({"lockfileVersion":3,"packages":{
        "":{"name":"app","workspaces":["packages/*"]},
        "node_modules/member":{"resolved":"packages/member","link":true},
        "packages/member":{"name":"member","version":"1.0.0","dependencies":{"demo":url}},
        "node_modules/demo":{
            "version":"1.0.0","resolved":url,
            "bundleDependencies":["child"],"dependencies":{"child":"1"}
        }
    }});
    let lock = crate::Shrinkwrap::from_json(data).unwrap();
    let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
    // This callback runs before the ordinary extraction pass has populated
    // the inventory's request identities. No actual fetch is necessary.
    let error = tree
        .load_bundle(
            "node_modules/demo",
            &mut |node, _| {
                assert_eq!(node.workspace_source(), Some(url));
                assert!(node.registry_names.is_empty());
                Err(crate::Error::new("EPROBE", "stop before extraction"))
            },
            false,
            None,
            &mut None,
        )
        .unwrap_err();
    assert_eq!(error.code, "EPROBE");
}
