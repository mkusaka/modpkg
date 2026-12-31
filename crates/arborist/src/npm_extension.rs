//! npm/cli workspaces/arborist/lib/npm-extension.js. Discovery and hashing
//! never evaluate the file. Only load_trusted runs project-owned JavaScript.
use crate::Error;
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Component, Path, PathBuf},
};

mod worker;

pub const EXTENSION_POINT: &str = "transformManifest";
const FIELDS: [&str; 4] = [
    "dependencies",
    "optionalDependencies",
    "peerDependencies",
    "peerDependenciesMeta",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub format: &'static str,
    pub hash: String,
}

pub fn hash_file(format: &str, bytes: &[u8]) -> Result<String, Error> {
    let mut source = format!("npm-extension:v1:{format}\n").into_bytes();
    source.extend_from_slice(bytes);
    modpkg_ssri::from_data(&source, "sha512")
        .map(|s| s.to_string())
        .map_err(|e| Error::new("ENPMEXTENSIONPATH", e.to_string()))
}

fn path_error(message: impl Into<String>) -> Error {
    Error::new("ENPMEXTENSIONPATH", message)
}

fn inspect(root: &Path, requested: &Path) -> Result<Option<Source>, Error> {
    let joined;
    let path = if requested.is_absolute() {
        requested
    } else {
        joined = root.join(requested);
        &joined
    };
    let invalid = |reason: &str| {
        path_error(format!(
            "extension-file \"{}\" {reason}",
            requested.display()
        ))
    };
    let outside = || invalid("must resolve inside the project root");
    let relative = path.strip_prefix(root).map_err(|_| outside())?;
    if relative.components().any(|c| c == Component::ParentDir) {
        return Err(outside());
    }
    let format = match path.extension().and_then(|v| v.to_str()) {
        Some("mjs") => "mjs",
        Some("cjs") => "cjs",
        _ => return Err(invalid("must use a .mjs or .cjs extension")),
    };
    let mut resolved = root.to_owned();
    for part in relative.components() {
        match part {
            Component::Normal(name) => resolved.push(name),
            Component::CurDir => continue,
            _ => return Err(outside()),
        }
        match fs::symlink_metadata(&resolved) {
            Ok(meta) if meta.is_symlink() => {
                return Err(path_error("expected a regular file for .npm-extension"))
            }
            Ok(meta) if resolved == path && meta.is_dir() => {
                return Err(Error::new(
                    "EISDIR",
                    "expected a regular file for .npm-extension",
                ))
            }
            Ok(meta) if resolved == path && !meta.is_file() => {
                return Err(path_error("expected a regular file for .npm-extension"))
            }
            Ok(_) => (),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(path_error(err.to_string())),
        }
    }
    let bytes = fs::read(&resolved).map_err(|e| path_error(e.to_string()))?;
    Ok(Some(Source {
        path: resolved,
        format,
        hash: hash_file(format, &bytes)?,
    }))
}

pub fn discover(root: &Path, configured: Option<&Path>) -> Result<Option<Source>, Error> {
    let root = fs::canonicalize(root).map_err(|e| path_error(e.to_string()))?;
    if let Some(file) = configured.filter(|f| !f.as_os_str().is_empty()) {
        let source = inspect(&root, file)?.ok_or_else(|| {
            path_error(format!(
                "extension-file \"{}\" was not found",
                file.display()
            ))
        })?;
        return Ok(Some(source));
    }
    let mjs = inspect(&root, &root.join(".npm-extension.mjs"))?;
    let cjs = inspect(&root, &root.join(".npm-extension.cjs"))?;
    if mjs.is_some() && cjs.is_some() {
        return Err(Error::new(
            "ENPMEXTENSIONDUP",
            "found both .npm-extension.mjs and .npm-extension.cjs; keep only one",
        ));
    }
    Ok(mjs.or(cjs))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub pkg: Value,
    pub applied: Value,
}

fn package_id(pkg: &Value) -> String {
    let name = pkg["name"].as_str().unwrap_or("undefined");
    let version = pkg["version"].as_str().unwrap_or("undefined");
    format!("{name}@{version}")
}

fn validate(pkg: &Value, returned: Value) -> Result<Option<Applied>, Error> {
    let map = returned.as_object().ok_or_else(|| {
        Error::new(
            "ENPMEXTENSIONRETURN",
            format!(
                ".npm-extension transformManifest must return a manifest object for {}",
                package_id(pkg)
            ),
        )
    })?;
    for (key, value) in crate::node::declaration_entries(map) {
        if !FIELDS.contains(&key.as_str()) && pkg.get(key) != Some(value) {
            return Err(Error::new(
                "ENPMEXTENSIONFIELD",
                format!(
                    ".npm-extension transformManifest changed unsupported field {key:?} on {}; \
                     only {} may change",
                    package_id(pkg),
                    FIELDS.join(", ")
                ),
            ));
        }
    }
    let mut next = pkg.clone();
    let mut applied = json!({"extensionPoint":EXTENSION_POINT});
    let mut changed = false;
    for field in FIELDS {
        let Some(value) = map.get(field) else {
            continue;
        };
        let invalid = |suffix: &str| {
            Error::new(
                "ENPMEXTENSIONVALUE",
                format!(
                    ".npm-extension transformManifest set {suffix} to an invalid value on {}",
                    package_id(pkg)
                ),
            )
        };
        let entries = value.as_object().ok_or_else(|| invalid(field))?;
        for (name, entry) in crate::node::declaration_entries(entries) {
            let valid = if field == "peerDependenciesMeta" {
                entry.is_object()
            } else {
                entry.is_string()
            };
            if !valid {
                return Err(invalid(&format!("{field}.{name}")));
            }
        }
        let old = pkg[field].as_object();
        let names = entries
            .keys()
            .chain(old.into_iter().flat_map(|m| m.keys()))
            .filter(|name| entries.get(*name) != old.and_then(|m| m.get(*name)))
            .collect::<BTreeSet<_>>();
        if !names.is_empty() {
            let mut names: Vec<_> = names.into_iter().collect();
            names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            applied[field] = json!(names);
            changed = true;
        }
        next[field] = value.clone();
    }
    Ok(changed.then_some(Applied { pkg: next, applied }))
}

#[derive(Hash, PartialEq, Eq)]
enum Identity {
    Integrity(String),
    Source(String, String, String),
}

#[derive(Default)]
pub struct NpmExtension {
    root: PathBuf,
    file: Option<Source>,
    worker: Option<worker::Worker>,
    cache: HashMap<Identity, Option<Applied>>,
}
impl NpmExtension {
    pub fn new(root: &Path, configured: Option<&Path>) -> Result<Self, Error> {
        let root = fs::canonicalize(root).map_err(|e| path_error(e.to_string()))?;
        let file = discover(&root, configured)?;
        Ok(Self {
            root,
            file,
            ..Default::default()
        })
    }
    pub(crate) fn check_root(&self, path: &Path) -> Result<(), Error> {
        if self.file.is_some() && self.root != path {
            return Err(path_error("extension belongs to a different project"));
        }
        Ok(())
    }
    pub fn source(&self) -> Option<&Source> {
        self.file.as_ref()
    }
    /// Call only for an explicitly trusted root, extension and absolute Node
    /// executable. This runs JavaScript with the user's filesystem permissions,
    /// including imported modules. A recorded lock hash is not authorization.
    pub fn load_trusted(&mut self, node: &Path) -> Result<(), Error> {
        self.worker = None;
        self.cache.clear();
        let Some(source) = &self.file else {
            return Ok(());
        };
        if !node.is_absolute() || inspect(&self.root, &source.path)?.as_ref() != Some(source) {
            return Err(path_error(
                "expected an absolute Node executable and unchanged extension file",
            ));
        }
        self.worker = Some(worker::Worker::start(node, &self.root, source)?);
        Ok(())
    }
    pub fn apply(&mut self, pkg: &Value, memoize: bool) -> Result<Option<Applied>, Error> {
        let Some(name) = pkg["name"].as_str().filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let Some(worker) = self.worker.as_mut() else {
            return if self.file.is_none() {
                Ok(None)
            } else {
                Err(Error::new("ENPMEXTENSIONLOAD", "extension is not loaded"))
            };
        };
        let key = if let Some(sri) = pkg["_integrity"].as_str().filter(|s| !s.is_empty()) {
            Identity::Integrity(sri.into())
        } else {
            Identity::Source(
                pkg["_resolved"].as_str().unwrap_or("").into(),
                name.into(),
                pkg["version"].as_str().unwrap_or("").into(),
            )
        };
        if let Some(previous) = self.cache.get(&key) {
            return Ok(previous.clone());
        }
        let result = validate(pkg, worker.transform(pkg)?)?;
        if memoize {
            self.cache.insert(key, result.clone());
        }
        Ok(result)
    }
}

#[derive(Debug)]
pub(crate) struct Run {
    hash: String,
    changes: HashMap<String, (Value, Applied)>,
}

impl Run {
    pub(crate) fn effective<'a>(
        &'a self,
        location: &str,
        actual: &'a Value,
    ) -> Result<&'a Value, Error> {
        let Some((before, change)) = self.changes.get(location) else {
            return Ok(actual);
        };
        // Never let a transform obscure unexpected declarations in the archive.
        for field in FIELDS {
            if !crate::diff::same_declarations(&before[field], &actual[field]) {
                return Err(Error::new("EINVALIDPACKAGEDATA", location));
            }
        }
        Ok(&change.pkg)
    }

    pub(crate) fn annotate(&self, lock: &mut Value, public: bool) {
        // reify.js resets the hidden cache to the default format.
        // Shrinkwrap.commit upgrades only the public graph for extensions.
        lock["lockfileVersion"] = Value::from(if public { 4 } else { 3 });
        let packages = &mut lock["packages"];
        if public {
            packages[""]["npmExtensionHash"] = self.hash.clone().into();
        }
        for (location, (_, change)) in &self.changes {
            if let Some(meta) = packages.get_mut(location) {
                meta["npmExtensionApplied"] = change.applied.clone();
            }
        }
    }
}

impl crate::Arborist {
    /// Registry install with an explicitly initialized project extension.
    /// The caller owns public lock publication. Neither discovery nor lock
    /// metadata authorizes loading JavaScript. Consume the installer to keep
    /// transformed declarations local to this transaction.
    pub fn reify_with_extension(
        mut self,
        root: Value,
        extension: &mut NpmExtension,
        options: crate::ReifyOptions,
        mut fetch: impl FnMut(&crate::Edge) -> Result<Value, Error>,
        extract: impl FnMut(&crate::Node, &Path) -> Result<(), Error>,
    ) -> Result<(crate::Tree, Value), Error> {
        let mut changed = HashMap::new();
        if extension.source().is_some()
            && self
                .path
                .canonicalize()
                .map_err(|e| path_error(e.to_string()))?
                != extension.root
        {
            return Err(path_error("extension belongs to a different project"));
        }
        // Memoization is per resolution. Do not carry manifests across
        // installations when the caller reuses a loaded worker.
        extension.cache.clear();
        let hash = extension.source().map(|s| s.hash.clone());
        let mut request = |edge: &crate::Edge| {
            let original = fetch(edge)?;
            let Some(change) = extension.apply(&original, true)? else {
                return Ok(original);
            };
            let result = change.pkg.clone();
            let key = (
                original["name"].as_str().unwrap_or_default().to_owned(),
                original["version"].as_str().unwrap_or_default().to_owned(),
            );
            changed
                .entry(key)
                .or_insert_with(Vec::new)
                .push((original, change));
            Ok(result)
        };
        let prior = self.extension_seed(&root, hash.as_deref(), &mut request)?;
        let tree = self.build_ideal_tree_at(root, prior.as_ref(), &[], request)?;
        let mut lock = self.lockfile_for_install(&tree, None, false)?;
        if let Some(source) = extension.source() {
            let mut run = Run {
                hash: source.hash.clone(),
                changes: HashMap::new(),
            };
            for (location, node) in tree.inventory.iter() {
                if node.is_top() || node.target.is_some() || node.package["inBundle"] == true {
                    continue;
                }
                let key = (
                    node.package_name().to_owned(),
                    node.version.clone().unwrap_or_default(),
                );
                if let Some(entry) = changed.get(&key).and_then(|entries| {
                    entries.iter().find(|(original, _)| {
                        original["resolved"] == node.package["resolved"]
                            && original["integrity"] == node.package["integrity"]
                    })
                }) {
                    run.changes.insert(location.to_owned(), entry.clone());
                }
            }
            run.annotate(&mut lock, true);
            self.extension_run = Some(Box::new(run));
        }
        let mut tree = self.reify_tree(tree, options, extract)?;
        if let Some(run) = self.extension_run {
            for (loc, (_, change)) in run.changes {
                if let Some(node) = tree.inventory.nodes.get_mut(&loc) {
                    node.package["npmExtensionApplied"] = change.applied;
                }
            }
        }
        Ok((tree, lock))
    }
}

impl crate::Arborist {
    /// Lock entries contain effective declarations. Reconstruct the input
    /// from pinned metadata before applying a trusted transform again.
    fn extension_seed(
        &self,
        root: &Value,
        hash: Option<&str>,
        request: &mut impl FnMut(&crate::Edge) -> Result<Value, Error>,
    ) -> Result<Option<crate::Tree>, Error> {
        let mut lock = match crate::Shrinkwrap::load(&self.path) {
            Ok(lock) => lock,
            Err(error) if error.code == "ENOLOCK" => return Ok(None),
            Err(error) => return Err(error),
        };
        let prior = lock
            .packages
            .get_mut("")
            .and_then(Value::as_object_mut)
            .and_then(|fields| fields.shift_remove("npmExtensionHash"));
        if let Some(value) = &prior {
            let valid = value.as_str().is_some_and(|s| {
                modpkg_ssri::Integrity::parse(s).is_ok_and(|parsed| {
                    parsed.preferred().algorithm == "sha512" && parsed.preferred().to_string() == s
                })
            });
            if lock.version != 4 || !valid {
                return Err(Error::new("EINVALIDLOCK", "Invalid npmExtensionHash"));
            }
        }
        let mut transformed = Vec::new();
        for (location, meta) in &mut lock.packages {
            let Some(applied) = meta
                .as_object_mut()
                .and_then(|fields| fields.shift_remove("npmExtensionApplied"))
            else {
                continue;
            };
            if prior.is_none()
                || location.is_empty()
                || applied["extensionPoint"] != EXTENSION_POINT
                || meta["link"] == true
                || meta["inBundle"] == true
            {
                return Err(Error::new("EINVALIDLOCK", location));
            }
            transformed.push(location.clone());
        }
        lock.validate_install_format()?;
        let different = prior.as_ref().and_then(Value::as_str) != hash;
        if different && hash.is_some() {
            // A different function can also affect previously untouched nodes.
            return Ok(None);
        }
        let rules =
            crate::package_extensions::PackageExtensions::new(root.get("packageExtensions"))?;
        for location in transformed {
            let meta = lock.packages.get_mut(&location).unwrap();
            let node = crate::Node::new(&location, meta.clone())?;
            let name = node.package_name().to_owned();
            let version = node
                .version
                .ok_or_else(|| Error::new("EINVALIDLOCK", &location))?;
            let candidate = request(&crate::Edge {
                from: String::new(),
                to: None,
                name: name.clone(),
                raw_spec: version.clone(),
                spec: version.clone(),
                override_key: None,
                kind: crate::EdgeType::Prod,
            })?;
            if candidate["name"] != name
                || candidate["version"] != version
                || !meta["integrity"].is_string()
                || candidate["integrity"] != meta["integrity"]
                || candidate["resolved"] != meta["resolved"]
            {
                return Err(Error::new("EINTEGRITY", location));
            }
            let effective = rules.candidate(candidate)?;
            for field in FIELDS.into_iter().chain(["packageExtensionsApplied"]) {
                let fields = meta.as_object_mut().unwrap();
                if let Some(value) = effective.get(field) {
                    fields.insert(field.into(), value.clone());
                } else {
                    fields.shift_remove(field);
                }
            }
        }
        Self::load_from_shrinkwrap(lock, Some(root.clone())).map(Some)
    }
}
