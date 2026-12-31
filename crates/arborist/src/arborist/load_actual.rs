//! Filesystem traversal for lib/arborist/load-actual.js.
mod external;
use crate::consistent_resolve::consistent_resolve;
use crate::package_extensions::PackageExtensions;
use crate::{shrinkwrap::InstallReference, Arborist, Error, Inventory, Node, Tree};
use external::LinkPolicy;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

fn io_error(err: io::Error) -> Error {
    let code = match err.kind() {
        io::ErrorKind::NotFound => "ENOENT",
        io::ErrorKind::PermissionDenied => "EACCES",
        io::ErrorKind::NotADirectory => "ENOTDIR",
        #[cfg(target_os = "linux")]
        _ if err.raw_os_error() == Some(40) => "ELOOP",
        #[cfg(target_os = "macos")]
        _ if err.raw_os_error() == Some(62) => "ELOOP",
        _ => "EIO",
    };
    Error::new(code, err.to_string())
}

// json-parse-even-better-errors exposes a zero-based JavaScript string
// offset. Convert serde's byte column before releasing the input buffer.
fn json_error(data: &[u8], error: serde_json::Error) -> Error {
    let mut result = Error::new("EJSONPARSE", error.to_string());
    let position = if result.message.starts_with("expected value") {
        // Unexpected bare tokens have no V8 position, so npm defaults to 0.
        0
    } else if error.is_eof() {
        let length = String::from_utf8_lossy(data).encode_utf16().count();
        if result.message.starts_with("EOF while parsing a value") {
            length.saturating_sub(1)
        } else {
            length
        }
    } else {
        let line_start: usize = data
            .split_inclusive(|b| *b == b'\n')
            .take(error.line().saturating_sub(1))
            .map(<[u8]>::len)
            .sum();
        let offset = line_start.saturating_add(error.column().saturating_sub(1));
        String::from_utf8_lossy(&data[..offset.min(data.len())])
            .encode_utf16()
            .count()
    };
    result.json_position = Some(position);
    result
}

// Only storage is reused. Every node opens and parses its own manifest.
#[derive(Default)]
struct ManifestScratch {
    path: PathBuf,
    data: Vec<u8>,
    legacy_peer_deps: bool,
    inspect: bool,
}

#[cfg(test)]
fn load_fs_node(location: &str, dir: &Path, target: Option<&str>) -> Result<Node, Error> {
    load_with_scratch(location, dir, target, &mut ManifestScratch::default())
}

fn load_with_scratch(
    location: &str,
    dir: &Path,
    target: Option<&str>,
    scratch: &mut ManifestScratch,
) -> Result<Node, Error> {
    use crate::node::ManifestName;
    use std::io::Read;

    let legacy = scratch.legacy_peer_deps;
    let ManifestScratch { path, data, .. } = scratch;
    path.clear();
    path.push(dir);
    path.push("package.json");
    data.clear();
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(Error::new("EINVALIDLOCATION", path.display().to_string()));
    }
    let manifest = fs::File::open(path)
        .and_then(|mut file| file.read_to_end(data))
        .map_err(io_error)
        .and_then(|_| {
            let input = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
            serde_json::from_slice::<Value>(input).map_err(|e| json_error(input, e))
        });
    // One unusually large or malformed manifest must not set the retained
    // capacity for the rest of the traversal.
    if data.capacity() > 64 * 1024 {
        *data = Vec::new();
    }
    match manifest.and_then(|mut pkg| {
        if scratch.inspect {
            pkg = crate::node::inspected_package(pkg, true)?;
            crate::node::inspect_id(&mut pkg, true)?;
        }
        // An install slot can supply a missing dependency name. Preserve
        // the absence of a project name separately from an explicit "".
        let name = ManifestName::read(&pkg);
        let unnamed = target.is_some() && pkg["name"].as_str().is_none_or(str::is_empty);
        let target = target.map(str::to_owned);
        // #loadFSNode skips dev edges for every physical store entry,
        // including a linked directory outside a conventional store slot.
        // Preserve its manifest without granting it store-slot semantics
        // for sibling traversal or writes.
        // The project itself can live in a store. npm exempts the
        // loaded root, but still checks its members' physical paths.
        let skip_dev = target.is_none()
            && !location.is_empty()
            && pkg.get("devDependencies").is_some()
            && crate::node::package_parent(location).is_none()
            && dir
                .ancestors()
                .skip(1)
                .any(|parent| parent.ends_with("node_modules/.store"));
        let dev = skip_dev.then(|| pkg["devDependencies"].take());
        let mut node = Node::with_target_mode(location, pkg, target, legacy)?;
        if scratch.inspect {
            node.inspect_deps(false)?;
        }
        if let Some(dev) = dev {
            node.package["devDependencies"] = dev;
        }
        node.manifest_name = name;
        if location.is_empty() && name == ManifestName::Absent {
            node.package.as_object_mut().unwrap().shift_remove("name");
        }
        node.unnamed_local = unnamed;
        Ok(node)
    }) {
        Ok(mut node) => {
            super::rebuild::expand_bin_directory(dir, &mut node.package)?;
            Ok(node)
        }
        Err(error) => {
            let target = target.map(str::to_owned);
            let mut node = Node::with_target_mode(location, json!({}), target, legacy)?;
            if location.is_empty() {
                node.package.as_object_mut().unwrap().shift_remove("name");
            }
            node.manifest_name = ManifestName::Absent;
            node.errors.push(error);
            Ok(node)
        }
    }
}

// Compare the complete stream, including EOF. A hit needs no second
// lock-sized buffer. On a miss only the verified prefix can be copied
// from the reference. Finish the read on the same open file.
fn changed_lock(mut input: impl io::Read, expected: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let mut buffer = [0; 32 * 1024];
    let mut matched = 0;
    loop {
        let read = match input.read(&mut buffer) {
            Ok(0) => return Ok((matched != expected.len()).then(|| expected[..matched].to_vec())),
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if !expected[matched..].starts_with(&buffer[..read]) {
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(expected.len().max(matched + read))?;
            bytes.extend_from_slice(&expected[..matched]);
            bytes.extend_from_slice(&buffer[..read]);
            input.read_to_end(&mut bytes)?;
            return Ok(Some(bytes));
        }
        matched += read;
    }
}

// Shrinkwrap.add in npm/cli decorates an existing filesystem node with
// matching registry metadata. It never adds missing dependencies from disk.
fn decorate_actual(
    root: &Path,
    tree: &mut Tree,
    force_actual: bool,
    reference: Option<&InstallReference<'_>>,
) {
    // A fresh install has no installed dependencies to decorate.
    if tree.inventory.iter().len() <= 1 {
        return;
    }
    let path = root.join("package-lock.json");
    let Ok(metadata) = path.symlink_metadata() else {
        return;
    };
    if !metadata.is_file() {
        return;
    }
    // File times and lengths alone cannot detect edits between phases.
    // V1 hydration also depends on the live manifest and link destinations.
    let bytes = if let Some(source) =
        reference.filter(|s| s.original.version != 1 && s.bytes.len() as u64 == metadata.len())
    {
        match fs::File::open(&path).and_then(|file| changed_lock(file, source.bytes)) {
            Ok(None) => return decorate_packages(root, tree, force_actual, &source.original),
            Ok(Some(bytes)) => bytes,
            Err(_) => return,
        }
    } else {
        let Ok(bytes) = fs::read(&path) else {
            return;
        };
        bytes
    };
    if let Ok((lock, _)) = crate::Shrinkwrap::parse_at(root, &bytes) {
        decorate_packages(root, tree, force_actual, &lock);
    }
}

fn decorate_packages(root: &Path, tree: &mut Tree, force_actual: bool, lock: &crate::Shrinkwrap) {
    // Omitted packages can dominate a production lock. Shrinkwrap.add only
    // decorates existing nodes, so probe from the smaller side of the join.
    let display = tree.inventory.inspection_base.is_some();
    let nodes = &mut tree.inventory.nodes;
    if nodes.len() < lock.packages.len() {
        for (location, node) in nodes {
            if let Some(meta) = lock.packages.get(location) {
                decorate_node(root, node, force_actual, display, meta, lock);
            }
        }
    } else {
        for (location, meta) in &lock.packages {
            if let Some(node) = nodes.get_mut(location) {
                decorate_node(root, node, force_actual, display, meta, lock);
            }
        }
    }
}

fn decorate_node(
    root: &Path,
    node: &mut Node,
    force_actual: bool,
    display: bool,
    meta: &Value,
    lock: &crate::Shrinkwrap,
) {
    if node.is_top() || node.target.is_some() || !node.errors.is_empty() || meta["link"] == true {
        return;
    }
    if display {
        // Shrinkwrap.add joins by location, including aliases. A missing
        // version on either side is not a conflict for display purposes.
        let locked = &meta["version"];
        let live = &node.package["version"];
        if crate::node::truthy(locked) && crate::node::truthy(live) && locked != live {
            return;
        }
    } else {
        // Require positive identity before copying provenance for mutation.
        let expected = meta
            .get("name")
            .map_or(Some(node.name.as_str()), Value::as_str);
        if expected.is_none()
            || node.package["name"].as_str() != expected
            || node
                .version
                .as_deref()
                .is_none_or(|v| v.is_empty() || meta["version"].as_str() != Some(v))
        {
            return;
        }
    }
    let mut resolved = meta["resolved"].as_str().map(str::to_owned);
    if let Some(path) = resolved.as_deref().and_then(|s| s.strip_prefix("file:")) {
        // Shrinkwrap.add uses path.resolve directly, unlike loadVirtual's
        // npm-package-arg normalization of file:///./ requests.
        let joined = root.join(path);
        let absolute = if display {
            modpkg_npm_package_arg::node_resolve(&joined).unwrap_or(joined)
        } else {
            joined
        };
        #[cfg(windows)]
        let absolute = if display {
            super::local::drive_path(&absolute)
        } else {
            absolute.as_path()
        };
        resolved = Some(format!("file:{}", absolute.display()));
    }
    let integrity = meta["integrity"].as_str();
    let installed = node.package["resolved"]
        .as_str()
        .or_else(|| node.legacy_resolved());
    let digest = node.package["integrity"]
        .as_str()
        .or_else(|| node.package["_integrity"].as_str());
    let same_url = installed
        .zip(resolved.as_deref())
        .is_none_or(|(a, b)| a == b);
    if !same_url || digest.zip(integrity).is_some_and(|(a, b)| a != b) {
        return;
    }
    if let Some(url) = resolved {
        let url = if force_actual && !display && url.starts_with("file:") {
            consistent_resolve(meta.get("resolved"), root, None, false).unwrap_or(url)
        } else {
            url
        };
        if force_actual && !display {
            node.remember_manifest_pins();
        }
        // Keep only the incoming declarations needed for named Git ref
        // comparisons. A public lock is not a hidden cache snapshot.
        if crate::dep_valid::git_resolution(&url) {
            node.remember_git_requests(lock);
        }
        node.package["resolved"] = url.into();
    }
    // Display trees keep provenance separate from the live manifest.
    if let Some(value) = integrity.filter(|_| !force_actual || display) {
        node.package["integrity"] = value.into();
    }
}

// On Linux realpath probes every ancestor of every installed package.
// Ask the kernel to check the whole path in one walk. This does not
// authorize a target or cache an earlier lookup. Links, non-directory
// entries and any unsupported or failed lookup still go through realpath.
fn resolve_directory(path: &Path) -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{openat2, Mode, OFlags, ResolveFlags, CWD};
        // Path::components normalizes /./ and repeated separators. Inspect
        // the original bytes before reusing an exact native spelling.
        if path.is_absolute()
            && path
                .as_os_str()
                .as_encoded_bytes()
                .split(|&byte| byte == b'/')
                .skip(1)
                .all(|part| !part.is_empty() && part != b"." && part != b"..")
            && openat2(
                CWD,
                path,
                OFlags::PATH | OFlags::DIRECTORY,
                Mode::empty(),
                ResolveFlags::NO_SYMLINKS,
            )
            .is_ok()
        {
            return Ok(path.to_owned());
        }
    }
    path.canonicalize()
}

fn children(root: &Path, dir: &Path, files: bool) -> Result<Vec<PathBuf>, Error> {
    let path = match resolve_directory(dir) {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(err) => return Err(io_error(err)),
    };
    if !path.starts_with(root) {
        return Err(Error::new("EINVALIDLOCATION", dir.display().to_string()));
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(dir).map_err(io_error)? {
        let entry = item.map_err(io_error)?;
        let kind = entry.file_type().map_err(io_error)?;
        if kind.is_dir() || kind.is_symlink() || files && kind.is_file() {
            let child = entry.path();
            if child
                .file_name()
                .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
            {
                entries.push(child);
            }
        }
    }
    entries.sort();
    Ok(entries)
}

fn relative(root: &Path, path: &Path) -> Result<String, Error> {
    path.strip_prefix(root)
        .ok()
        .and_then(|relative| relative.to_str())
        .map(|s| s.replace(std::path::MAIN_SEPARATOR, "/"))
        .ok_or_else(|| Error::new("EINVALIDLOCATION", path.display().to_string()))
}

impl Node {
    /// Linked installations keep the package and its dependency links as
    /// siblings. Inspect the root-relative location so a project checked
    /// out under a store path still has its own dev dependencies.
    pub(crate) fn store_slot(&self) -> Option<&str> {
        const STORE: &str = "node_modules/.store/";
        let (prefix, rest) = self.location.split_once(STORE)?;
        if !prefix.is_empty() && !prefix.ends_with('/') {
            return None;
        }
        let (key, _) = rest.split_once("/node_modules/")?;
        let slot = &self.location[..prefix.len() + STORE.len() + key.len()];
        let key = if key.starts_with('@') {
            let (scope, key) = key.split_once('/')?;
            if scope.len() == 1 {
                return None;
            }
            key
        } else {
            key
        };
        (!key.is_empty() && !key.contains('/') && !key.starts_with('.')).then_some(slot)
    }

    // loadActual can resolve a dependency beside a physical store
    // package below the project or a workspace. Older pnpm slots use
    // registry/name/version. They are not npm linked-strategy payloads.
    pub(crate) fn sibling_slot(&self) -> Option<&str> {
        self.store_slot().or_else(|| {
            self.in_node_modules().filter(|slot| {
                slot.starts_with("node_modules/.pnpm/") || slot.contains("/node_modules/.pnpm/")
            })
        })
    }

    pub fn is_in_store(&self) -> bool {
        self.store_slot().is_some()
    }
}

fn module_children(root: &Path, dir: &Path, mode: ActualRead) -> Result<Vec<PathBuf>, Error> {
    // readdirScoped lists plain files as package candidates and attempts
    // to expand every @ entry. Only inspection adopts both behaviors.
    let display = matches!(mode, ActualRead::List | ActualRead::Query);
    let files = display || matches!(mode, ActualRead::Diff);
    let mut packages = children(root, dir, files)?;
    let scoped = |path: &Path| {
        path.file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with('@'))
    };
    let Some(first) = packages.iter().position(|entry| scoped(entry)) else {
        return Ok(packages);
    };
    // Keep the sorted prefix and expand scopes in place, in the same
    // lexical order as an ordinary package at that position.
    for entry in packages.split_off(first) {
        if scoped(&entry) && (display || !entry.is_file()) {
            packages.extend(children(root, &entry, files)?);
        } else {
            packages.push(entry);
        }
    }
    Ok(packages)
}

// A nested dependency starts at its package parent. Further ancestors
// of a workspace or physical store can lack package.json. Ordinary
// root node_modules trees are already enumerated by the main scan.
pub(super) fn display_parent(location: &str) -> Option<&str> {
    if let Some(rest) = location.strip_prefix("node_modules/") {
        if !rest.starts_with(".store/") && !rest.starts_with(".pnpm/") {
            // A link can lead inside a package, e.g. host/packages/lib.
            // Only skip the ancestor walk for an unbroken chain of
            // package slots already visited by the normal recursive scan.
            let mut top = location;
            while let Some(parent) = crate::node::package_parent(top) {
                if parent.is_empty() {
                    return None;
                }
                top = parent;
            }
        }
    }
    crate::node::package_parent(location)
        .or_else(|| location.rsplit_once('/').map(|(base, _)| base))
        .filter(|parent| !parent.is_empty())
}

// npm/cli 7acc3775 load-actual.js #findMissingEdges. A filesystem top
// can see packages in a directory between itself and the project. Only
// enqueue requested entries. A directory listing is local to this scan.
#[derive(Default)]
struct AncestorPackages(HashMap<String, HashMap<String, PathBuf>>);

impl AncestorPackages {
    fn lookup(
        &mut self,
        root: &Path,
        inventory: &Inventory,
        owner: &Node,
        children: &[PathBuf],
        queue: &mut Vec<PathBuf>,
        mode: ActualRead,
    ) -> Result<(), Error> {
        use crate::case_insensitive_map::normalize;
        let modules = root.join(&owner.location).join("node_modules");
        let mut direct = HashSet::new();
        for child in children {
            direct.insert(normalize(&relative(&modules, child)?).into_owned());
        }
        let mut pending: Vec<_> = owner
            .edges_out
            .keys()
            .filter(|name| !direct.contains(normalize(name).as_ref()))
            .collect();
        let mut location = owner.location.as_str();
        while let Some(ancestor) = display_parent(location) {
            if pending.is_empty() {
                break;
            }
            location = ancestor;
            let entries = self.0.entry(ancestor.to_owned());
            let entries = match entries {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let dir = root.join(ancestor).join("node_modules");
                    let mut names = HashMap::new();
                    for child in mode.packages(root, &dir)? {
                        names.insert(relative(&dir, &child)?, child);
                    }
                    entry.insert(names)
                }
            };
            let loaded = inventory.get(ancestor).is_some();
            pending.retain(|name| {
                if let Some(path) = entries.get(name.as_str()) {
                    if !loaded {
                        queue.push(path.clone());
                    }
                    false
                } else {
                    true
                }
            });
        }
        Ok(())
    }
}

// Reading live manifests with forceActual is also used to plan changes.
// Only ls and query should apply permissive inspection rules to public pins.
#[derive(Clone, Copy)]
enum ActualRead {
    Install,
    Diff,
    Force,
    List,
    Query,
}

impl ActualRead {
    fn packages(self, root: &Path, dir: &Path) -> Result<Vec<PathBuf>, Error> {
        match module_children(root, dir, self) {
            // #loadFSChildren treats an unreadable module listing as
            // empty. Only ignore missing or non-directory paths for
            // read-only commands, preserving errors at link boundaries.
            Err(error)
                if matches!(self, Self::List | Self::Query)
                    && matches!(error.code, "ENOTDIR" | "ENOENT") =>
            {
                Ok(Vec::new())
            }
            result => result,
        }
    }
}

impl Arborist {
    /// Inspect the project subtree. External symlink targets are unsupported.
    pub fn load_actual(&self) -> Result<Tree, Error> {
        self.load_actual_with_reference(None)
    }

    /// Reuse this install's public lock parse only when no valid hidden
    /// lock exists and the current public bytes are identical.
    pub fn load_actual_with_reference(
        &self,
        reference: Option<&InstallReference<'_>>,
    ) -> Result<Tree, Error> {
        self.read_actual(ActualRead::Install, reference)
            .map(|(tree, _)| tree)
    }

    /// Return the reason a hidden cache was rejected alongside the installed
    /// tree. Display commands can handle legacy formats without a second
    /// read of every valid or stale lock.
    pub fn load_actual_with_cache_status(&self) -> Result<(Tree, Option<Error>), Error> {
        self.read_actual(ActualRead::List, None)
    }

    /// Include non-directory entries that a clean install would remove.
    pub fn load_actual_for_diff(&self) -> Result<Tree, Error> {
        self.read_actual(ActualRead::Diff, None)
            .map(|(tree, _)| tree)
    }

    /// Ignore the hidden cache and inspect the installed manifests.
    pub fn load_actual_force(&self) -> Result<Tree, Error> {
        self.read_actual(ActualRead::Force, None)
            .map(|(tree, _)| tree)
    }

    /// Query uses forceActual but displays lock metadata with npm's
    /// version comparison, independently of installation identity checks.
    pub fn load_actual_for_query(&self) -> Result<Tree, Error> {
        self.read_actual(ActualRead::Query, None)
            .map(|(tree, _)| tree)
    }

    fn read_actual(
        &self,
        mode: ActualRead,
        reference: Option<&InstallReference<'_>>,
    ) -> Result<(Tree, Option<Error>), Error> {
        let force_actual = matches!(mode, ActualRead::Force | ActualRead::Query);
        let display = matches!(mode, ActualRead::List | ActualRead::Query);
        let links = if display || force_actual {
            LinkPolicy::Display
        } else {
            LinkPolicy::Local
        };
        let root = self.path.canonicalize().map_err(io_error)?;
        let mut tree = self.scan_with_bundles(&root, mode, None, links, None, None)?;
        if display {
            tree.inventory.inspection_base = Some(root.as_path().into());
        }
        let mut rejection = None;
        let hidden = if force_actual {
            None
        } else {
            match crate::Shrinkwrap::read_hidden(&root, &tree, true) {
                Ok(lock) => Some(lock),
                Err(error) => {
                    rejection = Some(error);
                    None
                }
            }
        };
        if let Some(lock) = hidden {
            for (loc, meta) in &lock.packages {
                if loc.is_empty() || meta["link"] == true {
                    continue;
                }
                // Store slots in the cache are structural records, not packages.
                let Some(node) = tree.inventory.nodes.get_mut(loc) else {
                    continue;
                };
                for field in ["integrity", "resolved"] {
                    if let Some(value) = meta.get(field) {
                        node.package[field] = value.clone();
                    }
                }
            }
            // loadActual passes the scanned root to loadVirtual, then
            // recalculates flags even for a project with no outgoing edges.
            // Preserve the snapshot for provenance, not cached reachability.
            tree.supplied_virtual_root = true;
            tree.original = Some(std::sync::Arc::new(lock));
        } else {
            if display {
                // Node.resolved and Node.integrity are independent of the
                // package's enumerable fields. Leave placeholders so that
                // selectors and --long can restore the original key order.
                for node in tree.inventory.nodes.values_mut() {
                    node.remember_manifest_pins();
                    for key in ["resolved", "integrity"] {
                        if let Some(value) = node.package.get_mut(key) {
                            *value = Value::Null;
                        }
                    }
                }
            }
            decorate_actual(&root, &mut tree, force_actual, reference);
            // Only display modes combine public and Yarn metadata.
            // Install pins still require the absence of an npm lock.
            if self.yarn_hints
                && (display || !force_actual && crate::Shrinkwrap::no_npm_lock(&root))
            {
                if let Some(yarn) = crate::Shrinkwrap::load_yarn(&root) {
                    yarn.decorate(&root, &mut tree);
                }
            }
        }
        Ok((tree, rejection))
    }

    /// Read installed manifests and edges under a canonical project root.
    /// The no-change check has already compared the entire hidden lock, and
    /// needs the filesystem inventory without decorating it from either lock.
    pub(crate) fn scan_actual(
        &self,
        root: &Path,
        files: bool,
        bin_dirs: Option<&mut HashSet<PathBuf>>,
    ) -> Result<Tree, Error> {
        let mode = if files {
            ActualRead::Diff
        } else {
            ActualRead::Install
        };
        self.scan_with_bundles(root, mode, bin_dirs, LinkPolicy::Local, None, None)
    }

    /// PackWalker may include an explicitly bundled sibling via its logical
    /// node_modules location. Installation and diff scans remain root-bound.
    pub fn load_for_pack(&self, links: &HashMap<String, PathBuf>) -> Result<Tree, Error> {
        if links.is_empty() {
            return self.load_actual();
        }
        let root = self.path.canonicalize().map_err(io_error)?;
        self.scan_with_bundles(
            &root,
            ActualRead::Install,
            None,
            LinkPolicy::Pack(links),
            None,
            None,
        )
    }

    /// A global prefix is a container, not a project. Read neither its
    /// manifest nor its locks. Filter only direct children before descent.
    pub fn load_global_actual(&self, include: impl Fn(&str) -> bool) -> Result<Tree, Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        self.scan_with_bundles(
            &root,
            ActualRead::Install,
            None,
            LinkPolicy::Local,
            Some(&include),
            None,
        )
    }

    /// Recompute transform provenance from the installed manifests without
    /// trusting a prior lock or treating a lock hash as permission to run JS.
    pub fn load_actual_with_extension(
        &self,
        extension: &mut crate::npm_extension::NpmExtension,
    ) -> Result<Tree, Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        extension.check_root(&root)?;
        self.scan_with_bundles(
            &root,
            ActualRead::Install,
            None,
            LinkPolicy::Local,
            None,
            Some(extension),
        )
    }

    fn scan_with_bundles(
        &self,
        root: &Path,
        mode: ActualRead,
        mut bin_dirs: Option<&mut HashSet<PathBuf>>,
        links: LinkPolicy<'_>,
        global: Option<&dyn Fn(&str) -> bool>,
        mut extension: Option<&mut crate::npm_extension::NpmExtension>,
    ) -> Result<Tree, Error> {
        let mut inventory = Inventory::default();
        let mut extensions = PackageExtensions::default();
        let hidden = std::cell::OnceCell::<Option<Value>>::new();
        let mut applied = HashMap::new();
        let mut transformed = HashMap::new();
        let mut seen = HashSet::new();
        let mut queue = vec![root.to_owned()];
        let mut ancestors = AncestorPackages::default();
        let mut scratch = ManifestScratch {
            inspect: matches!(&links, LinkPolicy::Display | LinkPolicy::Inspect(_)),
            legacy_peer_deps: self.legacy_peer_deps,
            ..Default::default()
        };
        while let Some(path) = queue.pop() {
            let location = relative(root, &path)?;
            let actual = match resolve_directory(&path) {
                Ok(real) => real,
                Err(err) => {
                    let mut node = Node::new(&location, json!({}))?;
                    node.errors.push(io_error(err));
                    inventory.add(node);
                    continue;
                }
            };
            if !actual.starts_with(root)
                && (path.is_symlink() || matches!(&links, LinkPolicy::Inspect(_)))
            {
                // Repeated linked installs encounter the sibling published
                // by the previous invocation. Revalidate the caller's grant
                // and exact slot before reading the manifest. Never traverse
                // the sibling's node_modules or infer access from a lock.
                let name = actual.file_name().and_then(|s| s.to_str());
                let grant = self.directories.as_ref().zip(name);
                if self.linked
                    && matches!(&links, LinkPolicy::Local | LinkPolicy::Display)
                    && global.is_none()
                    && path.file_name() == actual.file_name()
                    && actual.parent() == root.parent()
                {
                    let Some((dirs, name)) = grant else {
                        return Err(Error::new("EINVALIDLOCATION", actual.display().to_string()));
                    };
                    let target = format!("../{name}");
                    if dirs.allows_location(root, &target)
                        && dirs.sibling(&target).is_some_and(|(_, dir)| dir == actual)
                    {
                        let node =
                            load_with_scratch(&location, &actual, Some(&target), &mut scratch)?;
                        if !node.errors.is_empty() || node.package["name"] != name {
                            return Err(Error::new("EINVALIDLOCATION", location));
                        }
                        inventory.add(node);
                        continue;
                    }
                }
                let node = links.external_link(root, &location, &actual, &mut scratch)?;
                inventory.add(node);
                continue;
            }
            // Canonicalization and access checks above remain mandatory.
            // Reuse the logical spelling only on an exact native path match.
            let target = if path.as_os_str() == actual.as_os_str() {
                location
            } else {
                let target = relative(root, &actual)?;
                if location != target {
                    let mut link =
                        load_with_scratch(&location, &actual, Some(&target), &mut scratch)?;
                    if let Some(pkg) = link.package.as_object_mut() {
                        pkg.shift_remove("packageExtensionsApplied");
                    }
                    inventory.add(link);
                }
                target
            };
            if !seen.insert(target.clone()) {
                continue;
            }
            if target.is_empty() {
                if let Some(include) = global {
                    let modules = root.join("node_modules");
                    for child in module_children(root, &modules, ActualRead::Install)? {
                        if include(&relative(&modules, &child)?) {
                            queue.push(child);
                        }
                    }
                    continue;
                }
            }
            let mut node = load_with_scratch(&target, &actual, None, &mut scratch)?;
            // Node.name records the installation directory. The display
            // name and pkgid still prefer a declared project name.
            if target.is_empty() && scratch.inspect {
                if let Some(name) = crate::node::detached::folder_name(root) {
                    node.name = name;
                }
            }
            if let Some(worker) = extension.as_deref_mut() {
                if let Some(fields) = node.package.as_object_mut() {
                    fields.shift_remove("npmExtensionApplied");
                }
                if node.in_node_modules().is_some() && node.errors.is_empty() {
                    if let Some(change) = worker.apply(&node.package, false)? {
                        transformed.insert(target.clone(), change.applied);
                        node = Node::for_install(&target, change.pkg, self.legacy_peer_deps)?;
                    }
                }
            }
            if target.is_empty() {
                extensions = PackageExtensions::new(node.package.get("packageExtensions"))?;
            } else if extensions.hash.is_some()
                && node.in_node_modules().is_some()
                && node.errors.is_empty()
            {
                // Only the project can supply provenance. Recreate the edges
                // before visiting sibling links in the physical store.
                node.package = extensions.installed(node.package, || {
                    let lock = hidden.get_or_init(|| {
                        let path = root.join("node_modules/.package-lock.json");
                        serde_json::from_slice(&fs::read(path).ok()?).ok()
                    });
                    lock.as_ref()?["packages"].get(&target).cloned()
                })?;
                if let Some(meta) = node.package.get("packageExtensionsApplied") {
                    applied.insert(target.clone(), meta.clone());
                    node = Node::for_install(&target, node.package, self.legacy_peer_deps)?;
                }
            }
            // #loadFSNode constructs a link target in a detached package
            // slot as a top before #findMissingEdges attaches its parent.
            // Only npm's own .store suppresses the target's dev edges.
            if matches!(&links, LinkPolicy::Display)
                && path.as_os_str() != actual.as_os_str()
                && node.package.get("devDependencies").is_some()
                && node.in_node_modules().is_some_and(|slot| {
                    !slot.is_empty()
                        && crate::node::package_parent(slot).is_none()
                        && inventory.get(slot).is_none()
                })
                && !actual
                    .ancestors()
                    .skip(1)
                    .any(|parent| parent.ends_with("node_modules/.store"))
            {
                node.inspect_as_top()?;
            }
            if target.is_empty() && !node.package["workspaces"].is_null() {
                // loadActual checks direct declarations before installing
                // workspace edges, which may shadow those declarations.
                if node.package.get("overrides").is_some() {
                    node.load_root_overrides()?;
                    node.assert_root_overrides()?;
                }
                let workspaces = modpkg_map_workspaces::map_workspaces(&node.package, root, &[])
                    .map_err(|e| Error::new(e.code, e.message))?;
                if !workspaces.is_empty() {
                    queue.extend(workspaces.values().cloned());
                    node.load_workspaces(workspaces, root)?;
                }
            }
            // The store itself is intentionally excluded from the root
            // scan. Follow declared sibling edges only, including optional
            // dependencies which do not report "missing" when unresolved.
            // In display mode the ancestor walk below also visits
            // store siblings, in order, after checking direct children.
            let slot = node
                .sibling_slot()
                .filter(|_| !matches!(&links, LinkPolicy::Display));
            let mut siblings = None;
            if let Some(slot) = slot.filter(|_| !node.edges_out.is_empty()) {
                let start = queue.len();
                let dir = root.join(slot).join("node_modules");
                for entry in module_children(root, &dir, ActualRead::Install)? {
                    let key = relative(&dir, &entry)?;
                    if node.edges_out.contains_key(&key) {
                        queue.push(entry);
                    }
                }
                if queue.len() > start {
                    siblings = Some((start, dir));
                }
            }
            // Keep inspection-only entries out of install, diff and pack
            // trees. A lookup must never confer a new write destination.
            let inspect = matches!(&links, LinkPolicy::Display)
                && !node.edges_out.is_empty()
                && display_parent(&target).is_some();
            inventory.add(node);
            if matches!(mode, ActualRead::Diff) && actual.is_file() {
                continue;
            }
            let modules = actual.join("node_modules");
            if let Some(dirs) = bin_dirs.as_deref_mut() {
                // The no-change check must reject symlinked module directories
                // and inspect bin links in each existing one. For a leaf this
                // one lstat also avoids canonicalizing a nonexistent path.
                match modules.symlink_metadata() {
                    Ok(meta) if meta.is_dir() => {
                        dirs.insert(modules.join(".bin"));
                    }
                    Ok(_) => {
                        return Err(Error::new(
                            "EINVALIDLOCATION",
                            modules.display().to_string(),
                        ))
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(io_error(e)),
                }
            }
            // Linux realpath probes each ancestor even when a package has
            // no nested install. Only short-circuit ENOENT on the leaf.
            // The bin validation branch above already checked this path.
            #[cfg(target_os = "linux")]
            if bin_dirs.is_none()
                && !inspect
                && actual != root
                && modules
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            {
                continue;
            }
            // Inspection can enumerate a shared node_modules only when the
            // caller approved its exact directory. Keep logical paths so each
            // external child still goes through the separate package check.
            let shared = match &links {
                LinkPolicy::Inspect(approved) if actual == root && modules.is_symlink() => {
                    let dir = modules.canonicalize().map_err(io_error)?;
                    if dir.starts_with(root) {
                        None
                    } else if approved.contains_key(&dir) {
                        Some(dir)
                    } else {
                        return Err(Error::new(
                            "EINVALIDLOCATION",
                            modules.display().to_string(),
                        ));
                    }
                }
                _ => None,
            };
            let boundary = shared.as_deref().unwrap_or(root);
            let mut packages = mode.packages(boundary, &modules)?;
            if inspect {
                let start = queue.len();
                let owner = &inventory.nodes[&target];
                ancestors.lookup(root, &inventory, owner, &packages, &mut queue, mode)?;
                inventory.display_ancestors |= queue.len() > start;
            }
            // #findMissingEdges skips a direct installed child even if its
            // version is incompatible. Filter only this owner's siblings:
            // another consumer may still need the same store entry.
            if let Some((start, dir)) = siblings.filter(|_| !packages.is_empty()) {
                // Node.children is case-insensitive. Fold only the child
                // key, preserving each actual path used for filesystem I/O.
                use crate::case_insensitive_map::normalize;
                let direct: HashSet<_> = packages
                    .iter()
                    .filter_map(|path| path.strip_prefix(&modules).ok()?.to_str())
                    .map(normalize)
                    .collect();
                let mut pending = queue.split_off(start);
                pending.retain(|path| {
                    path.strip_prefix(&dir)
                        .ok()
                        .and_then(Path::to_str)
                        .is_some_and(|name| !direct.contains(normalize(name).as_ref()))
                });
                queue.append(&mut pending);
            }
            if target.is_empty() {
                // Direct entries are known from validated directory reads.
                // Never reserve from manifest estimates or count link targets.
                inventory.nodes.reserve(packages.len());
            }
            if queue.is_empty() && packages.len() > queue.capacity() {
                packages.reverse();
                queue = packages;
            } else {
                queue.extend(packages.into_iter().rev());
            }
        }
        if extension.is_some() {
            for node in inventory.nodes.values_mut() {
                let target = node.target.as_ref().unwrap_or(&node.location);
                if let Some(meta) = transformed.get(target) {
                    node.package["npmExtensionApplied"] = meta.clone();
                } else if let Some(fields) = node.package.as_object_mut() {
                    fields.shift_remove("npmExtensionApplied");
                }
            }
        }
        if !applied.is_empty() {
            for node in inventory.nodes.values_mut() {
                if let Some(meta) = node.target.as_ref().and_then(|loc| applied.get(loc)) {
                    node.package["packageExtensionsApplied"] = meta.clone();
                }
            }
        }
        if global.is_some() {
            inventory.global_root = Some(std::sync::Arc::new(root.to_path_buf()));
            let mut deps = serde_json::Map::new();
            for (location, node) in inventory.iter() {
                if location != format!("node_modules/{}", node.name) {
                    continue;
                }
                let spec = match &node.target {
                    Some(target) => format!("file:{}", root.join(target).display()),
                    None => "*".to_owned(),
                };
                deps.insert(node.name.clone(), spec.into());
            }
            // Node::new infers names for packages. The synthetic global
            // root has only dependencies, even when the prefix has a manifest.
            let mut container = Node::new("", json!({"dependencies":deps}))?;
            if let Some(fields) = container.package.as_object_mut() {
                fields.shift_remove("name");
            }
            if let Some(name) = root.file_name().and_then(|s| s.to_str()) {
                container.name = name.to_owned();
            }
            inventory.add(container);
        }
        inventory.scanned_packages = true;
        inventory.actual_root_in_store = root
            .ancestors()
            .any(|parent| parent.ends_with("node_modules/.store"));
        let original = None;
        let mut tree = Tree {
            supplied_virtual_root: false,
            unsaved_header: None,
            explicit_requests: Default::default(),
            unreviewed_scripts: Vec::new(),
            patch_recovery: None,
            peer_replacements: Vec::new(),
            trust_optional_peers: false,
            legacy_peer_deps: self.legacy_peer_deps,
            overlays: Default::default(),
            inventory,
            original,
        };
        tree.resolve_edges();
        tree.apply_overrides()?;
        Ok(tree)
    }
}

impl Tree {
    /// Borrow the lock snapshot used to build this tree. For a freshly
    /// scanned actual tree this is the validated hidden lock, if any.
    pub fn loaded_lock_snapshot(&self) -> Option<&crate::Shrinkwrap> {
        self.original.as_deref()
    }

    // npm loadActual passes the scanned root to loadVirtual when the
    // hidden lock is valid. #loadNode reads patched from that snapshot,
    // not the package manifest. Do not expose it as an install request.
    pub(crate) fn diff_metadata<'a>(&'a self, node: &'a Node) -> &'a Value {
        if !self.inventory.scanned_packages {
            return &node.package;
        }
        self.loaded_lock_snapshot()
            .and_then(|lock| lock.packages.get(&node.location))
            .unwrap_or(&Value::Null)
    }

    /// Inspection commands treat workspace directories as root links before
    /// installation. Keep these synthetic nodes out of filesystem diffs.
    pub fn synthesize_workspace_links(&mut self) -> Result<(), Error> {
        let Some(root) = self.root() else {
            return Ok(());
        };
        let Some(members) = root.workspace_map() else {
            return Ok(());
        };
        // npm iterates all workspace names in discovery order. The edge
        // map keeps the last case variant, but the first synthesized
        // link occupies the case-insensitive child slot immediately.
        let mut links = vec![];
        let mut occupied = HashSet::new();
        for (name, member) in members {
            // Only undeclared workspaces may be intentionally absent. An
            // explicitly declared dependency still needs its installed link.
            if root.declares_isolated_dependency(name, crate::Flags::default())
                || self.resolve("", name).is_some()
            {
                continue;
            }
            // Workspace discovery records the physical path. A qualified
            // override may replace the effective spec with a semver range.
            let location = member.to_string_lossy().replace('\\', "/");
            let Some(target) = self.inventory.get(&location) else {
                continue;
            };
            // #linkActualWorkspaces indexes root.fsChildren, not every
            // physical top in the inventory. A workspace inside another
            // loaded workspace belongs to that outer package instead.
            if self
                .fs_parent_of(&target.location)
                .is_none_or(|parent| !parent.location.is_empty())
            {
                continue;
            }
            if !occupied.insert(crate::case_insensitive_map::normalize(name)) {
                continue;
            }
            let path = format!("node_modules/{name}");
            // The physical target may have inferred a slot name during
            // resolution. Link.package preserves its declared manifest.
            links.push(crate::link::link_node(&path, target)?);
        }
        if !links.is_empty() {
            for link in links {
                self.inventory.add(link)
            }
            self.reload_edges()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod manifest_reads {
    use super::*;

    // npm/cli 7acc3775 #loadFSChildren and @npmcli/fs/lib/readdir-scoped.js.
    #[test]
    fn display_loads_plain_files_as_broken_packages_and_filters_dot_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"root","dependencies":{"plain":"1","@scope/bad":"1"}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let modules = root.join("node_modules");
        fs::create_dir_all(modules.join("@scope")).unwrap();
        for name in ["plain", "@scope/bad", ".hidden", "@scope/.hidden"] {
            fs::write(modules.join(name), "not a directory").unwrap();
        }
        let arb = Arborist::new(root);
        let listed = arb.load_actual_with_cache_status().unwrap().0;
        for tree in [listed, arb.load_actual_for_query().unwrap()] {
            for name in ["plain", "@scope/bad"] {
                let loc = format!("node_modules/{name}");
                let node = tree.inventory.get(&loc).unwrap();
                assert!(!node.errors.is_empty());
                let edge = &tree.root().unwrap().edges_out[name];
                assert_eq!(edge.to.as_deref(), Some(loc.as_str()));
            }
            assert!(tree.inventory.get("node_modules/.hidden").is_none());
            assert!(tree.inventory.get("node_modules/@scope/.hidden").is_none());
        }
        for tree in [arb.load_actual().unwrap(), arb.load_actual_force().unwrap()] {
            assert!(tree.inventory.get("node_modules/plain").is_none());
            assert!(tree.inventory.get("node_modules/@scope/bad").is_none());
        }
    }

    #[test]
    fn display_discards_the_listing_when_a_scope_is_not_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), "{}").unwrap();
        let modules = root.join("node_modules");
        fs::create_dir_all(modules.join("other")).unwrap();
        fs::write(modules.join("other/package.json"), "{}").unwrap();
        fs::write(modules.join("@broken"), "not a directory").unwrap();
        let arb = Arborist::new(root);
        let listed = arb.load_actual_with_cache_status().unwrap().0;
        for tree in [listed, arb.load_actual_for_query().unwrap()] {
            assert!(tree.inventory.get("node_modules/other").is_none());
        }
        let install = arb.load_actual().unwrap();
        assert!(install.inventory.get("node_modules/other").is_some());
    }

    // npm/cli 7acc3775 lib/arborist/load-actual.js #loadFSChildren.
    // A file in place of node_modules cannot supply installed children.
    #[test]
    fn display_skips_non_directory_module_listings_but_install_stays_strict() {
        for nested in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let pkg = json!({"name":"project","dependencies":{"parent":"1"}});
            fs::write(root.join("package.json"), pkg.to_string()).unwrap();
            let owner = if nested {
                let parent = root.join("node_modules/parent");
                fs::create_dir_all(&parent).unwrap();
                let manifest = json!({"name":"parent","version":"1.0.0","dependencies":{"x":"1"}});
                fs::write(parent.join("package.json"), manifest.to_string()).unwrap();
                parent
            } else {
                root.to_owned()
            };
            let file = owner.join("node_modules");
            fs::write(&file, "preserve").unwrap();
            let arb = Arborist::new(root);
            let listed = arb.load_actual_with_cache_status().unwrap().0;
            for tree in [listed, arb.load_actual_for_query().unwrap()] {
                let (loc, name) = if nested {
                    ("node_modules/parent", "x")
                } else {
                    ("", "parent")
                };
                let node = tree.inventory.get(loc).unwrap();
                assert!(node.edges_out[name].missing());
            }
            assert!(arb.load_actual().is_err());
            assert!(arb.load_actual_force().is_err());
            assert!(arb.load_actual_for_diff().is_err());
            assert_eq!(fs::read_to_string(file).unwrap(), "preserve");
        }
    }

    // A supplied root also marks dependency flags suspect in loadVirtual.
    // That does not make its original public lock a hidden installation
    // snapshot. Diff must still observe subsequent patch edits.
    #[test]
    fn virtual_root_refresh_does_not_freeze_patch_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let arb = Arborist::new(tmp.path());
        let slot = "node_modules/dep";
        let lock = json!({"lockfileVersion":3,"packages":{
            "":{"name":"root","dependencies":{"dep":"1"}},
            (slot):{"version":"1.0.0","patched":{"integrity":"sha512-a"}}
        }});
        fs::write(tmp.path().join("package-lock.json"), lock.to_string()).unwrap();
        let mut tree = arb.load_virtual().unwrap();
        arb.load_virtual_into(&mut tree, None).unwrap();
        tree.inventory.nodes[slot].package["patched"]["integrity"] = json!("sha512-b");
        let node = tree.inventory.get(slot).unwrap();
        assert_eq!(tree.diff_metadata(node)["patched"]["integrity"], "sha512-b");
    }

    // npm/cli 7acc3775 lib/arborist/load-actual.js passes legacyPeerDeps
    // into Node before _loadDeps reads peer declarations.
    #[test]
    fn legacy_scan_does_not_discard_manifests_with_ignored_peer_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let slot = "node_modules/owner";
        let owner = tmp.path().join(slot);
        fs::create_dir_all(&owner).unwrap();
        let root = json!({"name":"project","dependencies":{"owner":"1"},
            "peerDependencies":{"ignored":null}});
        let pkg = json!({
            "name":"owner","version":"1.0.0","peerDependencies":{"ignored":31},
            "peerDependenciesMeta":{"ignored":{"optional":true}}
        });
        fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        fs::write(owner.join("package.json"), pkg.to_string()).unwrap();
        let arb = Arborist::new(tmp.path()).with_legacy_peer_deps(true);
        for tree in [arb.load_actual().unwrap(), arb.load_actual_force().unwrap()] {
            for loc in ["", slot] {
                let node = tree.inventory.get(loc).unwrap();
                assert!(node.errors.is_empty());
                assert!(node.package["peerDependencies"].get("ignored").is_some());
                assert!(!node.edges_out.contains_key("ignored"));
            }
            let edge = &tree.root().unwrap().edges_out["owner"];
            assert_eq!(edge.to.as_deref(), Some(slot));
            assert!(tree.edge_valid(edge));
        }
        let invalid = json!({"name":"owner","dependencies":{"bad":31}});
        fs::write(owner.join("package.json"), invalid.to_string()).unwrap();
        let tree = arb.load_actual_force().unwrap();
        let invalid = tree.inventory.get(slot).unwrap();
        assert_eq!(invalid.errors[0].code, "EINVALIDSPEC");
    }

    #[test]
    fn lock_reuse_compares_every_byte_and_reconstructs_the_current_stream() {
        let original: Vec<u8> = (0..100_000).map(|i| (i % 251) as u8).collect();
        assert_eq!(changed_lock(&original[..], &original).unwrap(), None);
        assert_eq!(changed_lock(&[][..], &[]).unwrap(), None);
        for at in [0, 32_767, 32_768, 32_769, 98_304, original.len() - 1] {
            let mut edited = original.clone();
            edited[at] ^= 1;
            assert_eq!(changed_lock(&edited[..], &original).unwrap(), Some(edited));
            let shorter = &original[..at];
            assert_eq!(
                changed_lock(shorter, &original).unwrap().as_deref(),
                Some(shorter)
            );
            assert_eq!(
                changed_lock(&original[..], shorter).unwrap().as_deref(),
                Some(&original[..])
            );
        }
    }

    #[test]
    fn lock_reuse_retries_interrupts_but_never_accepts_a_failed_read() {
        use io::Read;
        struct Short<'a>(&'a [u8], bool);
        impl Read for Short<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.1 = !self.1;
                if self.1 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let size = buf.len().min(3);
                self.0.read(&mut buf[..size])
            }
        }
        struct Failure;
        impl Read for Failure {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        let current = b"short reads";
        let input = || Short(current, false);
        assert_eq!(changed_lock(input(), current).unwrap(), None);
        assert_eq!(
            changed_lock(input(), b"short other").unwrap().as_deref(),
            Some(&current[..])
        );
        for expected in [current, b"short other"] {
            assert_eq!(
                changed_lock(input().chain(Failure), expected)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolved_directories_match_realpath_across_live_replacements() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let modules = root.join("node_modules");
        let package = modules.join("a");
        fs::create_dir_all(&package).unwrap();
        let check = |path: &Path| {
            let resolved = resolve_directory(path).map_err(|err| err.kind());
            let real = path.canonicalize().map_err(|err| err.kind());
            assert_eq!(
                resolved.as_ref().map(|p| p.as_os_str()),
                real.as_ref().map(|p| p.as_os_str()),
                "{path:?}"
            );
        };
        check(&package);
        check(&root.join("node_modules//a"));
        check(&root.join("node_modules/./a/"));
        check(&root.join("node_modules/a/.."));
        check(Path::new("."));
        check(&modules.join("missing"));
        fs::write(modules.join("file"), "").unwrap();
        check(&modules.join("file"));
        fs::rename(&modules, root.join("saved")).unwrap();
        symlink("saved", &modules).unwrap();
        check(&modules);
        check(&package);
        fs::remove_dir(root.join("saved/a")).unwrap();
        symlink("../missing", root.join("saved/a")).unwrap();
        check(&package);
        fs::remove_file(&modules).unwrap();
        symlink("node_modules", &modules).unwrap();
        check(&package);
    }

    #[test]
    fn actual_queue_preserves_sorted_children_and_scope_expansion() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        let names = [
            "0-first",
            "@one/a",
            "@one/b",
            "@two/c",
            "last",
            "outer",
            "outer/node_modules/child",
            "z",
        ];
        for name in names.iter().rev() {
            let folder = root.join("node_modules").join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("package.json"), "{}").unwrap();
        }
        let tree = Arborist::new(root).load_actual().unwrap();
        let locations: Vec<_> = tree.inventory.iter().map(|(key, _)| key).collect();
        let mut expected = vec![String::new()];
        expected.extend(names.map(|name| format!("node_modules/{name}")));
        assert_eq!(locations, expected);
    }

    #[test]
    fn only_an_absent_project_name_lacks_an_install_slot_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        assert!(load_fs_node("", root, None)
            .unwrap()
            .package
            .get("name")
            .is_none());
        fs::write(&file, "{}").unwrap();
        assert!(load_fs_node("", root, None)
            .unwrap()
            .package
            .get("name")
            .is_none());
        let dep = load_fs_node("node_modules/@org/lib", root, None).unwrap();
        assert_eq!(dep.package["name"], "@org/lib");
        assert_eq!(dep.declared_name(), None);
        assert!(dep
            .inspection_manifest(root, false)
            .unwrap()
            .get("name")
            .is_none());
        let link = load_fs_node("node_modules/lib", root, Some("packages/lib")).unwrap();
        assert!(link.unnamed_local);
        assert_eq!(link.name, "lib");
        assert_eq!(link.package["name"], "lib");
        fs::write(&file, r#"{"name":""}"#).unwrap();
        assert_eq!(load_fs_node("", root, None).unwrap().package["name"], "");
    }

    #[test]
    fn scans_reuse_storage_without_reusing_input_or_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let mut scratch = ManifestScratch {
            data: Vec::with_capacity(4096),
            ..Default::default()
        };
        let storage = scratch.data.as_ptr();
        let path = nested.join("package.json");
        let read = |dir: &Path, scratch: &mut ManifestScratch| {
            load_with_scratch("node_modules/item", dir, None, scratch).unwrap()
        };
        let original = r#"{"name":"item","version":"1.0.0"}"#;
        fs::write(&path, original).unwrap();
        let first = read(&nested, &mut scratch);
        fs::write(&path, original.replace("1.0.0", "2.0.0")).unwrap();
        let second = read(&nested, &mut scratch);
        assert_eq!(first.package["version"], "1.0.0");
        assert_eq!(second.package["version"], "2.0.0");
        assert_eq!(scratch.data.as_ptr(), storage);

        let shorter = tmp.path().join("package.json");
        fs::write(&shorter, b"\xef\xbb\xbf{}").unwrap();
        let bom = read(tmp.path(), &mut scratch);
        assert!(bom.errors.is_empty());
        assert!(bom.package["version"].is_null());
        fs::write(&shorter, b"{").unwrap();
        assert_eq!(read(tmp.path(), &mut scratch).errors[0].code, "EJSONPARSE");
        fs::remove_file(&shorter).unwrap();
        assert_eq!(read(tmp.path(), &mut scratch).errors[0].code, "ENOENT");
        fs::create_dir(&shorter).unwrap();
        let error = load_with_scratch("item", tmp.path(), None, &mut scratch).unwrap_err();
        assert_eq!(error.code, "EINVALIDLOCATION");

        for suffix in ["{}", "{"] {
            fs::write(&path, format!("{}{suffix}", " ".repeat(70_000))).unwrap();
            let node = read(&nested, &mut scratch);
            assert_eq!(node.errors.is_empty(), suffix == "{}");
            assert_eq!(scratch.data.capacity(), 0);
        }
        fs::write(path, original).unwrap();
        assert_eq!(read(&nested, &mut scratch).package["version"], "1.0.0");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod leaf_directories {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn direct_and_scoped_links_preserve_distinct_spellings_of_one_target() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        let target = modules.join("plain");
        let scope = modules.join("@scope");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(scope.join("local")).unwrap();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::write(target.join("package.json"), r#"{"name":"plain"}"#).unwrap();
        fs::write(
            scope.join("local/package.json"),
            r#"{"name":"@scope/local"}"#,
        )
        .unwrap();
        symlink("plain", modules.join("direct")).unwrap();
        symlink("../plain", scope.join("alias")).unwrap();
        symlink("plain", modules.join(".hidden")).unwrap();
        symlink("../plain", scope.join(".hidden")).unwrap();
        let tree = Arborist::new(root).load_actual().unwrap();
        let index = tree.inventory;
        assert_eq!(index.iter().len(), 5);
        for real in ["node_modules/plain", "node_modules/@scope/local"] {
            assert!(index.get(real).unwrap().target.is_none());
        }
        for alias in ["direct", "@scope/alias"] {
            let node = index.get(&format!("node_modules/{alias}")).unwrap();
            assert_eq!(node.target.as_deref(), Some("node_modules/plain"));
            assert_eq!(node.package_name(), "plain");
            assert_eq!(node.name, alias);
        }
        let shared = index.query("realpath", Some("node_modules/plain"));
        assert_eq!(shared.count(), 3);
    }

    #[test]
    fn linked_packages_keep_manifest_identity_errors_and_target_edges() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let dir = root.join("packages/local");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir(root.join("node_modules")).unwrap();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        let manifest = dir.join("package.json");
        fs::write(
            &manifest,
            r#"{"name":"local","version":"1.0.0","dependencies":{"dep":"1"}}"#,
        )
        .unwrap();
        let path = "node_modules/alias";
        let target = "packages/local";
        symlink("../packages/local", root.join(path)).unwrap();
        let tree = Arborist::new(root).load_actual().unwrap();
        let link = tree.inventory.get(path).unwrap();
        assert_eq!(link.target.as_deref(), Some(target));
        assert_eq!(link.name, "alias");
        assert_eq!(link.package_name(), "local");
        assert_eq!(link.edges_out.capacity(), 0);
        assert_eq!(
            tree.inventory.get(target).unwrap().edges_out["dep"].spec,
            "1"
        );
        let meta = crate::Shrinkwrap::meta_from_node(link, crate::Flags::default()).unwrap();
        assert_eq!(meta, json!({"resolved":target,"link":true}));

        fs::write(&manifest, "{}").unwrap();
        let unnamed = load_fs_node(path, &dir, Some(target)).unwrap();
        assert!(unnamed.unnamed_local);
        for (contents, code) in [
            ("{", "EJSONPARSE"),
            (r#"{"dependencies":{"x":42}}"#, "EINVALIDSPEC"),
        ] {
            fs::write(&manifest, contents).unwrap();
            let invalid = load_fs_node(path, &dir, Some(target)).unwrap();
            assert_eq!(invalid.errors[0].code, code);
            assert_eq!(invalid.target.as_deref(), Some(target));
            assert!(invalid.edges_out.is_empty());
        }
    }

    #[test]
    fn missing_children_are_rechecked_and_redirections_stay_root_bound() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join("node_modules/parent");
        fs::create_dir_all(&parent).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","dependencies":{"parent":"1"}}"#,
        )
        .unwrap();
        fs::write(
            parent.join("package.json"),
            r#"{"name":"parent","version":"1.0.0","dependencies":{"child":"1"}}"#,
        )
        .unwrap();
        let arb = Arborist::new(root);
        let child = "node_modules/parent/node_modules/child";
        assert!(arb.load_actual().unwrap().inventory.get(child).is_none());
        fs::create_dir_all(root.join(child)).unwrap();
        fs::write(
            root.join(child).join("package.json"),
            r#"{"name":"child","version":"1.0.0"}"#,
        )
        .unwrap();
        assert!(arb.load_actual().unwrap().inventory.get(child).is_some());

        let modules = parent.join("node_modules");
        fs::remove_dir_all(&modules).unwrap();
        fs::write(&modules, "wrong type").unwrap();
        assert_eq!(arb.load_actual().unwrap_err().code, "ENOTDIR");
        fs::remove_file(&modules).unwrap();
        let external = tempfile::tempdir().unwrap();
        symlink(external.path(), &modules).unwrap();
        assert_eq!(arb.load_actual().unwrap_err().code, "EINVALIDLOCATION");
        drop(external);
        assert!(arb.load_actual().unwrap().inventory.get(child).is_none());
    }
}
