//! npm's in-memory Shrinkwrap load/reset/commit path for editing metadata.
//! Install and ci use the strict reader instead. This editor retains the
//! existing legacy tree independently of the package table, as in npm's
//! commit without an attached Arborist tree.
use super::{legacy, Shrinkwrap};
use crate::{node::detached::folder_name, Error, Flags, Node};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// An editor can only be obtained by loading or resetting its document.
/// npm's runtime "run load() before getting or setting data" state is
/// unrepresentable here. The same applies to edits, rendering and saving.
///
/// ```compile_fail,E0381
/// use modpkg_arborist::shrinkwrap::LockfileEditor;
/// fn uninitialized_editor() {
///     let mut editor: LockfileEditor;
///     let _ = editor.get("");
/// }
/// ```
///
/// ```compile_fail,E0381
/// use modpkg_arborist::shrinkwrap::LockfileEditor;
/// fn uninitialized_delete() {
///     let mut editor: LockfileEditor;
///     let _ = editor.delete("node_modules/a");
/// }
/// ```
///
/// ```compile_fail,E0381
/// use modpkg_arborist::shrinkwrap::LockfileEditor;
/// fn uninitialized_add() {
///     let node = modpkg_arborist::Node::new("", serde_json::json!({})).unwrap();
///     let mut editor: LockfileEditor;
///     let _ = editor.add(&node, Default::default());
/// }
/// ```
///
/// ```compile_fail,E0381
/// use modpkg_arborist::shrinkwrap::LockfileEditor;
/// fn uninitialized_commit() {
///     let editor: LockfileEditor;
///     let _ = editor.commit(None);
/// }
/// ```
///
/// ```compile_fail,E0381
/// use modpkg_arborist::shrinkwrap::LockfileEditor;
/// fn uninitialized_render() {
///     let editor: LockfileEditor;
///     let _ = editor.render(None, None);
/// }
/// ```
///
/// ```compile_fail,E0381
/// use modpkg_arborist::shrinkwrap::LockfileEditor;
/// fn uninitialized_save() {
///     let editor: LockfileEditor;
///     let _ = editor.save(None, None);
/// }
/// ```
pub struct LockfileEditor {
    pub filename: PathBuf,
    pub loaded_from_disk: bool,
    pub original_version: Option<u64>,
    pub ancient_lockfile: bool,
    pub indent: String,
    newline: &'static str,
    hidden: bool,
    data: Value,
}

fn io_error(e: std::io::Error) -> Error {
    Error::new(
        match e.kind() {
            ErrorKind::NotFound => "ENOENT",
            ErrorKind::PermissionDenied => "EACCES",
            _ => "EIO",
        },
        e.to_string(),
    )
}

// An editor holds shrinkwrap metadata before loadVirtual assigns bundle
// roots or supplies default folder names to unnamed link targets.
fn editor_packages(data: &Value) -> Result<serde_json::Map<String, Value>, Error> {
    let mut packages = legacy::migrate(data)?;
    for (location, value) in &mut packages {
        let Some(meta) = value.as_object_mut() else {
            continue;
        };
        meta.shift_remove("from");
        meta.shift_remove("bundleDependencies");
        if !location.is_empty() && !location.starts_with("node_modules/") {
            meta.shift_remove("name");
        }
        if let Some(bundled) = meta.get_mut("inBundle") {
            if bundled.as_str() == Some("true") {
                *bundled = true.into();
            }
        }
    }
    Ok(packages)
}

pub(super) fn stale_top(tree: &crate::Tree, node: &Node, parents: &BTreeMap<&str, bool>) -> bool {
    !node.location.is_empty()
        && node.is_top()
        && !node
            .location
            .match_indices('/')
            .any(|(i, _)| parents.contains_key(&node.location[..i]))
        && tree
            .fs_parent_of(&node.location)
            .is_none_or(|parent| parent.location.is_empty())
}

// npm creates an empty filesystem parent when dependency resolution
// consults a directory without a manifest. Derive these placeholders
// only from the inspected graph, never by opening an ancestor on disk.
fn add_lookup_parents(tree: &crate::Tree, packages: &mut serde_json::Map<String, Value>) {
    for (location, node) in tree.inventory.iter() {
        let Some(parent) = node.in_node_modules() else {
            continue;
        };
        let mut incoming = node.edges_in.iter();
        let external = parent.starts_with("../") && incoming.any(|(p, _)| p.starts_with("../"));
        let sibling = node.sibling_slot() == Some(parent)
            && node
                .edges_in
                .iter()
                .any(|(from, _)| crate::node::package_parent(from) == Some(parent));
        if (external || sibling)
            && tree.inventory.get(parent).is_none()
            && packages.contains_key(location)
        {
            packages.entry(parent).or_insert_with(|| json!({}));
        }
    }
}

// Shrinkwrap.commit retains dummy parents of active workspace
// dependencies. Extraneous filesystem tops are dropped unless nested
// under another package, just like ordinary filesystem children.
pub(super) fn add_display_parents(
    tree: &crate::Tree,
    packages: &mut serde_json::Map<String, Value>,
    parents: &BTreeMap<&str, bool>,
) {
    for (&slot, &extraneous) in parents {
        if slot.starts_with("../") {
            continue;
        }
        let meta = if extraneous {
            let nested = slot.split('/').any(|part| part == "node_modules")
                || slot.match_indices('/').any(|(i, _)| {
                    tree.inventory.get(&slot[..i]).is_some() || parents.contains_key(&slot[..i])
                });
            if !nested {
                continue;
            }
            json!({"extraneous":true})
        } else {
            json!({})
        };
        packages.insert(slot.into(), meta);
    }
}

impl LockfileEditor {
    /// Discover the target without reading the old contents.
    pub fn reset(root: &Path, hidden: bool) -> Result<Self, Error> {
        let root = std::path::absolute(root).map_err(io_error)?;
        let filename = root.join(if hidden {
            "node_modules/.package-lock.json"
        } else {
            "package-lock.json"
        });
        Ok(Self {
            loaded_from_disk: filename.is_file(),
            filename,
            original_version: Some(3),
            ancient_lockfile: false,
            indent: String::new(),
            newline: "\n",
            hidden,
            data: json!({"lockfileVersion":3,"requires":true,"packages":{},"dependencies":{}}),
        })
    }

    /// Missing or unparsable public files open as empty metadata. Never
    /// discard a newer version or silently downgrade a protected graph.
    pub fn load(root: &Path) -> Result<Self, Error> {
        let mut editor = Self::reset(root, false)?;
        editor.original_version = None;
        // Path::is_file() alone treats permission failures as absence.
        match editor.filename.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => {
                return Err(Error::new(
                    "EINVALIDLOCK",
                    "Refusing to open symlinked lockfile",
                ));
            }
            Ok(meta) if meta.is_file() => editor.loaded_from_disk = true,
            Ok(_) => return Ok(editor),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(editor),
            Err(e) => return Err(io_error(e)),
        }
        let text = fs::read_to_string(&editor.filename).map_err(io_error)?;
        let Ok(Value::Object(mut obj)) = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        else {
            editor.loaded_from_disk = false;
            return Ok(editor);
        };
        if let Some(value) = obj.get("lockfileVersion") {
            let version = value
                .as_u64()
                .filter(|v| (1..=4).contains(v))
                .ok_or_else(|| Error::new("ELOCKFILEVERSION", "Unsupported lockfileVersion"))?;
            editor.original_version = Some(version);
        }
        editor.ancient_lockfile = editor.original_version.unwrap_or_default() < 2
            && obj.get("requires") != Some(&Value::Bool(true));
        if !obj.contains_key("packages") && obj.contains_key("dependencies") {
            let mut packages = editor_packages(&Value::Object(obj.clone()))?;
            let path = root.join("package.json");
            if path.is_symlink() {
                return Err(Error::new(
                    "EINVALIDLOCK",
                    "Refusing to open a symlinked manifest",
                ));
            }
            if let Ok(pkg) = fs::read(path) {
                if let Ok(manifest) = serde_json::from_slice(&pkg) {
                    let node = Node::new("", manifest)?;
                    packages.insert(
                        String::new(),
                        Shrinkwrap::meta_from_node(&node, Flags::default())?,
                    );
                }
            }
            obj.insert("packages".into(), Value::Object(packages));
        }
        for key in ["packages", "dependencies"] {
            if !obj.entry(key).or_insert_with(|| json!({})).is_object() {
                return Err(Error::new("EINVALIDLOCK", format!("Invalid {key} table")));
            }
        }
        obj.insert("requires".into(), true.into());
        obj.insert(
            "lockfileVersion".into(),
            editor
                .original_version
                .filter(|v| *v > 1)
                .unwrap_or(3)
                .into(),
        );
        editor.indent = Shrinkwrap::detect_indent(&text)
            .unwrap_or_default()
            .to_owned();
        if text.contains("\r\n") {
            editor.newline = "\r\n";
        }
        editor.data = Value::Object(obj);
        Ok(editor)
    }

    pub fn clear(&mut self) {
        let version = self.data["lockfileVersion"].clone();
        self.original_version = version.as_u64();
        self.ancient_lockfile = false;
        self.data =
            json!({"lockfileVersion":version,"requires":true,"packages":{},"dependencies":{}});
    }

    pub fn data(&self) -> &Value {
        &self.data
    }

    /// Read cached v2+ metadata, falling back to the retained legacy table.
    /// Only the requested entry and its link target populate the cache.
    pub fn get(&mut self, location: &str) -> Result<Value, Error> {
        if let Some(meta) = self.data["packages"].get(location) {
            return Ok(meta.clone());
        }
        if !location.starts_with("node_modules/")
            || self.data["dependencies"]
                .as_object()
                .is_none_or(|d| d.is_empty())
        {
            return Ok(json!({}));
        }
        let mut entries = editor_packages(&self.data)?;
        let Some(meta) = entries.shift_remove(location) else {
            return Ok(json!({}));
        };
        if meta["link"] == true {
            if let Some(target) = meta["resolved"].as_str() {
                if let Some(data) = entries.shift_remove(target) {
                    self.data["packages"]
                        .as_object_mut()
                        .unwrap()
                        .entry(target)
                        .or_insert(data);
                }
            }
        }
        self.data["packages"][location] = meta.clone();
        Ok(meta)
    }

    fn project_root(&self) -> Option<&Path> {
        let dir = self.filename.parent()?;
        Some(if self.hidden {
            dir.parent().unwrap_or(dir)
        } else {
            dir
        })
    }

    /// Rebase metadata on the actual target of a linked project. A detached
    /// target keeps its existing graph flags when the link becomes the root.
    pub fn add_link_root(&mut self, tree: &crate::Tree, location: &str) -> Result<(), Error> {
        let link = tree
            .link(location)
            .ok_or_else(|| Error::new("EMISSINGTARGET", location))?;
        let target = link.target();
        let base = target.location.as_str();
        let flags = tree.calc_dep_flags(Flags::default());
        let bundled = tree.inspected_bundle_members();
        let mut packages = serde_json::Map::new();
        for (path, node) in tree.inventory.iter() {
            let Some(relative) = legacy::package_key(path, base) else {
                continue;
            };
            let failed = node.inert() && !crate::node::truthy(&node.package["version"]);
            if failed && !relative.is_empty() {
                continue;
            }
            let mut meta = Shrinkwrap::meta_with_tree(node, flags[path], Some(tree))?;
            if let Some(dest) = &node.target {
                let rel = crate::relpath::relpath(Path::new(base), Path::new(dest));
                meta["resolved"] = rel.into();
            } else {
                if bundled.contains(path) {
                    meta["inBundle"] = true.into();
                }
                // Virtual rows store file specs relative to the original
                // project. An absolute file spec already identifies its
                // destination, so use the new lock's directory directly.
                if let Some(dest) = meta["resolved"]
                    .as_str()
                    .and_then(|spec| spec.strip_prefix("file:"))
                    .map(Path::new)
                {
                    let from = if dest.is_absolute() {
                        self.project_root().unwrap_or(Path::new(base))
                    } else {
                        Path::new(base)
                    };
                    let rel = crate::relpath::relpath(from, dest);
                    meta["resolved"] = format!("file:{rel}").into();
                }
            }
            // commit includes a project entry only when it has fields.
            // An empty child, in contrast, can be a valid local package.
            if !relative.is_empty() || meta.as_object().is_some_and(|row| !row.is_empty()) {
                packages.insert(relative.into(), meta);
            }
        }
        let packages = Value::Object(packages);
        // Keep the same live graph for commit(Some(1)) and commit(Some(2)).
        // Rehydrating the rebased table would lose individual link flags.
        let dependencies = if self.hidden {
            None
        } else {
            Some(tree.walk_legacy_dependencies(&packages, false, false, Some(&flags), base)?)
        };
        self.clear();
        self.data["packages"] = packages;
        // A reset hidden lock has no inherited header and commit skips
        // #buildLegacyLockfile entirely.
        let Some(dependencies) = dependencies else {
            return Ok(());
        };
        if dependencies.is_empty() {
            self.data
                .as_object_mut()
                .unwrap()
                .shift_remove("dependencies");
        } else {
            self.data["dependencies"] = Value::Object(dependencies);
        }
        // The target is the metadata root but not Node.root. The
        // legacy header therefore retains aliases and reads the live
        // manifest even if the link still has an earlier snapshot.
        let name = &target.package["name"];
        self.data["name"] = if crate::node::truthy(name) {
            name.clone()
        } else {
            target.name.clone().into()
        };
        if let Some(version) = target.legacy_registry_version() {
            self.data["version"] = version;
        }
        if flags[base].extraneous {
            self.data["extraneous"] = true.into();
        }
        Ok(())
    }

    pub fn add(&mut self, node: &Node, flags: Flags) -> Result<(), Error> {
        let meta = Shrinkwrap::meta_from_node(node, flags)?;
        if node.location.is_empty() {
            // #buildLegacyLockfile reads packageName and version
            // before falling back to the project directory name.
            if crate::node::truthy(&node.package["name"]) {
                self.data["name"] = node.package["name"].clone();
            } else if !node.name.is_empty() {
                self.data["name"] = node.name.clone().into();
            } else if let Some(name) = self.project_root().and_then(folder_name) {
                self.data["name"] = name.into();
            }
            if crate::node::truthy(&node.package["version"]) {
                self.data["version"] = node.package["version"].clone();
            }
            if meta == json!({}) {
                // Shrinkwrap.commit replaces the root row. An empty
                // replacement must not retain the previous manifest.
                self.data["packages"]
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("");
                return Ok(());
            }
        }
        self.data["packages"][&node.location] = meta;
        Ok(())
    }

    // shrinkwrap.js updates the project name and keeps a loaded version
    // when the owner no longer declares one. The root record itself only
    // includes fields from the current manifest. Preserve unrelated metadata.
    pub(crate) fn refresh_pruned_root(&mut self, node: &Node) -> bool {
        let name = node.package_name();
        let mut changed = false;
        if !name.is_empty() && self.data["name"] != name {
            self.data["name"] = name.into();
            changed = true;
        }
        let version = node.package["version"].as_str().filter(|v| !v.is_empty());
        if let Some(version) = version.filter(|v| self.data["version"] != *v) {
            self.data["version"] = version.into();
            changed = true;
        }
        let Some(packages) = self.data["packages"].as_object_mut() else {
            return changed;
        };
        let record = packages.entry("").or_insert_with(|| json!({}));
        if let Some(fields) = record.as_object_mut() {
            for key in ["name", "version"] {
                let value = node.package[key].as_str().filter(|s| !s.is_empty());
                if let Some(value) = value {
                    if fields.get(key).and_then(Value::as_str) != Some(value) {
                        fields.insert(key.into(), value.into());
                        changed = true;
                    }
                } else {
                    changed |= fields.shift_remove(key).is_some();
                }
            }
            if fields.is_empty() {
                packages.shift_remove("");
            }
        }
        changed
    }

    /// Reconstruct v1/v2 from the edited table after deleting detached
    /// records. The pre-prune tree would reintroduce removed dependencies.
    pub(crate) fn set_pruned_version(&mut self, version: Option<u64>) -> Result<(), Error> {
        let Some(version @ (1 | 2)) = version else {
            return Ok(());
        };
        if self.original_version == Some(2) {
            return Ok(());
        }
        let lock = Shrinkwrap::from_json(self.commit(Some(3))?)?;
        let tree = crate::Arborist::load_from_shrinkwrap(lock, None)?;
        let mut legacy = tree.lockfile_with_version(Some(version))?;
        if let Some(table) = legacy.get_mut("dependencies") {
            self.data["dependencies"] = table.take();
        } else {
            self.data
                .as_object_mut()
                .unwrap()
                .shift_remove("dependencies");
        }
        Ok(())
    }

    /// Prune edits a link-free tree, so v2 legacy paths follow the same
    /// package hierarchy. Leave any unrelated legacy metadata untouched.
    pub(crate) fn omit_registry_urls(&mut self, tree: &crate::Tree) -> bool {
        let mut changed = false;
        for loc in tree.registry_resolutions() {
            let Some(meta) = self.data["packages"].get_mut(loc) else {
                continue;
            };
            let Some(url) = meta
                .as_object_mut()
                .and_then(|m| m.shift_remove("resolved"))
            else {
                continue;
            };
            changed = true;
            if let Some(path) = loc.strip_prefix("node_modules/") {
                let entry = path
                    .split("/node_modules/")
                    .try_fold(&mut self.data, |obj, key| {
                        obj.get_mut("dependencies")?.get_mut(key)
                    });
                if let Some(meta) = entry
                    .and_then(Value::as_object_mut)
                    .filter(|meta| meta.get("resolved") == Some(&url))
                {
                    meta.shift_remove("resolved");
                }
            }
        }
        changed
    }

    pub fn delete(&mut self, location: &str) {
        self.data["packages"]
            .as_object_mut()
            .unwrap()
            .shift_remove(location);
        if let Some(path) = location.strip_prefix("node_modules/") {
            let (parent, name) = path.rsplit_once("/node_modules/").unwrap_or(("", path));
            let mut entry = &mut self.data;
            if !parent.is_empty() {
                for part in parent.split("/node_modules/") {
                    let Some(next) = entry
                        .get_mut("dependencies")
                        .and_then(|deps| deps.get_mut(part))
                    else {
                        return;
                    };
                    entry = next;
                }
            }
            if let Some(deps) = entry.get_mut("dependencies").and_then(Value::as_object_mut) {
                deps.shift_remove(name);
            }
        }
    }

    /// Commit the metadata of a scanned tree in memory. Actual inventories
    /// can contain missing manifests and detached filesystem targets that
    /// are not permitted as input to frozen installation.
    pub fn commit_actual(&self, tree: &crate::Tree) -> Result<Value, Error> {
        let root = self
            .project_root()
            .ok_or_else(|| Error::new("ENOENT", "Missing lockfile directory"))?;
        let project = tree
            .root()
            .ok_or_else(|| Error::new("EINVALIDLOCK", "Missing project root"))?;
        let display = tree.inventory.display_ancestors;
        if self.original_version == Some(2) && !self.hidden {
            let inspected = tree
                .inventory
                .iter()
                .any(|(loc, node)| loc.starts_with("../") || node.sibling_slot().is_some());
            if !display && !inspected {
                // Build the legacy table before removing stale physical
                // targets. The compatibility entry still needs their flags.
                let mut lock = tree.lockfile_with_version(Some(2))?;
                let parents = BTreeMap::new();
                if let Some(packages) = lock["packages"].as_object_mut() {
                    packages.retain(|loc, meta| {
                        meta["extraneous"] != true
                            || tree
                                .inventory
                                .get(loc)
                                .is_none_or(|node| !stale_top(tree, node, &parents))
                    });
                }
                return Ok(lock);
            }
            // The v2 package table includes physical lookup directories.
            // Its legacy section follows only the logical dependency tree.
            let projection = legacy::LockProjection::Inspection;
            let mut lock = tree.project_lockfile(Some(2), false, projection)?;
            if lock["lockfileVersion"] == 2 {
                add_lookup_parents(tree, lock["packages"].as_object_mut().unwrap());
            }
            return Ok(lock);
        }
        let mut editor = Self::reset(root, self.hidden)?;
        editor.original_version = self.original_version;
        if let Some(version) = self.data["version"].as_str() {
            editor.data["version"] = version.into();
        }
        let flags = tree.projection_flags()?;
        let bundled = tree.inspected_bundle_members();
        let linked = root.is_symlink();
        let parents = if display && !linked {
            tree.lookup_parent_flags(|loc| !flags[loc].extraneous)
        } else {
            BTreeMap::new()
        };
        let real = root.canonicalize().map_err(io_error)?;
        let prefix = if linked {
            crate::relpath::relpath(root, &real)
        } else {
            String::new()
        };
        editor.add(project, flags[""])?;
        if linked {
            editor.data["version"] = format!("file:{prefix}").into();
            if let Some(meta) = editor.data["packages"][""].as_object_mut() {
                if project.package_name() == project.name {
                    meta.shift_remove("name");
                }
            }
        }
        let packages = editor.data["packages"].as_object_mut().unwrap();
        for (location, node) in tree.inventory.iter() {
            let state = flags[location];
            if node.inert() && !crate::node::truthy(&node.package["version"]) {
                continue;
            }
            if let Some(error) = node.errors.iter().find(|e| e.code != "ENOENT") {
                return Err(error.clone());
            }
            // Keep nested filesystem dependencies of another package.
            if state.extraneous && stale_top(tree, node, &parents) {
                continue;
            }
            let key = if linked && !location.is_empty() {
                format!("{prefix}/{location}")
            } else {
                location.into()
            };
            if !location.is_empty() {
                let meta = Shrinkwrap::meta_with_tree(node, state, Some(tree))?;
                packages.insert(key.clone(), meta);
            }
            let Some(meta) = packages.get_mut(&key) else {
                continue;
            };
            if node.target.is_some() {
                continue;
            }
            if bundled.contains(location) {
                meta["inBundle"] = true.into();
            }
            if let Some(resolved) = meta["resolved"]
                .as_str()
                .and_then(|s| s.strip_prefix("file:"))
                .map(Path::new)
                .filter(|p| p.is_absolute())
            {
                let relative = crate::relpath::relpath(root, resolved);
                meta["resolved"] = format!("file:{relative}").into();
            }
            if let Some(bin) = meta.get_mut("bin").and_then(Value::as_object_mut) {
                for target in bin.values_mut() {
                    if let Some(path) = target.as_str().and_then(|s| s.strip_prefix("./")) {
                        *target = path.into();
                    }
                }
            }
        }
        // Hidden commits omit the project but retain lookup directories.
        if !linked {
            add_lookup_parents(tree, packages);
            add_display_parents(tree, packages, &parents);
        }
        // Hidden-only commits never run #buildLegacyLockfile, which
        // normally refreshes the header. Keep even an absent version
        // from the cache that loadActual actually accepted.
        let cached = tree.inventory.scanned_packages && tree.supplied_virtual_root;
        if let Some(original) = tree.original.as_ref().filter(|_| self.hidden && cached) {
            let fields = editor.data.as_object_mut().unwrap();
            for (key, value) in ["name", "version"].into_iter().zip(&original.header) {
                if let Some(value) = value {
                    fields.insert(key.into(), value.clone().into());
                } else {
                    fields.shift_remove(key);
                }
            }
        }
        editor.commit(None)
    }

    pub fn commit(&self, version: Option<u64>) -> Result<Value, Error> {
        let mut data = self.data.clone();
        let mut version = version.unwrap_or_else(|| data["lockfileVersion"].as_u64().unwrap());
        if !(1..=4).contains(&version) {
            return Err(Error::new("ELOCKFILEVERSION", "Invalid lockfileVersion"));
        }
        if self.hidden {
            version = 3;
            data["packages"].as_object_mut().unwrap().shift_remove("");
        } else if self.original_version == Some(4)
            || data["packages"].as_object().unwrap().values().any(|meta| {
                [
                    "patched",
                    "packageExtensionsHash",
                    "npmExtensionHash",
                    "packageExtensionsApplied",
                    "npmExtensionApplied",
                ]
                .iter()
                .any(|key| meta.get(*key).is_some())
            })
        {
            version = 4;
        }
        data["lockfileVersion"] = version.into();
        let obj = data.as_object_mut().unwrap();
        if version >= 3 {
            obj.shift_remove("dependencies");
        }
        if version == 1 {
            obj.shift_remove("packages");
        }
        Ok(data)
    }

    /// None uses the detected indentation, an empty string emits compact JSON.
    pub fn render(&self, version: Option<u64>, indent: Option<&str>) -> Result<String, Error> {
        let indent = indent.unwrap_or(if self.indent.is_empty() {
            "  "
        } else {
            &self.indent
        });
        if !indent.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            return Err(Error::new("EINVALIDFORMAT", "Expected spaces or tabs"));
        }
        Shrinkwrap::stringify(
            &self.commit(version)?,
            &indent[..indent.len().min(10)],
            self.newline,
            false,
        )
    }

    pub fn save(&self, version: Option<u64>, indent: Option<&str>) -> Result<(), Error> {
        let parent = self
            .filename
            .parent()
            .ok_or_else(|| Error::new("ENOENT", "Missing lockfile directory"))?;
        if self.hidden && !parent.is_dir() {
            return Ok(());
        }
        if self.filename.is_symlink() || (self.hidden && parent.is_symlink()) {
            return Err(Error::new(
                "EINVALIDLOCK",
                "Refusing to replace symlinked lockfile",
            ));
        }
        let text = self.render(version, indent)?;
        #[cfg(unix)]
        let mut builder = tempfile::Builder::new();
        #[cfg(not(unix))]
        let builder = tempfile::Builder::new();
        #[cfg(unix)]
        if !self.filename.exists() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut tmp = builder.tempfile_in(parent).map_err(io_error)?;
        tmp.write_all(text.as_bytes()).map_err(io_error)?;
        if let Ok(meta) = self.filename.metadata() {
            tmp.as_file()
                .set_permissions(meta.permissions())
                .map_err(io_error)?;
        }
        tmp.persist(&self.filename).map_err(|e| io_error(e.error))?;
        Ok(())
    }
}

// npm/cli 7acc3775 test/shrinkwrap.js "skip inert nodes in commit".
// npm 11.21.3 reads the current manifest when an optional package
// gains or loses its version after the inventory was populated.
#[cfg(test)]
#[test]
fn inert_commit_reads_the_current_package_version() {
    let tmp = tempfile::tempdir().unwrap();
    let editor = LockfileEditor::reset(tmp.path(), false).unwrap();
    let slot = "node_modules/a";
    for initial in [None, Some("1.0.0")] {
        let mut package = json!({"name":"a"});
        if let Some(version) = initial {
            package["version"] = version.into();
        }
        let data = json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","optionalDependencies":{"a":"*"}},
                (slot):package
            }
        });
        let lock = Shrinkwrap::from_json(data).unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in ["", "2.0.0"] {
            let child = &mut tree.inventory.nodes[slot];
            child.failed_optional = true;
            child.package["version"] = version.into();
            let lock = editor.commit_actual(&tree).unwrap();
            let entry = lock["packages"].get(slot);
            assert_eq!(entry.is_some(), !version.is_empty());
            if let Some(meta) = entry {
                assert_eq!(meta["version"], version);
            }
        }
    }
}

// npm/cli 7acc3775 test/shrinkwrap.js "skip inert nodes in commit"
// and "shrinkwrap where root is a link node". The project row can
// disappear, but only failed versionless children are omitted.
#[cfg(test)]
#[test]
fn linked_commit_skips_empty_project_metadata_and_inert_children() {
    let tmp = tempfile::tempdir().unwrap();
    let target = "actual/project/path";
    let link = "node_modules/path";
    let slot = "actual/project/path/node_modules/kid";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"path":"file:actual/project/path"}},
        (link):{"link":true,"resolved":target},
        (target):{"name":"path"},
        (slot):{"name":"kid"},
        "actual/project/path/node_modules/local":{"name":"local"}
    }}))
    .unwrap();
    let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for hidden in [false, true] {
        let mut editor = LockfileEditor::reset(&tmp.path().join(target), hidden).unwrap();
        for version in ["", "2.0.0"] {
            let child = &mut tree.inventory.nodes[slot];
            child.failed_optional = true;
            child.package["version"] = version.into();
            editor.add_link_root(&tree, link).unwrap();
            let packages = &editor.commit(None).unwrap()["packages"];
            assert!(packages.get("").is_none());
            assert!(packages.get("node_modules/local").is_some());
            let kid = packages.get("node_modules/kid");
            assert_eq!(kid.is_some(), !version.is_empty());
        }
    }
}
