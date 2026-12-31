//! Package table reader for lib/shrinkwrap.js.
mod edit;
pub use edit::LockfileEditor;
mod format;
mod hidden;
mod legacy;
use crate::Error;
use serde_json::{Map, Value};
use std::{fs, io::ErrorKind, path::Path};

const MAX_LOCKFILE_VERSION: u64 = 4;

// #assignBundles needs the original header as well as the table shape.
// A migrated dependency tree has already inferred non-root bundles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum BundleInference {
    #[default]
    None,
    Project,
    All,
}

#[derive(Debug, Clone)]
pub struct Shrinkwrap {
    pub version: u64,
    pub(crate) ancient: bool,
    pub(crate) bundle_inference: BundleInference,
    pub(crate) extra: Map<String, Value>,
    pub(crate) header: [Option<String>; 2],
    pub packages: Map<String, Value>,
}

/// One install's input. The original package table already belongs to the
/// virtual tree. Keep only the remaining top-level fields beside it so that
/// comparisons need neither a second disk read nor a second JSON document.
pub struct InstallReference<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) fields: Value,
    pub(crate) original: std::sync::Arc<Shrinkwrap>,
}

impl Shrinkwrap {
    // Match resolve + relpath for ordinary in-project lockfile paths.
    pub(crate) fn link_target_key(raw: &str) -> std::borrow::Cow<'_, str> {
        let path = raw.strip_prefix("./").unwrap_or(raw);
        if path.starts_with('/')
            || path.contains([':', '\\'])
            || path.split('/').any(|part| part == "..")
            || !path.split('/').any(|part| matches!(part, "" | "."))
        {
            return path.into();
        }
        path.split('/')
            .filter(|part| !matches!(*part, "" | "."))
            .collect::<Vec<_>>()
            .join("/")
            .into()
    }

    // A direct file request identifies a local copy or tarball even
    // without a release version. Check the raw edge here, then verify
    // the actual source, workspace membership and integrity at reify.
    fn direct_file_record(
        &self,
        location: &str,
        meta: &Value,
        members: &std::cell::OnceCell<modpkg_map_workspaces::Workspaces>,
    ) -> bool {
        let Some(spec) = meta["resolved"].as_str() else {
            return false;
        };
        let Some(root) = self.packages.get("") else {
            return false;
        };
        if meta["inBundle"] == true || !spec.starts_with("file:") || spec.len() <= 5 {
            return false;
        }
        if self.file_declared_by("", root, location, spec) {
            return true;
        }
        if root.get("workspaces").is_none() || !crate::arborist::local::is_tarball(spec) {
            return false;
        }
        members
            .get_or_init(|| {
                let entries = self.packages.iter().map(|(key, pkg)| (key.as_str(), pkg));
                modpkg_map_workspaces::map_virtual_entries(root, entries, Path::new(""))
                    .unwrap_or_default()
            })
            .values()
            .filter_map(|path| path.to_str())
            .any(|member| {
                self.packages
                    .get(member)
                    .is_some_and(|pkg| self.file_declared_by(member, pkg, location, spec))
            })
    }

    pub(crate) fn file_declared_by(
        &self,
        member: &str,
        package: &Value,
        location: &str,
        spec: &str,
    ) -> bool {
        let name = if let Some(name) = location.strip_prefix("node_modules/") {
            if !member.is_empty()
                && self
                    .packages
                    .contains_key(&format!("{member}/node_modules/{name}"))
            {
                return false;
            }
            name
        } else if let Some(name) = location
            .strip_prefix(member)
            .and_then(|p| p.strip_prefix("/node_modules/"))
        {
            name
        } else {
            return false;
        };
        [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ]
        .iter()
        .filter_map(|section| package[*section][name].as_str())
        .any(|raw| {
            if member.is_empty() {
                raw == spec
            } else {
                crate::arborist::local::archive_request(member, package, raw).as_deref()
                    == Some(spec)
            }
        })
    }

    pub(crate) fn validate_install_format(&self) -> Result<(), Error> {
        self.validate_install_locations(false, |_| false)
    }

    // Only an explicit directory argument for this install may name a
    // sibling. General lock loading and frozen CI keep the default policy.
    pub(crate) fn validate_install_locations(
        &self,
        legacy_peer_deps: bool,
        authorized: impl Fn(&str) -> bool,
    ) -> Result<(), Error> {
        let extension_hash = self
            .packages
            .get("")
            .and_then(|p| p.get("packageExtensionsHash"));
        if extension_hash.is_some_and(|h| {
            !h.as_str().is_some_and(|s| {
                modpkg_ssri::Integrity::parse(s).is_ok_and(|pin| {
                    pin.preferred().algorithm == "sha512" && pin.preferred().to_string() == s
                })
            })
        }) || self.packages.values().any(|meta| {
            meta.get("npmExtensionHash").is_some() || meta.get("npmExtensionApplied").is_some()
        }) || self.version < 4
            && self.packages.values().any(|meta| {
                meta.get("patched").is_some()
                    || meta.get("packageExtensionsHash").is_some()
                    || meta.get("packageExtensionsApplied").is_some()
            })
            || [
                "patches",
                "packageExtensionsHash",
                "npmExtensionHash",
                "packageExtensionsApplied",
                "npmExtensionApplied",
            ]
            .iter()
            .any(|k| self.extra.contains_key(*k))
        {
            return Err(Error::new("ENOTSUP", "Unsupported lockfile metadata"));
        }
        let members = std::cell::OnceCell::new();
        // Validate before rebuilding or pruning. An unused malformed record
        // must not disappear on an ordinary install or package-lock-only edit.
        for (location, meta) in &self.packages {
            if self.version == 1
                && meta["link"] == true
                && meta["resolved"]
                    .as_str()
                    .is_some_and(|target| target.starts_with("node_modules/"))
                && !crate::arborist::archive_links::record(&self.packages, location)
            {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            let sibling =
                location.starts_with("../") && meta["link"] != true && authorized(location);
            if !location.is_empty()
                && !sibling
                && location.split('/').any(|part| {
                    matches!(part, "" | "." | "..")
                        || part.contains(['\\', ':', '\0'])
                        || part.ends_with([' ', '.'])
                })
            {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            let invalid =
                |field: &str| Error::new("EINVALIDLOCK", format!("Invalid {field} at {location}"));
            let fields = meta.as_object().ok_or_else(|| invalid("package record"))?;
            for key in ["name", "version", "resolved", "integrity"] {
                if fields.get(key).is_some_and(|v| !v.is_string()) {
                    return Err(invalid(key));
                }
            }
            for key in [
                "link",
                "inBundle",
                "hasInstallScript",
                "hasShrinkwrap",
                "dev",
                "devOptional",
                "extraneous",
                "optional",
                "peer",
            ] {
                if fields.get(key).is_some_and(|v| !v.is_boolean()) {
                    return Err(invalid(key));
                }
            }
            for key in [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ] {
                if let Some(deps) = fields.get(key) {
                    if !deps.as_object().is_some_and(|m| {
                        // Legacy mode never constructs peer edges. Keep
                        // checking the map shape and all active specs.
                        let ignored = legacy_peer_deps && key == "peerDependencies";
                        m.iter()
                            .all(|(name, value)| !name.is_empty() && (ignored || value.is_string()))
                    }) {
                        return Err(invalid(key));
                    }
                }
            }
            if fields.contains_key("packageExtensionsHash") && !location.is_empty() {
                return Err(invalid("packageExtensionsHash"));
            }
            if let Some(applied) = fields.get("packageExtensionsApplied") {
                if extension_hash.is_none()
                    || !applied["selector"].is_string()
                    || location.is_empty()
                    || meta["link"] == true
                {
                    return Err(invalid("packageExtensionsApplied"));
                }
            }
            if let Some(patch) = fields.get("patched") {
                if !patch["integrity"].is_string() || !patch["path"].is_string() {
                    return Err(invalid("patched"));
                }
            }
            if (location.starts_with("node_modules/") || location.contains("/node_modules/"))
                && meta["link"] != true
                && !(meta.get("version").is_none()
                    && (crate::arborist::archive_links::record(&self.packages, location)
                        || self.direct_file_record(location, meta, &members)))
            {
                let version = meta["version"].as_str().ok_or_else(|| invalid("version"))?;
                if modpkg_node_semver::SemVer::parse_with(
                    version,
                    modpkg_node_semver::Options {
                        loose: true,
                        ..Default::default()
                    },
                )
                .is_err()
                {
                    return Err(invalid("version"));
                }
            }
        }
        Ok(())
    }

    pub fn load(root: &Path) -> Result<Self, Error> {
        Self::from_document(root, Self::read_document(root)?).map(|(lock, _)| lock)
    }

    fn missing_document() -> Error {
        Error::new(
            "ENOLOCK",
            "loadVirtual requires existing package-lock.json file",
        )
    }

    fn read_document(root: &Path) -> Result<Value, Error> {
        let bytes = fs::read(root.join("package-lock.json")).map_err(|err| match err.kind() {
            ErrorKind::NotFound => Self::missing_document(),
            _ => Error::new("EIO", err.to_string()),
        })?;
        Self::decode_document(&bytes)
    }

    fn decode_document(bytes: &[u8]) -> Result<Value, Error> {
        // parse-conflict-json and json-parse-even-better-errors each
        // remove one leading BOM. This applies only to lock documents.
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .map_err(|err| Error::new("EJSONPARSE", err.to_string()))
    }

    pub(crate) fn parse_at(root: &Path, bytes: &[u8]) -> Result<(Self, Value), Error> {
        Self::from_document(root, Self::decode_document(bytes)?)
    }

    fn from_document(root: &Path, mut fields: Value) -> Result<(Self, Value), Error> {
        let mut parsed = Self::take_packages(&mut fields)?;
        parsed.hydrate_legacy_root(root, true)?;
        Ok((parsed, fields))
    }

    fn hydrate_legacy_root(&mut self, root: &Path, links: bool) -> Result<(), Error> {
        if self.version == 1 {
            if let Some(pkg) = fs::read(root.join("package.json"))
                .ok()
                .and_then(|b| Self::decode_document(&b).ok())
            {
                let mut node = crate::Node::new("", pkg)?;
                self.packages.insert(
                    String::new(),
                    Self::meta_from_node(&node, Default::default())?,
                );
                if links {
                    legacy::hydrate_links(root, &mut node, &mut self.packages)?;
                }
            }
        }
        Ok(())
    }

    pub fn from_json(mut data: Value) -> Result<Self, Error> {
        Self::take_packages(&mut data)
    }

    fn take_packages(data: &mut Value) -> Result<Self, Error> {
        let version = match data.get("lockfileVersion") {
            None if data["dependencies"].is_object() => 1,
            Some(v) => v
                .as_u64()
                .ok_or_else(|| Error::new("ELOCKFILEVERSION", "Invalid lockfileVersion"))?,
            _ => return Err(Error::new("EINVALIDLOCK", "Missing lockfileVersion")),
        };
        if !(1..=MAX_LOCKFILE_VERSION).contains(&version) {
            return Err(Error::new(
                "ELOCKFILEVERSION",
                format!("Unsupported lockfileVersion {version}"),
            ));
        }
        let bundle_inference = match version {
            1 if data["packages"].is_object() => BundleInference::All,
            1 => BundleInference::Project,
            _ => BundleInference::None,
        };
        let packages = if version == 1 && data["packages"].is_null() {
            legacy::migrate(data)?
        } else if let Some(Value::Object(map)) = data
            .as_object_mut()
            .and_then(|o| o.shift_remove("packages"))
        {
            map
        } else {
            return Err(Error::new("EINVALIDLOCK", "expected a packages object"));
        };
        // A v2 dependency table can be as large as packages. Avoid cloning
        // it just to remove it from the metadata map immediately afterwards.
        let mut extra = Map::new();
        for (key, value) in data.as_object().unwrap() {
            if !matches!(
                key.as_str(),
                "name" | "version" | "lockfileVersion" | "dependencies" | "requires" | "packages"
            ) {
                extra.insert(key.clone(), value.clone());
            }
        }
        // A header may outlive the corresponding root manifest field.
        // Shrinkwrap.commit preserves it when writing the hidden lockfile.
        for key in ["name", "version"] {
            if let Some(value) = data.get(key).filter(|v| v.is_string()) {
                if packages.get("").is_none_or(|pkg| pkg[key].is_null()) {
                    extra.insert(key.into(), value.clone());
                }
            }
        }
        let header = ["name", "version"].map(|key| data[key].as_str().map(String::from));
        Ok(Self {
            version,
            ancient: version == 1 && data["requires"] != true,
            bundle_inference,
            header,
            packages,
            extra,
        })
    }
}

// From lib/shrinkwrap.js pkgMetaKeys. Dependency flags are calculated from the graph.
const PACKAGE_FIELDS: &[&str] = &[
    "version",
    "dependencies",
    "peerDependencies",
    "peerDependenciesMeta",
    "optionalDependencies",
    "bundleDependencies",
    "acceptDependencies",
    "funding",
    "engines",
    "os",
    "cpu",
    "libc",
    "_integrity",
    "license",
    "hasInstallScript",
    "bin",
    "deprecated",
    "workspaces",
];

// npm calls PackageJson.syncNormalize before Shrinkwrap.metaFromNode.
// Keep this projection independent of archive extraction and validation.
fn bundle_metadata(pkg: &Value) -> Option<Value> {
    let declaration = pkg
        .get("bundleDependencies")
        .unwrap_or(&pkg["bundledDependencies"]);
    let fields = match declaration {
        Value::Array(items) if !items.is_empty() => return Some(declaration.clone()),
        Value::Object(_) => declaration,
        Value::Bool(true) => &pkg["dependencies"],
        _ => return None,
    };
    let names: Vec<_> = crate::node::dependency_entries(fields)
        .map(|(name, _)| Value::String(name.into_owned()))
        .collect();
    (!names.is_empty()).then_some(Value::Array(names))
}

fn meaningful(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::String(text) => !text.is_empty(),
        Value::Number(num) => num.as_f64() != Some(0.0),
    }
}

impl Shrinkwrap {
    fn extension_metadata(node: &crate::Node) -> Result<Map<String, Value>, Error> {
        let pkg = &node.package;
        for key in ["npmExtensionHash", "npmExtensionApplied"] {
            if meaningful(&pkg[key]) {
                return Err(Error::new(
                    "ELOCKFILEVERSION",
                    format!("{key} requires lockfile v4"),
                ));
            }
        }
        let mut meta = Map::new();
        if node.location.is_empty() {
            if let Some(rules) = pkg.get("packageExtensions") {
                meta.insert(
                    "packageExtensionsHash".into(),
                    crate::package_extensions::canonical_hash(rules)?.into(),
                );
            } else if let Some(hash) = pkg.get("packageExtensionsHash") {
                meta.insert("packageExtensionsHash".into(), hash.clone());
            }
        } else if let Some(applied) = pkg.get("packageExtensionsApplied") {
            meta.insert("packageExtensionsApplied".into(), applied.clone());
        }
        Ok(meta)
    }

    pub fn meta_from_node(node: &crate::Node, flags: crate::Flags) -> Result<Value, Error> {
        Self::meta_with_tree(node, flags, None)
    }

    fn meta_with_tree(
        node: &crate::Node,
        flags: crate::Flags,
        tree: Option<&crate::Tree>,
    ) -> Result<Value, Error> {
        if let Some(target) = &node.target {
            return Ok(serde_json::json!({"resolved":target,"link":true}));
        }
        let pkg = &node.package;
        let mut meta = Self::extension_metadata(node)?;
        // The root directory is a fallback for the lock header only.
        // packages[""] reflects the manifest's own package name.
        let virtual_row = tree.is_some_and(|tree| tree.inventory.virtual_inspection);
        let name = &pkg["name"];
        // A linked target may carry the request name rather than
        // the install folder's name. Test both identities before omission.
        let folder = crate::node::location_name(&node.location);
        let renamed = !node.unnamed_local && folder != node.name;
        let alias = name.as_str() != Some(node.name.as_str());
        let inspected = virtual_row || tree.is_some_and(|tree| tree.inventory.scanned_packages);
        if (name.is_string() || inspected || tree.is_none() && node.location.is_empty())
            && crate::node::truthy(name)
            && (node.location.is_empty() || alias || renamed)
        {
            meta.insert("name".to_owned(), name.clone());
        }
        for &key in PACKAGE_FIELDS {
            if key == "bundleDependencies" {
                if let Some(bundled) = bundle_metadata(pkg) {
                    meta.insert(key.into(), bundled);
                }
                continue;
            }
            let value = &pkg[key];
            if key == "license" {
                // npm uses a truthy type, otherwise it retains the full
                // license object. Even empty arrays and objects are truthy.
                let kind = &value["type"];
                if kind.is_array() || kind.is_object() || meaningful(kind) {
                    meta.insert("license".into(), kind.clone());
                    continue;
                }
            }
            if key == "funding" && value.is_string() && meaningful(value) {
                meta.insert("funding".into(), serde_json::json!({"url":value}));
                continue;
            }
            // loadVirtual normalizes the live manifests before insertion.
            // Its lock-only rows go through syncNormalize, which leaves
            // bin declarations intact even for a physical top.
            if key == "bin" && (value.is_string() || node.is_top()) && !virtual_row {
                let bins = modpkg_bin_links::bins(pkg);
                if !bins.is_empty() {
                    meta.insert(
                        "bin".into(),
                        Value::Object(
                            bins.into_iter()
                                .map(|(name, path)| {
                                    (name, path.to_string_lossy().replace('\\', "/").into())
                                })
                                .collect(),
                        ),
                    );
                }
                continue;
            }
            if meaningful(value) {
                meta.insert(key.trim_start_matches('_').into(), value.clone());
            }
        }
        // npm Node.isTop checks the package parent, not the path alone.
        // A partial lock may only have a filesystem ancestor. Standalone
        // metadata has no inventory to distinguish these orphaned slots.
        if crate::node::truthy(&pkg["devDependencies"])
            && tree.map_or_else(
                || !node.is_in_store() && node.in_node_modules().is_none(),
                |tree| {
                    (tree.inventory.scanned_packages
                        || tree.inventory.virtual_inspection
                        || !node.is_in_store())
                        && tree.is_top_for_peers(node)
                },
            )
        {
            meta.insert("devDependencies".into(), pkg["devDependencies"].clone());
        }
        // With a tree, package_table_with_flags derives inBundle from
        // the live graph after all records have been projected. Even
        // without a tree, a filesystem top has no bundling parent.
        for key in ["integrity", "inBundle", "resolved", "patched"] {
            if key == "inBundle" && (tree.is_some() || node.in_node_modules().is_none()) {
                continue;
            }
            if meaningful(&pkg[key]) {
                meta.insert(key.into(), pkg[key].clone());
            }
        }
        if node.has_install_script() {
            meta.insert("hasInstallScript".into(), true.into());
        }
        if flags.extraneous {
            meta.insert("extraneous".into(), true.into());
        } else {
            for (field, flag) in [
                ("peer", flags.peer),
                ("dev", flags.dev),
                ("optional", flags.optional),
                (
                    "devOptional",
                    flags.dev_optional && !flags.dev && !flags.optional,
                ),
            ] {
                if flag {
                    meta.insert(field.into(), true.into());
                }
            }
        }
        // PackageJson.syncNormalize expands bundleDependencies first, then
        // removes exact optional names from the production declaration.
        dedupe_optional_metadata(&mut meta, &pkg["optionalDependencies"]);
        meta.sort_keys();
        // Move npm's priority fields to the front without allocating a
        // second map or rebuilding the owned key strings for each node.
        let mut front = 0;
        for key in ["name", "version", "resolved", "integrity"] {
            if let Some((name, value)) = meta.shift_remove_entry(key) {
                meta.shift_insert(front, name, value);
                front += 1;
            }
        }
        Ok(Value::Object(meta))
    }
}

fn dedupe_optional_metadata(meta: &mut Map<String, Value>, optional: &Value) {
    if !optional.is_object() && !optional.is_array() {
        return;
    }
    let empty = match meta.get_mut("dependencies") {
        Some(Value::Object(deps)) => {
            deps.retain(|name, _| crate::node::dependency_metadata(optional, name).is_none());
            deps.is_empty()
        }
        Some(Value::Array(deps)) => {
            // JavaScript delete leaves a hole, serialized as null. Removing
            // the item would renumber every later dependency.
            let mut retained = false;
            for (index, value) in deps.iter_mut().enumerate() {
                if crate::node::dependency_metadata(optional, &index.to_string()).is_some() {
                    *value = Value::Null;
                } else {
                    retained = true;
                }
            }
            !retained
        }
        _ => false,
    };
    if empty {
        meta.shift_remove("dependencies");
    }
}

enum PackageTable {
    Public,
    Hidden,
}

impl crate::Tree {
    /// Produce a new v3 package table. Does not rewrite an existing lockfile.
    pub fn lockfile_v3(&self) -> Result<Value, Error> {
        if self.inventory.iter().any(|(location, n)| {
            n.package.get("patched").is_some()
                || n.package.get("packageExtensionsApplied").is_some()
                || (location.is_empty()
                    && (n.package.get("packageExtensions").is_some()
                        || n.package.get("packageExtensionsHash").is_some()))
        }) {
            return Err(Error::new(
                "ELOCKFILEVERSION",
                "Patched dependency or manifest extension requires lockfile v4",
            ));
        }
        self.package_table()
    }

    fn projects_loaded_flags(&self) -> bool {
        self.inventory.virtual_inspection
            || self.inventory.scanned_packages && self.supplied_virtual_root
    }

    // loadVirtual copies recorded flags unless checkRootEdges marks
    // them suspect. Install projections still walk the active graph.
    fn projection_flags(&self) -> Result<indexmap::IndexMap<&str, crate::Flags>, Error> {
        if self.projects_loaded_flags() {
            self.virtual_flags()
        } else {
            Ok(self.calc_dep_flags(crate::Flags::default()))
        }
    }

    fn package_table(&self) -> Result<Value, Error> {
        let flags = self.projection_flags()?;
        self.package_table_with_flags(PackageTable::Public, flags.len(), |loc| Some(flags[loc]))
    }

    // build-ideal-tree.js queues the targets of direct local links inside
    // the project even when they are absent from the workspace list.
    fn direct_local_owner(&self, location: &str) -> bool {
        if location == ".." || location.starts_with("../") {
            return false;
        }
        let mut links = self.inventory.query("realpath", Some(location));
        links.any(|link| {
            link.target.is_some() && link.edges_in.iter().any(|(src, _)| src.is_empty())
        })
    }

    // npm/cli 7acc3775 build-ideal-tree.js visits the project and then
    // workspaces in path order. Only requests from the same owner compete
    // by dependency name. A later alias reuses the existing target.
    fn first_directory_owner<'a>(&self, link: &'a crate::Node) -> Option<&'a str> {
        link.edges_in
            .iter()
            .map(|(from, _)| from.as_str())
            .filter(|from| {
                from.is_empty()
                    || self.inventory.get(from).is_some_and(|owner| {
                        owner.is_top()
                            && (self.is_workspace(owner) || self.direct_local_owner(from))
                    })
            })
            .min_by(|a, b| crate::printable::compare_english(a, b))
    }

    fn canonical_link_first(&self, alias: &crate::Node, target: &str) -> bool {
        let location = format!("node_modules/{}", alias.package_name());
        let Some(canonical) = self
            .inventory
            .get(&location)
            .filter(|link| link.target.as_deref() == Some(target))
        else {
            return false;
        };
        let Some(owner) = self.first_directory_owner(canonical) else {
            return false;
        };
        let Some(other) = self.first_directory_owner(alias) else {
            return owner.is_empty();
        };
        crate::printable::compare_english(owner, other)
            .then_with(|| crate::printable::compare_english(&canonical.name, &alias.name))
            .is_lt()
    }

    fn package_table_with_flags(
        &self,
        table: PackageTable,
        capacity: usize,
        include: impl Fn(&str) -> Option<crate::Flags>,
    ) -> Result<Value, Error> {
        let root = self
            .root()
            .ok_or_else(|| Error::new("EINVALIDLOCK", "Missing root"))?;
        let mut lock = Map::new();
        let retained = self
            .unsaved_header
            .as_ref()
            .filter(|_| matches!(table, PackageTable::Hidden));
        if let Some(header) = retained {
            for (key, value) in ["name", "version"].into_iter().zip(header) {
                if let Some(value) = value {
                    lock.insert(key.into(), value.clone().into());
                }
            }
        } else {
            let inspected = self.inventory.virtual_inspection || self.inventory.scanned_packages;
            for key in ["name", "version"] {
                // Root identity in inspected locks uses JavaScript truthiness
                // even when a legacy field is an empty array or object.
                let value = &root.package[key];
                let present = if inspected {
                    crate::node::truthy(value)
                } else {
                    meaningful(value)
                };
                if present {
                    lock.insert(key.into(), value.clone());
                }
            }
            if !lock.contains_key("name") && !root.name.is_empty() {
                lock.insert("name".into(), root.name.clone().into());
            }
            // #buildLegacyLockfile only assigns a truthy root version.
            // Removing it leaves the loaded header intact, even when
            // the previous packages[""] record also had a version.
            if let Some(version) = self.original.as_ref().and_then(|sw| sw.header[1].as_ref()) {
                lock.entry("version")
                    .or_insert_with(|| version.clone().into());
            }
        }
        lock.insert("lockfileVersion".into(), 3.into());
        lock.insert("requires".into(), true.into());
        let mut packages = Map::with_capacity(capacity);
        let live = self.inventory.scanned_packages || self.inventory.uses_virtual_metadata();
        // Even a stale dummy parent omitted from the table distinguishes
        // its nested filesystem children from direct stale project targets.
        let parents = if self.inventory.display_ancestors {
            self.lookup_parent_flags(|loc| include(loc).is_some_and(|flags| !flags.extraneous))
        } else {
            Default::default()
        };
        let mut aliased_targets = Vec::new();
        // The hidden table omits the root record, but the root still
        // participates in Node.getBundler.
        let mut has_bundles = root.package.get("bundleDependencies").is_some()
            || root.package.get("bundledDependencies").is_some();
        for (loc, node) in self.inventory.iter() {
            let Some(flags) = include(loc) else {
                continue;
            };
            // Shrinkwrap.commit omits a failed, versionless placeholder.
            // Its inert but resolved optional owners still carry valid
            // public pins. The hidden lock describes installed nodes only.
            let hidden = matches!(table, PackageTable::Hidden);
            if node.inert() && (hidden || node.version().is_empty()) {
                continue;
            }
            if let Some(err) = node.errors.first() {
                return Err(err.clone());
            }
            // Inspection can leave a removed workspace or file: target
            // in the inventory. Only drop direct extraneous fsChildren;
            // nested ones can still be needed by a later npm ci.
            if live && flags.extraneous && edit::stale_top(self, node, &parents) {
                continue;
            }
            if let Some(target) = node
                .target
                .as_deref()
                .filter(|_| node.name != node.package_name())
            {
                // A fresh link carries its alias into the target metadata.
                // Replayed links use the target's own directory name instead.
                let replayed = self
                    .original
                    .as_ref()
                    .and_then(|lock| lock.packages.get(loc))
                    .filter(|entry| entry["link"] == true)
                    .and_then(|entry| entry["resolved"].as_str())
                    .is_some_and(|raw| Shrinkwrap::link_target_key(raw) == target);
                if !replayed && !self.canonical_link_first(node, target) {
                    aliased_targets.push((target, node.package_name()));
                }
            }
            // A hidden lock keeps the project header but never packages[""].
            // Check the same root metadata errors without cloning all of the
            // project's declarations or sorting and then discarding its row.
            if loc.is_empty() && hidden {
                if node.target.is_none() {
                    Shrinkwrap::extension_metadata(node)?;
                }
                continue;
            }
            let mut meta = Shrinkwrap::meta_with_tree(node, flags, Some(self))?;
            // Legacy tarball pins on embedded nodes describe the original
            // packages. Modern locks use only the enclosing archive's pin.
            if self.original.as_ref().is_some_and(|lock| lock.version == 1)
                && self.is_archive_member(node)
            {
                let fields = meta.as_object_mut().unwrap();
                fields.shift_remove("resolved");
                fields.shift_remove("integrity");
            }
            has_bundles |= meta.get("bundleDependencies").is_some();
            packages.insert(loc.into(), meta);
        }
        if has_bundles {
            // Inspections use Node.getBundler. Installation still needs
            // the complete validated archive closure for future replays.
            let members = if live {
                self.inspected_bundle_members()
            } else {
                self.bundle_members(false)
            };
            for loc in members {
                if let Some(meta) = packages.get_mut(loc).filter(|m| m["link"] != true) {
                    meta["inBundle"] = true.into();
                }
            }
        }
        // A link installed under an alias needs the original package name
        // even when the target folder itself already has that name.
        for (target, name) in aliased_targets {
            // A frozen link inherits its target's inferred directory name.
            // A workspace already has a canonical target before aliases
            // resolve. Keep the name chosen by meta_from_node in both cases.
            if self
                .inventory
                .get(target)
                .is_some_and(|node| node.unnamed_local || self.is_workspace(node))
            {
                continue;
            }
            if let Some(entry) = packages.get_mut(target) {
                entry["name"] = name.into();
            }
        }
        if let Some(sw) = &self.original {
            for (key, value) in &sw.extra {
                if retained.is_some() && matches!(key.as_str(), "name" | "version") {
                    continue;
                }
                if !lock.contains_key(key) {
                    lock.insert(key.clone(), value.clone());
                }
            }
            for (loc, meta) in &mut packages {
                let Some(old) = sw.packages.get(loc) else {
                    continue;
                };
                if !loc.is_empty()
                    && (old["version"] != meta["version"]
                        || old["resolved"] != meta["resolved"]
                        || old["integrity"] != meta["integrity"])
                {
                    continue;
                }
                let Some(fields) = old.as_object() else {
                    continue;
                };
                for (key, value) in fields {
                    if !PACKAGE_FIELDS.contains(&key.as_str())
                        && !matches!(
                            key.as_str(),
                            "name"
                                | "patched"
                                | "packageExtensionsHash"
                                | "packageExtensionsApplied"
                                | "integrity"
                                | "resolved"
                                | "devDependencies"
                                | "link"
                                | "dev"
                                | "optional"
                                | "devOptional"
                                | "peer"
                                | "extraneous"
                                | "inBundle"
                                | "scripts"
                                | "overrides"
                                | "from"
                        )
                    {
                        meta[key] = value.clone();
                    }
                }
            }
        }
        if packages
            .get("")
            .and_then(Value::as_object)
            .is_some_and(|root| root.is_empty())
        {
            packages.shift_remove("");
        }
        // npm retains detached, explicitly extraneous records in both public
        // and hidden locks as metadata only. Never put them in
        // the inventory or use their paths for extraction.
        if let Some(original) = &self.original {
            for (path, meta) in &original.packages {
                if meta["extraneous"] == true
                    && path.starts_with("node_modules/")
                    && path
                        .match_indices("/node_modules/")
                        .any(|(i, _)| !original.packages.contains_key(&path[..i]))
                    && self.inventory.get(path).is_none()
                {
                    packages.insert(path.clone(), meta.clone());
                }
            }
        }
        // Mirror Shrinkwrap.commit for display-only lookup directories
        // without inserting synthetic nodes into the actual inventory.
        edit::add_display_parents(self, &mut packages, &parents);
        packages.sort_keys();
        lock.insert("packages".into(), Value::Object(packages));
        Ok(Value::Object(lock))
    }
}

#[cfg(test)]
mod projection {
    use super::*;

    // npm/cli 7acc3775 load-virtual.js #checkRootEdges and
    // Shrinkwrap.commit. npm 11.21.3 retains recorded flags in both
    // tables until a root declaration changes.
    #[test]
    fn virtual_projection_recalculates_flags_only_for_suspect_requests() {
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let arb = crate::Arborist::new(tmp.path());
        let root = json!({"name":"root","dependencies":{"a":"1","b":"1","c":"1"}});
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"requires":true,"packages":{
                "":root,
                "node_modules/a":{"version":"1.0.0","dev":true},
                "node_modules/b":{"version":"1.0.0","optional":true,"peer":true},
                "node_modules/c":{"version":"1.0.0","devOptional":true},
                "node_modules/extra":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        for changed in [false, true] {
            let mut live = root.clone();
            if changed {
                live["dependencies"] = json!({"a":"1","b":"1"});
            }
            let tree = arb.load_inspection_tree(lock.clone(), Some(live)).unwrap();
            let v1 = tree.lockfile_with_version(Some(1)).unwrap();
            let v2 = tree.lockfile_with_version(Some(2)).unwrap();
            let v3 = tree.lockfile_v3().unwrap();
            let hidden = tree.hidden_lockfile().unwrap();
            assert_eq!(v1["dependencies"], v2["dependencies"]);
            for (name, key, expected) in [
                ("a", "dev", !changed),
                ("b", "optional", !changed),
                ("b", "peer", !changed),
                ("c", "devOptional", !changed),
                ("c", "extraneous", changed),
                ("extra", "extraneous", changed),
            ] {
                let slot = format!("node_modules/{name}");
                let row = &v1["dependencies"][name];
                assert_eq!(row.get(key).is_some(), expected, "{name} / {key}");
                for table in [&v2, &v3, &hidden] {
                    assert_eq!(&table["packages"][&slot], row);
                }
            }
            let install = tree.lockfile_for_install(Some(3), false).unwrap();
            assert!(install["packages"]["node_modules/a"].get("dev").is_none());
            assert_eq!(install["packages"]["node_modules/extra"]["extraneous"], true);
        }
    }

    // npm/cli 7acc3775 test/shrinkwrap.js "link target metadata with
    // same pkg name as link target", including scoped physical folders.
    #[test]
    fn link_target_names_compare_the_physical_folder_too() {
        use serde_json::json;

        for (path, name, include) in [
            ("realPkg", "link3", true),
            ("node_modules/link3", "link3", false),
            ("packages/@s/lib", "@s/lib", false),
            ("packages/@s/lib", "lib", true),
            ("packages/plain", "@s/plain", true),
        ] {
            let pkg = json!({"name":name,"version":"1.2.3"});
            let mut target = crate::Node::new(path, pkg).unwrap();
            target.name = name.into();
            let row = Shrinkwrap::meta_from_node(&target, Default::default()).unwrap();
            let expected = include.then_some(name);
            assert_eq!(row.get("name").and_then(Value::as_str), expected);
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js metaFromNode and lib/node.js
    // isTop, exercised via loadVirtual + commit with a partial package table.
    #[test]
    fn dev_metadata_requires_a_top_in_the_current_inventory() {
        use serde_json::json;

        let slot = "node_modules/outer/node_modules/inner";
        for attached in [false, true] {
            let mut packages = json!({"":{"name":"root"}});
            if attached {
                packages["node_modules/outer"] = json!({"version":"1.0.0"});
            }
            packages[slot] = json!({"version":"1.0.0","devDependencies":{"tool":"1"}});
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let tree = crate::Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            for lock in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
                let entry = &lock["packages"][slot];
                assert_eq!(entry["version"], "1.0.0");
                assert_eq!(entry.get("devDependencies").is_some(), !attached);
            }
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-virtual.js #loadNode does
    // not set isInStore. A later dummy parent affects metaFromNode
    // without removing the dev edges read before attachment.
    #[test]
    fn virtual_store_dev_metadata_depends_on_parent_presence() {
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let parent = "node_modules/.store/lib@1";
        let owner = "node_modules/.store/lib@1/node_modules/lib";
        for attached in [false, true] {
            let mut packages = json!({
                "":{"name":"root","dependencies":{"lib":"1"}},
                "node_modules/lib":{"link":true,"resolved":owner},
                (owner):{"version":"1.0.0","devDependencies":{"tool":"1"}}
            });
            if attached {
                packages[parent] = json!({});
            }
            let data = json!({"lockfileVersion":3,"requires":true,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = crate::Arborist::new(tmp.path())
                .load_inspection_tree(lock, None)
                .unwrap();
            assert!(tree.inventory.get(owner).unwrap().edges_out["tool"].dev());
            for table in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
                let row = &table["packages"][owner];
                assert_eq!(row.get("devDependencies").is_some(), !attached);
            }
        }
    }

    // npm/cli 7acc3775 Shrinkwrap.metaFromNode reads Node.inBundle,
    // not package.inBundle. npm 11.21.3 loadVirtual + commit recalculates
    // membership even when the original package row says the opposite.
    #[test]
    fn bundle_markers_follow_the_live_graph_in_both_tables() {
        use serde_json::json;

        let slot = "node_modules/a";
        for declared in [false, true] {
            for recorded in [false, true] {
                let mut packages = json!({
                    "":{"name":"root","dependencies":{"a":"1"}},
                    (slot):{"version":"1.0.0","inBundle":recorded}
                });
                if declared {
                    packages[""]["bundleDependencies"] = json!(["a"]);
                }
                let data = json!({"lockfileVersion":3,"packages":packages});
                let lock = Shrinkwrap::from_json(data).unwrap();
                let tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
                for lock in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
                    let entry = &lock["packages"][slot];
                    assert_eq!(entry["version"], "1.0.0");
                    assert_eq!(entry.get("inBundle"), declared.then_some(&Value::Bool(true)));
                }
                assert_eq!(tree.inventory.get(slot).unwrap().package["inBundle"], recorded);
            }
        }
    }

    // npm/cli 7acc3775 lib/arborist/load-virtual.js #loadNode and
    // Shrinkwrap.metaFromNode. npm 11.21.3 loadVirtual + commit keeps
    // the original bin shape when no on-disk manifest replaced it.
    #[test]
    fn virtual_bin_projection_distinguishes_loaded_manifests() {
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let arb = crate::Arborist::new(tmp.path());
        for (bin, normalized) in [
            (json!("./cli"), json!({"root":"cli"})),
            (json!(["./cli"]), json!({"cli":"cli"})),
            (json!({"run":"./cli"}), json!({"run":"cli"})),
        ] {
            for live in [false, true] {
                let root = json!({"name":"root","dependencies":{"a":"1"},"bin":bin});
                let data = json!({
                    "lockfileVersion":3,"requires":true,"packages":{
                        "":root,
                        "node_modules/a":{"version":"1.0.0","bin":bin}
                    }
                });
                let lock = Shrinkwrap::from_json(data).unwrap();
                let manifest = live.then_some(root);
                let tree = arb.load_inspection_tree(lock, manifest).unwrap();
                let output = tree.lockfile_v3().unwrap();
                let expected = if live { &normalized } else { &bin };
                assert_eq!(&output["packages"][""]["bin"], expected);
                assert_eq!(output["packages"]["node_modules/a"]["bin"], bin);
                let hidden = tree.hidden_lockfile().unwrap();
                assert_eq!(hidden["packages"]["node_modules/a"]["bin"], bin);
            }
        }
    }

    // npm/cli 7acc3775 Shrinkwrap.metaFromNode and #buildLegacyLockfile
    // consult Node.packageName, not the folder fallback. npm 11.21.3
    // loadVirtual + commit preserves a truthy non-string name verbatim.
    #[test]
    fn inspected_lock_names_preserve_uncoerced_values() {
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let arb = crate::Arborist::new(tmp.path());
        for name in [json!(1), json!(true), json!([]), json!({}), json!(["a"])] {
            let data = json!({
                "lockfileVersion":3,"requires":true,"packages":{
                    "":{"name":name,"version":"1.0.0","dependencies":{"a":"1"}},
                    "node_modules/a":{"name":name,"version":"1.0.0"}
                }
            });
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = arb.load_inspection_tree(lock, None).unwrap();
            let output = tree.lockfile_v3().unwrap();
            assert_eq!(output["name"], name);
            assert_eq!(output["packages"][""]["name"], name);
            assert_eq!(output["packages"]["node_modules/a"]["name"], name);
            assert_eq!(tree.inventory.get("node_modules/a").unwrap().name, "a");
        }
    }

    // npm 11.21.3 Shrinkwrap.metaFromNode and optionalDedupe retain
    // array indices and empty dev groups only on top-level packages.
    #[test]
    fn numeric_optional_metadata_preserves_other_indices_and_top_dev_groups() {
        use serde_json::json;

        for (prod, optional, expected) in [
            (json!(["1", "2"]), json!(["3"]), Some(json!([null, "2"]))),
            (
                json!(["1", "2"]),
                json!({"1":"3"}),
                Some(json!(["1", null])),
            ),
            (json!(["1"]), json!(["3"]), None),
            (
                json!({"0":"1","1":"2","00":"4"}),
                json!(["3"]),
                Some(json!({"1":"2","00":"4"})),
            ),
        ] {
            for (slot, dev) in [
                ("", json!([])),
                ("", json!(["1"])),
                ("node_modules/dep", json!(["1"])),
            ] {
                let pkg = json!({
                    "dependencies":prod,"optionalDependencies":optional,"devDependencies":dev
                });
                let node = crate::Node::new(slot, pkg).unwrap();
                let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
                assert_eq!(meta.get("dependencies"), expected.as_ref());
                assert_eq!(meta["optionalDependencies"], optional);
                assert_eq!(meta.get("devDependencies"), slot.is_empty().then_some(&dev));
            }
        }
    }

    // npm/cli 7acc3775 lib/node.js PackageJson.syncNormalize followed by
    // lib/shrinkwrap.js metaFromNode, including the boolean bundle shorthand.
    #[test]
    fn optional_names_shadow_exact_production_keys_after_bundle_expansion() {
        use serde_json::json;

        for (deps, expected, bundled) in [
            (json!({"tool":"1"}), Value::Null, json!(["tool"])),
            (
                json!({"Tool":"3","tool":"1","a":"*"}),
                json!({"Tool":"3","a":"*"}),
                json!(["Tool", "tool", "a"]),
            ),
        ] {
            let pkg = json!({
                "name":"inner","version":"1.0.0","dependencies":deps,
                "optionalDependencies":{"tool":"2"},"devDependencies":{"tool":"3"},
                "bundleDependencies":true
            });
            for slot in ["", "node_modules/inner"] {
                let node = crate::Node::new(slot, pkg.clone()).unwrap();
                let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
                assert_eq!(meta["dependencies"], expected);
                assert_eq!(meta.get("dependencies").is_none(), expected.is_null());
                assert_eq!(meta["optionalDependencies"]["tool"], "2");
                assert_eq!(meta["bundleDependencies"], bundled);
                assert_eq!(meta.get("devDependencies").is_some(), slot.is_empty());
                assert_eq!(node.package["dependencies"], deps);
            }
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js metaFromNode after normalization.
    #[test]
    fn bundle_metadata_uses_canonical_nonempty_arrays() {
        use serde_json::json;

        for field in ["bundleDependencies", "bundledDependencies"] {
            for (declaration, expected) in [
                (json!(true), json!(["a", "b"])),
                (json!({"a":false,"b":null}), json!(["a", "b"])),
                (json!(["b"]), json!(["b"])),
                (json!([]), Value::Null),
                (json!({}), Value::Null),
                (json!(false), Value::Null),
            ] {
                let package = json!({"dependencies":{"a":"1","b":"1"},(field):declaration});
                let node = crate::Node::new("", package).unwrap();
                let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
                assert_eq!(meta.get("bundleDependencies").is_none(), expected.is_null());
                assert_eq!(meta["bundleDependencies"], expected);
                assert!(meta.get("bundledDependencies").is_none());
            }
        }
    }

    // npm/cli 7acc3775 lib/shrinkwrap.js receives Object.keys order from
    // package normalization for true and object declarations, not arrays.
    #[test]
    fn numeric_bundle_keys_follow_dependency_order_but_arrays_keep_input_order() {
        use serde_json::json;

        let deps = json!({"b":"1","9":"1","01":"1","1":"1","a":"1"});
        let keys = json!(["1", "9", "b", "01", "a"]);
        let list = json!(["b", "9", "01", "1", "a"]);
        for (declaration, expected) in [
            (json!(true), &keys),
            (deps.clone(), &keys),
            (list.clone(), &list),
        ] {
            let pkg = json!({"dependencies":deps,"bundleDependencies":declaration});
            let node = crate::Node::new("", pkg).unwrap();
            let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
            assert_eq!(&meta["bundleDependencies"], expected);
        }
    }

    // npm/cli 7acc3775 shrinkwrap.js metaFieldFromPkg.
    #[test]
    fn license_projection_preserves_objects_without_a_truthy_type() {
        use serde_json::json;

        for kind in [json!("MIT"), json!(""), json!(false), json!({})] {
            let license = json!({"type":kind,"url":"https://example.org/license"});
            let node = crate::Node::new("node_modules/pkg", json!({"license":license})).unwrap();
            let meta = Shrinkwrap::meta_from_node(&node, Default::default()).unwrap();
            let expected = if kind == "MIT" || kind.is_object() {
                kind
            } else {
                license
            };
            assert_eq!(meta["license"], expected);
        }
    }

    // npm/cli 7acc3775 shrinkwrap.js metaFromNode uses the target's own
    // name and realpath for an existing workspace, even on a fresh install.
    #[test]
    fn fresh_aliases_preserve_workspace_names_and_name_ordinary_targets() {
        use serde_json::json;

        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"proj","workspaces":["ws/*"],"dependencies":{"app":"*"}},
                "ws/app":{"version":"1.0.0","dependencies":{
                    "alias-core":"file:../core",
                    "alias-more":"file:../tools",
                    "alias-kit":"file:../../kit"
                }},
                "ws/core":{"version":"1.0.0"},
                "ws/tools":{"name":"more","version":"1.0.0"},
                "kit":{"name":"kit","version":"1.0.0"},
                "node_modules/app":{"link":true,"resolved":"ws/app"},
                "node_modules/core":{"link":true,"resolved":"ws/core"},
                "node_modules/more":{"link":true,"resolved":"ws/tools"},
                "node_modules/alias-core":{"link":true,"resolved":"ws/core"},
                "node_modules/alias-more":{"link":true,"resolved":"ws/tools"},
                "node_modules/alias-kit":{"link":true,"resolved":"kit"}
            }
        }))
        .unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        // Project the same resolved graph without replaying existing links.
        tree.original = None;
        for data in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
            let packages = &data["packages"];
            assert_eq!(packages["ws/core"], json!({"version":"1.0.0"}));
            assert_eq!(packages["ws/tools"]["name"], "more");
            assert_eq!(packages["kit"]["name"], "kit");
        }
    }

    // npm/cli 7acc3775 calc-dep-flags.js and shrinkwrap.js metaFromNode.
    // Both aliases are peer-only links. Both targets are also requested
    // directly, so neither target is peer-only, regardless of creation order.
    #[test]
    fn shared_peer_alias_uses_the_first_root_request_for_target_naming() {
        use serde_json::json;

        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"proj","version":"1.0.0",
                    "dependencies":{"host":"file:host","peer":"file:peer"},
                    "peerDependencies":{"bb":"file:peer","ww":"file:host"}},
                "host":{"name":"host","version":"1.0.0"},
                "peer":{"name":"peer","version":"1.0.0"},
                "node_modules/ww":{"link":true,"resolved":"host"},
                "node_modules/host":{"link":true,"resolved":"host"},
                "node_modules/peer":{"link":true,"resolved":"peer"},
                "node_modules/bb":{"link":true,"resolved":"peer"}
            }
        }))
        .unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.original = None;
        let flags = tree.calc_dep_flags(Default::default());
        for (alias, target) in [("node_modules/ww", "host"), ("node_modules/bb", "peer")] {
            assert!(flags[alias].peer);
            assert!(!flags[target].peer);
        }
        for data in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
            let packages = &data["packages"];
            assert_eq!(packages["host"], json!({"version":"1.0.0"}));
            assert_eq!(packages["peer"], json!({"name":"peer","version":"1.0.0"}));
        }
    }

    // npm/cli 7acc3775 build-ideal-tree.js queues the root before workspace
    // owners. The member's earlier-sorting peer alias cannot rename the
    // existing target, nor can its canonical request undo a root alias.
    #[test]
    fn workspace_aliases_preserve_the_first_root_directory_name() {
        use serde_json::json;

        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"proj","workspaces":["ws/*"],
                    "dependencies":{"app":"*","peer":"file:peer","uu":"file:bar"}},
                "ws/app":{"version":"1.0.0",
                    "peerDependencies":{"bb":"file:../../peer"},
                    "dependencies":{"bar":"file:../../bar"}},
                "peer":{"name":"peer","version":"1.0.0"},
                "bar":{"name":"bar","version":"1.0.0"},
                "node_modules/app":{"link":true,"resolved":"ws/app"},
                "node_modules/bb":{"link":true,"resolved":"peer"},
                "node_modules/peer":{"link":true,"resolved":"peer"},
                "node_modules/bar":{"link":true,"resolved":"bar"},
                "node_modules/uu":{"link":true,"resolved":"bar"}
            }
        }))
        .unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.original = None;
        let flags = tree.calc_dep_flags(Default::default());
        assert!(flags["node_modules/bb"].peer);
        assert!(!flags["peer"].peer);
        for data in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
            let packages = &data["packages"];
            assert_eq!(packages["peer"], json!({"version":"1.0.0"}));
            assert_eq!(packages["bar"], json!({"name":"bar","version":"1.0.0"}));
        }
    }

    #[test]
    fn fresh_workspace_aliases_follow_owner_path_before_dependency_name() {
        use serde_json::json;

        // ws/a (lib) precedes ws/z (app), despite the project declaration
        // order and the opposite sort order of the two peer aliases.
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"proj","workspaces":["ws/*"],"dependencies":{"app":"*","lib":"*"}},
                "ws/z":{"name":"app","version":"1.0.0",
                    "dependencies":{"foo":"file:../../foo","kit":"file:../../kit"},
                    "peerDependencies":{"aabar":"file:../../bar","zz":"file:../../kit"}},
                "ws/a":{"name":"lib","version":"1.0.0",
                    "dependencies":{"bar":"file:../../bar"},
                    "peerDependencies":{"zzfoo":"file:../../foo"}},
                "foo":{"name":"foo","version":"1.0.0"},
                "bar":{"name":"bar","version":"1.0.0"},
                "kit":{"name":"kit","version":"1.0.0"},
                "node_modules/app":{"link":true,"resolved":"ws/z"},
                "node_modules/lib":{"link":true,"resolved":"ws/a"},
                "node_modules/aabar":{"link":true,"resolved":"bar"},
                "node_modules/bar":{"link":true,"resolved":"bar"},
                "node_modules/foo":{"link":true,"resolved":"foo"},
                "node_modules/zzfoo":{"link":true,"resolved":"foo"},
                "node_modules/zz":{"link":true,"resolved":"kit"},
                "node_modules/kit":{"link":true,"resolved":"kit"}
            }
        }))
        .unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.original = None;
        for data in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
            let packages = &data["packages"];
            assert_eq!(packages["foo"], json!({"name":"foo","version":"1.0.0"}));
            assert_eq!(packages["bar"], json!({"version":"1.0.0"}));
            assert_eq!(packages["kit"], json!({"version":"1.0.0"}));
        }
    }

    #[test]
    fn direct_local_owner_orders_aliases_by_request_name() {
        use serde_json::json;

        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"proj","dependencies":{"owner":"file:owner"}},
                "node_modules/owner":{"link":true,"resolved":"owner"},
                "owner":{"version":"1.0.0","dependencies":{
                    "zz":"file:../kit","kit":"file:../kit",
                    "core":"file:../core","aa":"file:../core"
                }},
                "node_modules/zz":{"link":true,"resolved":"kit"},
                "node_modules/kit":{"link":true,"resolved":"kit"},
                "node_modules/core":{"link":true,"resolved":"core"},
                "node_modules/aa":{"link":true,"resolved":"core"},
                "kit":{"name":"kit","version":"1.0.0"},
                "core":{"name":"core","version":"1.0.0"}
            }
        }))
        .unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.original = None;
        for data in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
            let packages = &data["packages"];
            assert_eq!(packages["kit"], json!({"version":"1.0.0"}));
            assert_eq!(packages["core"], json!({"name":"core","version":"1.0.0"}));
        }
    }

    #[test]
    fn hidden_projection_keeps_header_and_rejects_invalid_root_metadata() {
        let lock = Shrinkwrap::from_json(serde_json::json!({
            "lockfileVersion":3,
            "packages":{"":{"name":"project","version":"1.2.3","dependencies":{"a":"1"}}}
        }))
        .unwrap();
        let mut tree = crate::Arborist::load_from_shrinkwrap(lock, None).unwrap();
        assert_eq!(
            tree.hidden_lockfile().unwrap(),
            serde_json::json!({
                "name":"project","version":"1.2.3","lockfileVersion":3,
                "requires":true,"packages":{}
            })
        );
        assert_eq!(
            tree.lockfile_v3().unwrap()["packages"][""]["dependencies"]["a"],
            "1"
        );
        for key in ["npmExtensionHash", "npmExtensionApplied"] {
            let mut root = tree.inventory.delete("").unwrap();
            root.package[key] = "invalid".into();
            tree.inventory.add(root);
            let error = tree.hidden_lockfile().unwrap_err();
            assert_eq!(error.code, "ELOCKFILEVERSION");
            assert!(error.message.contains(key));
            let mut root = tree.inventory.delete("").unwrap();
            root.package.as_object_mut().unwrap().remove(key);
            tree.inventory.add(root);
        }
        let mut root = tree.inventory.delete("").unwrap();
        root.errors.push(Error::new("EINVAL", "bad root"));
        tree.inventory.add(root);
        assert_eq!(tree.hidden_lockfile().unwrap_err().code, "EINVAL");
    }

    #[test]
    fn priority_fields_precede_the_alphabetical_suffix_in_every_combination() {
        let leading = ["name", "version", "resolved", "integrity"];
        let values = ["alias", "1.2.3", "https://registry.example/a.tgz", "pin"];
        for mask in 0..16 {
            let mut package = serde_json::json!({
                "license":"MIT",
                "engines":{"node":">=20"},
                "dependencies":{"b":"1"}
            });
            let mut expected = Vec::new();
            for (i, field) in leading.into_iter().enumerate() {
                if mask & (1 << i) != 0 {
                    package[field] = values[i].into();
                    expected.push(field);
                }
            }
            expected.extend(["dependencies", "engines", "license"]);
            let node = crate::Node::new("node_modules/a", package).unwrap();
            let meta = Shrinkwrap::meta_from_node(&node, crate::Flags::default()).unwrap();
            let keys: Vec<_> = meta
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, expected, "mask {mask}");
        }
    }
}

#[cfg(test)]
mod file_records {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_unversioned_file_must_match_the_direct_declaration() {
        let mut lock = Shrinkwrap {
            version: 3,
            ancient: false,
            bundle_inference: Default::default(),
            extra: Map::new(),
            header: [None, None],
            packages: Map::from_iter([
                ("".into(), json!({"devDependencies":{"alias":"file:local"}})),
                (
                    "node_modules/alias".into(),
                    json!({"resolved":"file:local"}),
                ),
            ]),
        };
        lock.validate_install_format().unwrap();
        for invalid in [
            json!({"resolved":"file:local","version":""}),
            json!({"resolved":"file:local","version":null}),
            json!({"resolved":"file:local","inBundle":true}),
            json!({"resolved":"file:other"}),
            json!({"resolved":"https://registry.npmjs.org/alias/-/alias-1.0.0.tgz"}),
        ] {
            lock.packages.insert("node_modules/alias".into(), invalid);
            assert!(lock.validate_install_format().is_err());
        }
    }
}
