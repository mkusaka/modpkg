//! Small dependency transitions in registry trees. Every retained
//! payload must match a private SRI-verified snapshot before skipping extraction.
#[cfg(target_os = "linux")]
mod pure_prune;

use super::{
    check_supported, io_error, read_manifest, valid_part, Arborist, Error, Flags, IndexSet, Node,
    Tree, VerifiedContent,
};
use indexmap::IndexMap;
use rustix::fs::{open, renameat_with, Mode, OFlags, RenameFlags};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const LOCK: &str = ".package-lock.json";
// Publication pins one descriptor per changed package and up to three
// per edited scope. Larger installations use ordinary staging with a bounded number of open files.
const MAX_EDITS: usize = 16;

#[derive(PartialEq, Eq)]
struct Stamp(u64, u64, i64, i64);

fn metadata_stamp(meta: &fs::Metadata) -> Stamp {
    Stamp(meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

fn stamp(path: &Path) -> Option<Stamp> {
    path.symlink_metadata().ok().as_ref().map(metadata_stamp)
}

// Record each path once, including directory modes and replacement identity.
// Contents are still checked against the independently verified archive.
fn record_payload(
    root: &Path,
    stamps: &mut BTreeMap<PathBuf, Stamp>,
    nested: Option<&str>,
) -> Option<()> {
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        if !dir.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        for item in dir.read_dir().ok()? {
            let item = item.ok()?;
            let file = item.path();
            let meta = item.metadata().ok()?;
            if item.file_name() == "node_modules" {
                let leaf = nested?;
                if dir != root || !meta.is_dir() || meta.mode() & 0o7777 != 0o755 {
                    return None;
                }
                let child = file.join(leaf);
                let info = child.symlink_metadata().ok()?;
                let device = stamps.get(root)?.0;
                if !info.is_dir() || info.dev() != device || meta.dev() != device {
                    return None;
                }
                stamps.insert(file, metadata_stamp(&meta));
                stamps.insert(child.clone(), metadata_stamp(&info));
                record_payload(&child, stamps, None)?;
                continue;
            }
            if meta.is_dir() {
                pending.push(file.clone());
            } else if !meta.is_file() || meta.nlink() != 1 {
                return None;
            }
            stamps.insert(file, metadata_stamp(&meta));
        }
    }
    Some(())
}

// Direct-only inventories keep the constant-time count check. If there
// are extra entries, reject unsupported shapes in memory before scanning
// node_modules. The full plan still verifies every payload and edge.
fn checked_hoists<'a>(tree: &'a Tree, root: &Value) -> Option<BTreeSet<&'a str>> {
    let nodes = tree.inventory.iter().len();
    let requests: usize = ["dependencies", "devDependencies"]
        .into_iter()
        .filter_map(|field| root[field].as_object())
        .map(|requests| requests.len())
        .sum();
    // Unresolved or overlapping direct requests can mask nested copies
    // in the node count. Use the existing name index before touching disk.
    if nodes < 3 || requests == 0 || tree.inventory.repeated_install_names() {
        return None;
    }
    let mut checked = BTreeSet::new();
    if nodes - 1 > requests {
        for (loc, node) in tree.inventory.iter() {
            if loc.is_empty() {
                continue;
            }
            let name = node.name.as_str();
            if node.location.strip_prefix("node_modules/") != Some(name) {
                return None;
            }
            if !root["dependencies"][name].is_string() && !root["devDependencies"][name].is_string()
            {
                if !hoisted_production(tree, node) {
                    return None;
                }
                checked.insert(node.location.as_str());
            }
        }
    }
    Some(checked)
}

// One dev package and its conflicting leaf move as a unit. Other direct
// dev packages may also use unchanged production dependencies.
fn dev_subtree<'a>(
    tree: &'a Tree,
    flags: &IndexMap<&str, Flags>,
    base: &Path,
) -> Option<(&'a Node, &'a Node)> {
    let root = tree.root()?;
    let direct = production_dependencies(&root.package)?;
    let dev = root.package["devDependencies"].as_object()?;
    if dev.is_empty()
        || dev.len() > MAX_EDITS
        || tree.inventory.iter().len() != direct.len() + dev.len() + 2
    {
        return None;
    }
    let dev_only = Flags {
        dev: true,
        ..Default::default()
    };
    let empty = IndexSet::new();
    let hoisted = BTreeSet::new();
    let mut branch = None;
    for (name, request) in dev {
        let edge = root.edges_out.get(name)?;
        let node = tree.inventory.get(edge.to.as_deref()?)?;
        if name.contains('/')
            || !valid_part(name)
            || direct.contains_key(name)
            || node.name != *name
            || node.package_name() != name.as_str()
            || node.location.strip_prefix("node_modules/") != Some(name.as_str())
            || flags.get(node.location.as_str()) != Some(&dev_only)
            || edge.kind != crate::EdgeType::Dev
            || edge.override_key.is_some()
            || edge.spec != request.as_str()?
            || edge.raw_spec != edge.spec
            || edge.spec.starts_with("npm:")
            || !tree.edge_valid(edge)
            || !matches!(node.edges_in.as_slice(), [(from, key)] if from.is_empty() && key == name)
        {
            return None;
        }
        if node.edges_out.is_empty() {
            if production_dependencies(&node.package).is_some() {
                return None;
            }
        } else if retained_edges(tree, node, &empty, &empty, &hoisted).is_none()
            && branch.replace(node).is_some()
        {
            return None;
        }
    }
    let parent = branch?;
    let deps = production_dependencies(&parent.package)?;
    if parent.edges_out.len() != deps.len() {
        return None;
    }
    // Only the complete dev batch may change. Other targets must be
    // unchanged direct production packages.
    let mut nested = None;
    for (name, spec) in deps {
        let target = prod_target(tree, parent, name, spec)?;
        if target.location.strip_prefix("node_modules/") == Some(name.as_str()) {
            if direct.get(name)?.as_str()?.starts_with("npm:")
                || target.package_name() != *name
                || flags.get(target.location.as_str()) != Some(&Flags::default())
            {
                return None;
            }
        } else if nested.replace((name, spec.as_str()?, target)).is_some() {
            return None;
        }
    }
    let (leaf, spec, child) = nested?;
    let top = tree.inventory.get(&format!("node_modules/{leaf}"))?;
    if leaf.contains('/')
        || !valid_part(leaf)
        || !direct.contains_key(leaf)
        || top.package_name() != leaf.as_str()
        || flags.get(top.location.as_str()) != Some(&Flags::default())
        || modpkg_node_semver::satisfies(top.package["version"].as_str()?, spec)
        || child.location != format!("{}/node_modules/{leaf}", parent.location)
        || flags.get(child.location.as_str()) != Some(&dev_only)
        || child.edges_in.len() != 1
        || child.edges_in[0].0 != parent.location
        || child.edges_in[0].1 != *leaf
        || !child.edges_out.is_empty()
        || production_dependencies(&child.package).is_some()
        || child.target.is_some()
        || !child.errors.is_empty()
        || !plain(&child.package)
        || !child.package["integrity"].as_str()?.starts_with("sha512-")
        || !direct_request(child, spec, child.package["version"].as_str()?, base)
    {
        return None;
    }
    Some((parent, child))
}

fn top_level(name: &str) -> bool {
    if let Some(scoped) = name.strip_prefix('@') {
        return scoped
            .split_once('/')
            .is_some_and(|(scope, leaf)| valid_part(scope) && valid_part(leaf));
    }
    valid_part(name)
}

// A retained scope is a structural directory, never an installation target.
// The live tree can contain an empty scope left behind by npm after an
// omission. Track it by its bare name, which is never a valid package
// name. The staged tree must contain only nonempty, planned scopes.
fn installed_packages(
    current: &Path,
    mut installed: Option<&mut BTreeMap<PathBuf, Stamp>>,
) -> Option<BTreeSet<String>> {
    let mut entries = BTreeSet::new();
    for name in names(current)? {
        if name == LOCK {
            continue;
        }
        let Some(scope) = name.strip_prefix('@') else {
            entries.insert(name);
            continue;
        };
        if !valid_part(scope) {
            return None;
        }
        let path = current.join(&name);
        let metadata = path.symlink_metadata().ok()?;
        if !metadata.is_dir() || (installed.is_some() && metadata.mode() & 0o7777 != 0o755) {
            return None;
        }
        let children = names(&path)?;
        if children.is_empty() {
            installed.as_ref()?;
            entries.insert(name.clone());
        }
        // Only existing live parents are retained. Staging parents are
        // temporary and may have a different umask.
        if let Some(stamps) = installed.as_deref_mut() {
            stamps.insert(path, metadata_stamp(&metadata));
        }
        for child in children {
            if !valid_part(&child) {
                return None;
            }
            entries.insert(format!("{name}/{child}"));
        }
    }
    Some(entries)
}

fn pinned_content(node: &Node, verify: &super::VerifyContent<'_>) -> Option<VerifiedContent> {
    let mut content = verify(node)?;
    let pin = modpkg_ssri::Integrity::parse(node.package["integrity"].as_str()?).ok()?;
    content.check_pin(&pin).ok()?;
    Some(content)
}

fn verified_payload(
    node: &Node,
    path: &Path,
    verify: &super::VerifyContent<'_>,
    nested: Option<&Node>,
) -> Option<()> {
    use modpkg_pacote::extracted::{matches_install, matches_install_with_child};

    let content = pinned_content(node, verify)?;
    if let Some(child) = nested {
        let source = pinned_content(child, verify)?;
        if !matches_install_with_child(content, path, &child.name, source).ok()? {
            return None;
        }
        let dir = path.join("node_modules").join(&child.name);
        let pkg = read_manifest(&dir).ok()?;
        check_supported(&pkg).ok()?;
        if !retained_manifest(child, &pkg) {
            return None;
        }
    } else if !matches_install(content, path).ok()? {
        return None;
    }
    let pkg = read_manifest(path).ok()?;
    check_supported(&pkg).ok()?;
    retained_manifest(node, &pkg).then_some(())
}

fn retained_manifest(node: &Node, pkg: &Value) -> bool {
    plain(pkg)
        && pkg["name"] == node.package_name()
        && pkg["version"] == node.package["version"]
        && production_dependencies(pkg) == production_dependencies(&node.package)
}

fn production_dependencies(pkg: &Value) -> Option<&serde_json::Map<String, Value>> {
    pkg["dependencies"]
        .as_object()
        .filter(|map| !map.is_empty())
}

// Hoisted nodes may be shared through more than one production level.
// The plan requires reachable production flags and unchanged payloads.
// retained_edges checks every outgoing request after all targets are known.
fn hoisted_production(tree: &Tree, node: &Node) -> bool {
    let Some(root) = tree.root() else {
        return false;
    };
    let name = &node.name;
    root.package["dependencies"][name].is_null()
        && root.package["devDependencies"][name].is_null()
        && node.package_name() == *name
        && node.location.strip_prefix("node_modules/") == Some(name.as_str())
        && node.edges_out.len() == production_dependencies(&node.package).map_or(0, |d| d.len())
        && !node.edges_in.is_empty()
        && node.edges_in.iter().all(|(from, key)| {
            let Some(parent) = tree.inventory.get(from) else {
                return false;
            };
            key == name
                && from.strip_prefix("node_modules/") == Some(parent.name.as_str())
                && parent.package_name() == parent.name
                && root.package["devDependencies"][&parent.name].is_null()
                && (root.package["dependencies"][&parent.name].is_null()
                    || root.package["dependencies"][&parent.name]
                        .as_str()
                        .is_some_and(|spec| !spec.starts_with("npm:")))
                && production_dependencies(&parent.package)
                    .is_some_and(|deps| deps.contains_key(name))
                && parent.edges_out.get(name).is_some_and(|edge| {
                    edge.kind == crate::EdgeType::Prod
                        && edge.to.as_deref() == Some(node.location.as_str())
                })
        })
}

fn prod_target<'a>(tree: &'a Tree, node: &Node, name: &str, spec: &Value) -> Option<&'a Node> {
    let edge = node.edges_out.get(name)?;
    let target = tree.inventory.get(edge.to.as_deref()?)?;
    if edge.kind != crate::EdgeType::Prod
        || edge.from != node.location
        || edge.name != name
        || edge.spec != spec.as_str()?
        || edge.spec != edge.raw_spec
        || edge.override_key.is_some()
        || target.name != name
        || edge.spec.starts_with("npm:")
        || !modpkg_node_semver::satisfies(target.package["version"].as_str()?, &edge.spec)
        || !tree.edge_valid(edge)
    {
        return None;
    }
    Some(target)
}

// Never follow a changed request, alias, override or nested resolution here.
fn retained_edges(
    tree: &Tree,
    node: &Node,
    absent: &IndexSet<String>,
    omitted: &IndexSet<String>,
    hoisted: &BTreeSet<&str>,
) -> Option<()> {
    validate_edges(tree, node, absent, omitted, hoisted, false)
}

fn validate_edges(
    tree: &Tree,
    node: &Node,
    absent: &IndexSet<String>,
    omitted: &IndexSet<String>,
    hoisted: &BTreeSet<&str>,
    adding: bool,
) -> Option<()> {
    let root = &tree.root()?.package;
    let stable = |n: &Node| {
        !absent.contains(&n.location)
            && !omitted.contains(&n.location)
            && n.package_name() == n.name
            && (root["dependencies"][&n.name]
                .as_str()
                .is_some_and(|s| !s.starts_with("npm:"))
                || hoisted.contains(n.location.as_str()))
    };
    let deps = production_dependencies(&node.package)?;
    // A dev dependency may be omitted, restored or promoted. Only allow
    // a new production parent when all its own targets are stable.
    let direct_parent = || {
        let (kind, section) = if root["dependencies"][&node.name].is_null() {
            (crate::EdgeType::Dev, "devDependencies")
        } else if adding && absent.contains(&node.location) && !omitted.contains(&node.location) {
            (crate::EdgeType::Prod, "dependencies")
        } else {
            return false;
        };
        root[section][&node.name]
            .as_str()
            .is_some_and(|s| !s.starts_with("npm:"))
            && node.package_name() == node.name
            && matches!(node.edges_in.as_slice(), [(from, key)] if from.is_empty() && key == &node.name)
            && tree
                .root()
                .and_then(|n| n.edges_out.get(&node.name))
                .is_some_and(|edge| {
                    edge.kind == kind
                        && edge.to.as_deref() == Some(node.location.as_str())
                        && edge.override_key.is_none()
                        && edge.raw_spec == edge.spec
                        && tree.edge_valid(edge)
                })
    };
    if deps.len() != node.edges_out.len() || !(stable(node) || direct_parent()) {
        return None;
    }
    for (name, spec) in deps {
        let target = prod_target(tree, node, name, spec)?;
        if target.location.strip_prefix("node_modules/") != Some(name.as_str()) || !stable(target) {
            return None;
        }
    }
    Some(())
}

// Installation names address the directory. An explicit npm alias also
// binds a separate registry identity, which must match the incoming edge,
// locked manifest and subsequently the SRI-verified on-disk manifest.
fn direct_request(node: &Node, request: &str, version: &str, base: &Path) -> bool {
    use modpkg_npm_package_arg::{resolve, Kind};

    let target = node.package_name();
    if !matches!(node.registry_names.as_slice(), [name] if name == target) {
        return false;
    }
    let accepts = |spec: &str| spec == version || modpkg_node_semver::satisfies(version, spec);
    if !request.starts_with("npm:") {
        return target == node.name && accepts(request);
    }
    let Ok(alias) = resolve(Some(&node.name), request, base) else {
        return false;
    };
    alias.kind == Kind::Alias
        && alias.sub_spec.is_some_and(|sub| {
            sub.name.as_deref() == Some(target)
                && matches!(sub.kind, Kind::Version | Kind::Range)
                && sub.fetch_spec.as_deref().is_some_and(accepts)
        })
}

fn plain(pkg: &Value) -> bool {
    // The partial path requires --ignore-scripts and registry archives.
    // Keep all rebuild queues ineligible, but a test or lint command in
    // the verified manifest does not participate in reification.
    let scripts = &pkg["scripts"];
    if !scripts.is_null()
        && !scripts.as_object().is_some_and(|commands| {
            commands.iter().all(|(event, command)| {
                command.is_string()
                    && !matches!(
                        event.as_str(),
                        "preinstall" | "install" | "postinstall" | "prepare"
                    )
            })
        })
    {
        return false;
    }
    // The lock can omit explicit empty maps in the packed manifest.
    // Nonempty production declarations are checked against Arborist below.
    if !pkg["dependencies"].is_null() && !pkg["dependencies"].is_object() {
        return false;
    }
    for field in [
        "optionalDependencies",
        "peerDependencies",
        "peerDependenciesMeta",
    ] {
        let value = &pkg[field];
        if !value.is_null() && !value.as_object().is_some_and(|map| map.is_empty()) {
            return false;
        }
    }
    [
        "bin",
        "bundledDependencies",
        "bundleDependencies",
        "patched",
        "hasInstallScript",
        "inBundle",
        "packageExtensionsApplied",
        "link",
    ]
    .iter()
    .all(|key| pkg[*key].is_null())
}

fn names(path: &Path) -> Option<BTreeSet<String>> {
    path.read_dir()
        .ok()?
        .map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect()
}

// macOS has no O_PATH. Check the leaf without following links before
// opening it, use O_DIRECTORY for parents and never block on a FIFO.
// Check the pinned identity again after opening to reject replacements.
#[cfg(any(test, target_os = "macos"))]
fn readable_pin(parent: &fs::File, name: &str, directory: bool) -> Result<fs::File, Error> {
    use rustix::fs::{openat, statat, AtFlags, FileType};
    let stale = || Error::new("ESTALE", "Incremental entry changed while pinning");
    let before = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| io_error(e.into()))?;
    let mut flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    match (directory, FileType::from_raw_mode(before.st_mode)) {
        (true, FileType::Directory) => flags |= OFlags::DIRECTORY,
        (false, FileType::RegularFile) if before.st_nlink == 1 => {}
        _ => return Err(stale()),
    }
    let file =
        fs::File::from(openat(parent, name, flags, Mode::empty()).map_err(|e| io_error(e.into()))?);
    let after = rustix::fs::fstat(&file).map_err(|e| io_error(e.into()))?;
    if before.st_dev != after.st_dev
        || before.st_ino != after.st_ino
        || before.st_mode != after.st_mode
        || before.st_nlink != after.st_nlink
    {
        return Err(stale());
    }
    Ok(file)
}

#[cfg(target_os = "macos")]
use readable_pin as pin;

// Keep the original descriptors live so a replacement cannot reuse the
// same inode. Never send an unrelated directory to stage cleanup on rollback.
#[cfg(target_os = "linux")]
fn pin(parent: &fs::File, name: &str, directory: bool) -> Result<fs::File, Error> {
    let descriptor =
        rustix::fs::openat(parent, name, OFlags::PATH | OFlags::NOFOLLOW, Mode::empty())
            .map_err(|e| io_error(e.into()))?;
    let file = fs::File::from(descriptor);
    let meta = file.metadata().map_err(io_error)?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(Error::new("ESTALE", "Unexpected incremental entry type"));
    }
    Ok(file)
}

fn same_entry(parent: &fs::File, name: &str, original: &fs::File) -> bool {
    // The original descriptor already prevents inode reuse. Probe the
    // single leaf relative to its pinned parent without opening a second
    // descriptor, even if the leaf has become a link to the original.
    use rustix::fs::{fstat, statat, AtFlags};
    let Ok(pinned) = fstat(original) else {
        return false;
    };
    statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|entry| {
        entry.st_dev == pinned.st_dev
            && entry.st_ino == pinned.st_ino
            && entry.st_mode == pinned.st_mode
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Add,
    Retire,
}

// npm keeps a scope directory when its last child is omitted. Reuse
// only scopes observed and stamped under the live modules directory.
// A real parent is evidenced by a verified child (including a retiring
// one) or by an empty directory receiving a planned addition.
// All other edited scopes must be absent and contain only additions.
fn new_scopes<'a>(
    edits: &BTreeMap<String, Edit>,
    present: impl Iterator<Item = &'a str>,
    unclaimed: &BTreeSet<String>,
) -> Option<BTreeSet<String>> {
    let mut required: BTreeSet<_> = edits
        .keys()
        .filter_map(|name| name.split_once('/').map(|(scope, _)| scope))
        .collect();
    if !required.is_empty() {
        for name in present {
            if let Some((scope, _)) = name.split_once('/') {
                required.remove(scope);
            }
        }
    }
    // Every unclaimed entry must be exactly one of the empty scopes.
    // No unplanned package, directory or empty scope may be retained.
    for entry in unclaimed {
        if !required.remove(entry.as_str()) {
            return None;
        }
    }
    for (name, edit) in edits {
        if *edit == Edit::Retire
            && name
                .split_once('/')
                .is_some_and(|(scope, _)| required.contains(scope))
        {
            return None;
        }
    }
    Some(required.into_iter().map(str::to_owned).collect())
}

// Move a new scope once instead of resolving a new parent between child
// renames. Recheck the exact pinned membership at commit and rollback.
// A foreign child must never be carried back into disposable staging.
fn scope_intact(parent: &fs::File, children: &BTreeMap<String, fs::File>) -> bool {
    let Ok(fd) = rustix::fs::openat(
        parent,
        ".",
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(dir) = rustix::fs::Dir::new(fd) else {
        return false;
    };
    let mut count = 0;
    for entry in dir {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(name) = entry.file_name().to_str() else {
            return false;
        };
        if name == "." || name == ".." {
            continue;
        }
        if !children
            .get(name)
            .is_some_and(|child| same_entry(parent, name, child))
        {
            return false;
        }
        count += 1;
    }
    count == children.len()
}

struct Scope {
    live: fs::File,
    source: Option<fs::File>,
    backup: fs::File,
}

// Bind each parent without following links. No rename, including a
// rollback, resolves an intermediate path component supplied by a package.
fn pin_scopes<'a>(
    edits: &'a BTreeMap<String, Edit>,
    live: &fs::File,
    source: &fs::File,
    backup: &fs::File,
) -> Result<BTreeMap<&'a str, Scope>, Error> {
    let mut parents = BTreeMap::new();
    for (name, &edit) in edits {
        let Some((scope, _)) = name.split_once('/') else {
            continue;
        };
        let parent = match parents.entry(scope) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                rustix::fs::mkdirat(backup, scope, Mode::RWXU).map_err(|e| io_error(e.into()))?;
                entry.insert(Scope {
                    live: pin(live, scope, true)?,
                    source: None,
                    backup: pin(backup, scope, true)?,
                })
            }
        };
        if edit == Edit::Add && parent.source.is_none() {
            parent.source = Some(pin(source, scope, true)?);
        }
    }
    Ok(parents)
}

// Darwin exposes RENAME_EXCL and RENAME_SWAP per volume. Exercise the
// actual operations inside the disposable stage before omitting any
// retained package. Never probe against the live modules directory.
#[cfg(any(test, target_os = "macos"))]
fn probe_volume(stage: &Path) -> Option<()> {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(stage)
        .ok()?;
    let parent = open(
        scratch.path(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let parent = fs::File::from(parent);
    let side = |name: &str| {
        rustix::fs::mkdirat(&parent, name, Mode::RWXU).ok()?;
        let dir = readable_pin(&parent, name, true).ok()?;
        rustix::fs::mkdirat(&dir, "package", Mode::RWXU).ok()?;
        let _lock = rustix::fs::openat(
            &dir,
            LOCK,
            OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .ok()?;
        Some(dir)
    };
    let left = side("left")?;
    let right = side("right")?;
    let package = readable_pin(&left, "package", true).ok()?;
    let existing = readable_pin(&right, "package", true).ok()?;
    let prior = readable_pin(&left, LOCK, false).ok()?;
    let next = readable_pin(&right, LOCK, false).ok()?;
    let exclusive = RenameFlags::NOREPLACE;
    if renameat_with(&left, "package", &right, "package", exclusive)
        != Err(rustix::io::Errno::EXIST)
        || !same_entry(&left, "package", &package)
        || !same_entry(&right, "package", &existing)
    {
        return None;
    }
    renameat_with(&left, "package", &right, "added", exclusive).ok()?;
    renameat_with(&left, LOCK, &left, "parked", exclusive).ok()?;
    renameat_with(&left, "parked", &right, LOCK, RenameFlags::EXCHANGE).ok()?;
    (same_entry(&right, "added", &package)
        && same_entry(&left, "parked", &next)
        && same_entry(&right, LOCK, &prior))
    .then_some(())
}

pub(super) struct Plan {
    launcher: Option<String>,
    // The planner proved that the retiring launcher is the only member
    // of the live .bin directory. Keep that directory, not any other entry.
    last_launcher: bool,
    nested: Option<(String, String)>,
    create: BTreeSet<String>,
    edits: BTreeMap<String, Edit>,
    stamps: BTreeMap<PathBuf, Stamp>,
}

impl Plan {
    pub(super) fn prepare(
        arb: &Arborist,
        tree: &Tree,
        flags: &IndexMap<&str, Flags>,
        inert: &IndexSet<String>,
        verify: &super::VerifyContent<'_>,
        batch_size: usize,
        bin_links: bool,
    ) -> Option<Self> {
        #[cfg(not(target_os = "linux"))]
        let _ = bin_links;
        let root = &tree.root()?.package;
        if arb.frozen_locations.is_some()
            || arb.patch_policy.is_some()
            || arb.global_install
            || arb.extension_run.is_some()
            || !arb.retained_links.is_empty()
            || !root["patchedDependencies"].is_null()
            || !root["packageExtensions"].is_null()
        {
            return None;
        }
        #[cfg(target_os = "linux")]
        if let Some(prune) = bin_links
            .then(|| pure_prune::prepare(arb, tree, flags, inert, verify, batch_size))
            .flatten()
        {
            return Some(prune);
        }
        // Reuse the preflight result while the same immutable tree is borrowed.
        let (mut hoisted, subtree) = match checked_hoists(tree, root) {
            Some(checked) => (checked, None),
            None => {
                let pair = dev_subtree(tree, flags, &arb.path)?;
                (BTreeSet::new(), Some(pair))
            }
        };
        let current = arb.path.join("node_modules");
        let mut stamps = BTreeMap::new();
        stamps.insert(current.clone(), stamp(&current)?);
        let hidden = current.join(LOCK);
        let metadata = hidden.symlink_metadata().ok()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return None;
        }
        stamps.insert(hidden.clone(), metadata_stamp(&metadata));
        let mut entries = installed_packages(&current, Some(&mut stamps))?;
        let mut previous = IndexSet::new();
        if let Some((parent, child)) = subtree {
            let present = entries.contains(&parent.name);
            if !present && inert.is_empty() {
                previous.insert(child.location.clone());
            } else if !present
                || inert.len() != root["devDependencies"].as_object()?.len() + 1
                || !inert.contains(&parent.location)
                || !inert.contains(&child.location)
            {
                return None;
            }
        }
        let mut retained = Vec::new();
        let mut edits = BTreeMap::new();
        let mut new_parents = Vec::new();
        let mut removed = 0;
        for (loc, node) in tree.inventory.iter().filter(|(loc, _)| !loc.is_empty()) {
            if subtree.is_some_and(|(_, child)| child.location == loc) {
                continue;
            }
            let name = &node.name;
            let dev = &root["devDependencies"][name];
            let prod = &root["dependencies"][name];
            let version = node.package["version"].as_str()?;
            let request = match (dev, prod) {
                (Value::String(spec), Value::Null) | (Value::Null, Value::String(spec)) => spec,
                (Value::Null, Value::Null)
                    if entries.contains(name)
                        && !inert.contains(loc)
                        && flags[loc] == Flags::default() =>
                {
                    // A count-only preflight can still encounter a hoist when
                    // root requests overlap or are absent from the lock.
                    if hoisted.insert(node.location.as_str()) && !hoisted_production(tree, node) {
                        return None;
                    }
                    version
                }
                _ => return None,
            };
            if !top_level(name)
                || loc.strip_prefix("node_modules/") != Some(name.as_str())
                || node.target.is_some()
                || !plain(&node.package)
                || !node.package["integrity"].as_str()?.starts_with("sha512-")
                || !node.errors.is_empty()
                || flags[loc].optional
                || !direct_request(node, request, version, &arb.path)
            {
                return None;
            }
            let present = entries.remove(name);
            let omitted = inert.contains(loc);
            if !present {
                if production_dependencies(&node.package).is_some()
                    && subtree.is_none_or(|(parent, _)| parent.location != loc)
                {
                    new_parents.push(node);
                }
                previous.insert(loc.to_owned());
            } else {
                let path = current.join(name);
                let metadata = path.symlink_metadata().ok()?;
                if !metadata.is_dir() {
                    return None;
                }
                stamps.insert(path.clone(), metadata_stamp(&metadata));
                retained.push((node, path));
            }
            if present == omitted {
                // Missing direct dependencies can be added by the ordinary
                // extractor. Only declared dev dependencies can be retired.
                // Both directions share one descriptor and edit budget.
                if (present && dev.is_null()) || edits.len() >= MAX_EDITS {
                    return None;
                }
                let change = if present {
                    removed += 1;
                    Edit::Retire
                } else {
                    Edit::Add
                };
                if edits.insert(name.clone(), change).is_some() {
                    return None;
                }
            }
        }
        if edits.is_empty() || retained.len() <= removed {
            return None;
        }
        if subtree.is_some() {
            let dev = root["devDependencies"].as_object()?;
            let action = if inert.is_empty() {
                Edit::Add
            } else {
                Edit::Retire
            };
            let missing = dev.keys().any(|name| edits.get(name) != Some(&action));
            if edits.len() != dev.len() || missing {
                return None;
            }
        }
        let create = new_scopes(
            &edits,
            retained.iter().map(|(node, _)| node.name.as_str()),
            &entries,
        )?;
        let old: Value = serde_json::from_slice(&fs::read(hidden).ok()?).ok()?;
        if old != tree.hidden_lockfile_for(flags, &previous).ok()? {
            return None;
        }
        for node in new_parents {
            validate_edges(tree, node, &previous, inert, &hoisted, true)?;
        }
        let child_of = |node: &Node| {
            let (parent, child) = subtree?;
            (parent.location == node.location).then_some(child)
        };
        for (node, path) in &retained {
            let child = child_of(node);
            if child.is_none() && production_dependencies(&node.package).is_some() {
                retained_edges(tree, node, &previous, inert, &hoisted)?;
            }
            record_payload(path, &mut stamps, child.map(|n| n.name.as_str()))?;
        }
        // Keep matching read-only and drain every worker before publication
        // or the ordinary staging path. An unverifiable file requires a
        // fresh extraction, just like an unavailable registry snapshot.
        let mut scheduler = super::scheduler::Scheduler::verification(batch_size);
        for batch in retained.chunks(batch_size) {
            let checked = scheduler.run(batch, &|node, path| {
                verified_payload(node, path, verify, child_of(node))
                    .ok_or_else(|| Error::new("ESTALE", &node.location))
            });
            if checked.iter().any(Result::is_err) {
                return None;
            }
        }
        Some(Self {
            launcher: None,
            last_launcher: false,
            nested: subtree.map(|(parent, child)| (parent.name.clone(), child.name.clone())),
            create,
            edits,
            stamps,
        })
    }

    #[cfg(any(test, target_os = "macos"))]
    pub(super) fn supported(&self, current: &Path, stage: &Path) -> bool {
        let Some(project) = current.parent() else {
            return false;
        };
        let Ok(metadata) = project.symlink_metadata() else {
            return false;
        };
        let device = metadata.dev();
        let local = |dir: &Path| {
            dir.symlink_metadata()
                .is_ok_and(|m| m.is_dir() && m.dev() == device)
        };
        if !metadata.is_dir()
            || !local(stage)
            || !local(current)
            || self.stamps.values().any(|stamp| stamp.0 != device)
        {
            return false;
        }
        // A differently spelled existing name can still resolve on a
        // case-insensitive or Unicode-normalizing filesystem.
        let absent = |name: &str| {
            current
                .join(name)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        };
        self.create.iter().all(|scope| absent(scope))
            && self
                .edits
                .iter()
                .all(|(name, edit)| *edit != Edit::Add || absent(name))
            && probe_volume(stage).is_some()
    }

    pub(super) fn retains(&self, location: &str) -> bool {
        location.strip_prefix("node_modules/").is_some_and(|name| {
            // The rename publishes the entire top-level package as one unit.
            let owner = name.split("/node_modules/").next().unwrap();
            !self.edits.contains_key(owner)
        })
    }

    pub(super) fn publish(
        self,
        current: &Path,
        staged: &Path,
        finish: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut expected = BTreeSet::new();
        for (name, edit) in &self.edits {
            if !top_level(name)
                && !(self.launcher.as_ref() == Some(name)
                    && *edit == Edit::Retire
                    && name.strip_prefix(".bin/").is_some_and(valid_part))
            {
                return Err(Error::new("ESTALE", "Invalid incremental package name"));
            }
            if *edit == Edit::Add {
                expected.insert(name.clone());
            }
        }
        let stale = || Error::new("ESTALE", "Incremental installation changed during staging");
        let directory = |path: &Path| {
            open(
                path,
                OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY,
                Mode::empty(),
            )
            .map(fs::File::from)
            .map_err(|e| io_error(e.into()))
        };
        if self.last_launcher
            && (self.launcher.is_none()
                || self.nested.is_some()
                || !self.create.is_empty()
                || self.edits.len() != 2
                || self.edits.values().any(|edit| *edit != Edit::Retire))
        {
            return Err(stale());
        }
        let live = directory(current)?;
        let source = directory(staged)?;
        let next = pin(&source, LOCK, false)?;
        let prior = pin(&live, LOCK, false)?;
        // Keep retired data outside the ordinary stage. A failed rollback
        // must never allow the stage destructor to delete the previous tree.
        let saved = tempfile::Builder::new()
            .prefix(".modpkg-restore-")
            .tempdir_in(current.parent().ok_or_else(stale)?)
            .map_err(io_error)?;
        let backup = directory(saved.path())?;
        let mut edits = self.edits;
        let mut fresh = BTreeMap::new();
        for scope in self.create {
            let parent = pin(&source, &scope, true)?;
            let mut children = BTreeMap::new();
            for (name, edit) in &edits {
                if let Some((prefix, leaf)) = name.split_once('/') {
                    if prefix == scope {
                        if *edit != Edit::Add {
                            return Err(stale());
                        }
                        children.insert(leaf.to_owned(), pin(&parent, leaf, true)?);
                    }
                }
            }
            if children.is_empty() || !scope_intact(&parent, &children) {
                return Err(stale());
            }
            for leaf in children.keys() {
                edits.remove(&format!("{scope}/{leaf}"));
            }
            edits.insert(scope.clone(), Edit::Add);
            fresh.insert(scope, (parent, children));
        }
        // The parent is a single publication unit. Pin the nested directory
        // and its only child before the first move, including for rollback.
        let nested = if let Some((name, child)) = self.nested {
            let action = edits.get(&name).ok_or_else(stale)?;
            let incompatible = edits
                .iter()
                .any(|(key, edit)| key.contains('/') || edit != action);
            if !fresh.is_empty() || edits.len() > MAX_EDITS || incompatible {
                return Err(stale());
            }
            let from = match action {
                Edit::Add => &source,
                Edit::Retire => &live,
            };
            let parent = pin(from, &name, true)?;
            let modules = pin(&parent, "node_modules", true)?;
            let leaf = pin(&modules, &child, true)?;
            Some((name, parent, modules, BTreeMap::from([(child, leaf)])))
        } else {
            None
        };
        let scopes = pin_scopes(&edits, &live, &source, &backup)?;
        let complete = |dir: &fs::File, name: &str| {
            if let Some((owner, parent, modules, children)) = &nested {
                if owner == name {
                    return same_entry(dir, name, parent)
                        && same_entry(parent, "node_modules", modules)
                        && scope_intact(modules, children);
                }
            }
            fresh.get(name).is_none_or(|(parent, children)| {
                same_entry(dir, name, parent) && scope_intact(parent, children)
            })
        };
        let anchored = |scope: Option<(&str, &Scope)>| {
            scope.is_none_or(|(name, parent)| {
                same_entry(&live, name, &parent.live)
                    && same_entry(&backup, name, &parent.backup)
                    && parent
                        .source
                        .as_ref()
                        .is_none_or(|dir| same_entry(&source, name, dir))
            })
        };
        let intact = || {
            scopes
                .iter()
                .all(|(&name, parent)| anchored(Some((name, parent))))
        };
        // Pin every source before the first rename, including staged
        // additions and any existing dev packages about to be retired.
        let packages = edits
            .iter()
            .map(|(name, &edit)| {
                let (leaf, from, to, anchor) = match name.split_once('/') {
                    Some((scope, leaf)) => {
                        let parent = &scopes[scope];
                        let (from, to) = match edit {
                            Edit::Add => (parent.source.as_ref().ok_or_else(stale)?, &parent.live),
                            Edit::Retire => (&parent.live, &parent.backup),
                        };
                        (leaf, from, to, Some((scope, parent)))
                    }
                    None => match edit {
                        Edit::Add => (name.as_str(), &source, &live, None),
                        Edit::Retire => (name.as_str(), &live, &backup, None),
                    },
                };
                #[cfg(target_os = "linux")]
                if self.launcher.as_ref() == Some(name) {
                    let descriptor = rustix::fs::openat(
                        from,
                        leaf,
                        OFlags::PATH | OFlags::NOFOLLOW,
                        Mode::empty(),
                    )
                    .map_err(|e| io_error(e.into()))?;
                    let file = fs::File::from(descriptor);
                    let md = file.metadata().map_err(io_error)?;
                    if !md.is_symlink() || md.nlink() != 1 {
                        return Err(stale());
                    }
                    return Ok((leaf, from, to, anchor, file));
                }
                pin(from, leaf, true).map(|file| (leaf, from, to, anchor, file))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        // A last-launcher plan must continue to describe the entire .bin
        // scope. Bind the owned link to the pinned live/backup parents and
        // never treat an extra or redirected entry as a retiring package.
        let last_bin = if self.last_launcher {
            let leaf = self
                .launcher
                .as_deref()
                .and_then(|name| name.strip_prefix(".bin/"))
                .ok_or_else(stale)?;
            let parent = scopes.get(".bin").ok_or_else(stale)?;
            let (_, _, _, _, file) = packages
                .iter()
                .find(|p| p.0 == leaf && p.3.is_some_and(|(name, _)| name == ".bin"))
                .ok_or_else(stale)?;
            Some((
                parent,
                BTreeMap::from([(leaf.to_owned(), file.try_clone().map_err(io_error)?)]),
            ))
        } else {
            None
        };
        let last_bin_backup_intact = |retired| {
            last_bin.as_ref().is_none_or(|(parent, expected)| {
                let empty = BTreeMap::new();
                same_entry(&backup, ".bin", &parent.backup)
                    && scope_intact(&parent.backup, if retired { expected } else { &empty })
            })
        };
        let last_bin_intact = |retired| {
            last_bin.as_ref().is_none_or(|(parent, expected)| {
                let empty = BTreeMap::new();
                same_entry(&live, ".bin", &parent.live)
                    && scope_intact(&parent.live, if retired { &empty } else { expected })
                    && last_bin_backup_intact(retired)
            })
        };
        let nested_intact =
            || nested.is_none() || packages.iter().all(|&(n, _, to, _, _)| complete(to, n));
        // A normal incremental install creates an empty .bin in its private stage
        // when the live root has one. The verified prune retains the live directory.
        // Never discard an actual staged launcher or a redirected directory.
        if self.launcher.is_some() {
            let path = staged.join(".bin");
            if path.symlink_metadata().is_ok_and(|md| md.is_dir())
                && names(&path).is_some_and(|ns| ns.is_empty())
            {
                expected.insert(".bin".to_owned());
            }
        }
        // If a foreign entry already appeared in the private backup scope,
        // do not let TempDir cleanup discard it even before the first move.
        if !last_bin_backup_intact(false) {
            return Err(Error::new(
                "ESTALE",
                format!(
                    "Unexpected incremental launcher backup. Recovery directory: {}",
                    saved.keep().display()
                ),
            ));
        }
        if installed_packages(staged, None).as_ref() != Some(&expected)
            || !intact()
            || !last_bin_intact(false)
            || self
                .stamps
                .iter()
                .any(|(path, old)| stamp(path).as_ref() != Some(old))
        {
            return Err(stale());
        }
        let exclusive = RenameFlags::NOREPLACE;
        renameat_with(&source, LOCK, &backup, LOCK, exclusive).map_err(|e| io_error(e.into()))?;
        let exchange = || renameat_with(&backup, LOCK, &live, LOCK, RenameFlags::EXCHANGE);
        let mut moved = 0;
        let mut committed = false;
        let mut last_retired = false;
        let result = (|| {
            for (index, &(name, from, to, anchor, ref package)) in packages.iter().enumerate() {
                if !anchored(anchor)
                    || !same_entry(from, name, package)
                    || !complete(from, name)
                    || !last_bin_intact(last_retired)
                {
                    return Err(stale());
                }
                renameat_with(from, name, to, name, exclusive).map_err(|e| io_error(e.into()))?;
                moved = index + 1;
                if self.last_launcher && anchor.is_some_and(|(scope, _)| scope == ".bin") {
                    last_retired = true;
                }
                if !last_bin_intact(last_retired) {
                    return Err(stale());
                }
            }
            if !intact()
                || !fresh.keys().all(|name| complete(&live, name))
                || !nested_intact()
                || (self.last_launcher && !last_retired)
                || !last_bin_intact(last_retired)
                || !same_entry(&live, LOCK, &prior)
                || !same_entry(&backup, LOCK, &next)
            {
                return Err(stale());
            }
            exchange().map_err(|e| io_error(e.into()))?;
            committed = true;
            finish()?;
            if !nested_intact() || !last_bin_intact(last_retired) {
                return Err(stale());
            }
            Ok(())
        })();
        if let Err(cause) = result {
            let lock_error = committed
                && (!same_entry(&live, LOCK, &next)
                    || !same_entry(&backup, LOCK, &prior)
                    || exchange().is_err());
            // Continue restoring earlier moves after a later conflict.
            let mut package_error = !intact();
            for &(name, from, to, anchor, ref package) in packages[..moved].iter().rev() {
                if !anchored(anchor)
                    || !same_entry(to, name, package)
                    || !complete(to, name)
                    || renameat_with(to, name, from, name, exclusive).is_err()
                {
                    package_error = true;
                }
            }
            // Restore every owned move even when foreign data appeared. Do
            // not certify restoration of the last-launcher scope unless its
            // exact original membership and empty backup are re-established.
            package_error |= !last_bin_intact(false);
            if lock_error || package_error {
                return Err(Error::new(
                    "EREIFYROLLBACK",
                    format!(
                        "Failed to restore incremental installation. Recovery directory: {}. Cause: {}",
                        saved.keep().display(),
                        cause
                    ),
                ));
            }
            return Err(cause);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_alias_requires_the_target_manifest_even_after_byte_verification() {
        let expected = serde_json::json!({"name":"registry-target","version":"1.0.0"});
        let node = Node::new("node_modules/local-alias", expected.clone()).unwrap();
        assert!(retained_manifest(&node, &expected));
        for (field, value) in [
            ("name", serde_json::json!("local-alias")),
            ("name", serde_json::json!("other-target")),
            ("name", Value::Null),
            ("version", serde_json::json!("1.0.1")),
            ("version", Value::Null),
            ("bin", serde_json::json!({"command":"bin.js"})),
            ("scripts", serde_json::json!({"postinstall":"unused"})),
            ("dependencies", serde_json::json!({"child":"1"})),
        ] {
            let mut pkg = expected.clone();
            pkg[field] = value;
            assert!(!retained_manifest(&node, &pkg), "{pkg}");
        }
    }

    fn shared_tree(request: &str, target: &str, section: &str) -> Tree {
        let mut root = serde_json::json!({"name":"fixture","dependencies":{"parent":"1"}});
        root[section]["leaf"] = target.into();
        let lock = crate::Shrinkwrap::from_json(serde_json::json!({
            "lockfileVersion":3, "packages":{
                "":root,
                "node_modules/parent":{"version":"1.0.0","dependencies":{"leaf":request}},
                "node_modules/leaf":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    }

    #[test]
    fn direct_request_bound_counts_scopes_and_aliases_but_not_nested_copies() {
        use std::os::unix::fs::PermissionsExt;

        let root = serde_json::json!({
            "dependencies":{"@scope/parent":"1","leaf":"npm:other@1"},
            "devDependencies":{"tools":"2"},
            "peerDependencies":{"peer":"1"},
            "optionalDependencies":{"extra":"1"}
        });
        let mut data = serde_json::json!({
            "lockfileVersion":3, "packages":{
                "":root,
                "node_modules/@scope/parent":{"version":"1.0.0","dependencies":{"leaf":"2"}},
                "node_modules/@scope/parent/node_modules/leaf":{"version":"2.0.0"},
                "node_modules/leaf":{"name":"other","version":"1.0.0"},
                "node_modules/tools":{"version":"2.0.0"}
            }
        });
        let load = |data| {
            let lock = crate::Shrinkwrap::from_json(data).unwrap();
            Arborist::load_from_shrinkwrap(lock, None).unwrap()
        };
        let tree = load(data.clone());
        assert!(checked_hoists(&tree, &tree.root().unwrap().package).is_none());
        let mut masked = data.clone();
        masked["packages"][""]["dependencies"]["missing"] = "1".into();
        let masked = load(masked);
        assert!(masked.inventory.repeated_install_names());
        assert!(checked_hoists(&masked, &masked.root().unwrap().package).is_none());
        data["packages"]
            .as_object_mut()
            .unwrap()
            .remove("node_modules/@scope/parent/node_modules/leaf");
        // The root shares the alias's directory name. packageName is
        // different, and no second installed copy remains.
        data["packages"][""]["name"] = "leaf".into();
        let flat = load(data);
        assert!(!flat.inventory.repeated_install_names());
        assert!(checked_hoists(&flat, &flat.root().unwrap().package)
            .unwrap()
            .is_empty());

        // The Linux syscall probe compares the same on-disk inventory.
        // The flat control scans it before rejecting incomplete metadata.
        // The nested graph must reject the plan before reading any scope.
        let tmp = tempfile::tempdir().unwrap();
        for (label, graph) in [
            ("flat-control", &flat),
            ("nested-plan", &tree),
            ("masked-plan", &masked),
        ] {
            let root = tmp.path().join(label);
            let modules = root.join("node_modules");
            fs::create_dir_all(&modules).unwrap();
            fs::write(modules.join(LOCK), "{}").unwrap();
            let scopes: Vec<_> = (0..16).map(|i| modules.join(format!("@s{i}"))).collect();
            for scope in &scopes {
                fs::create_dir(scope).unwrap();
                fs::set_permissions(scope, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let arb = Arborist::new(&root);
            let flags = graph.calc_dep_flags(Flags::default());
            let plan = Plan::prepare(&arb, graph, &flags, &IndexSet::new(), &|_| None, 1, true);
            assert!(plan.is_none());
            // Avoid directory enumeration by TempDir cleanup in either case.
            for scope in scopes {
                fs::remove_dir(scope).unwrap();
            }
            fs::remove_file(modules.join(LOCK)).unwrap();
            fs::remove_dir(modules).unwrap();
        }
    }

    #[test]
    fn interrupted_nested_update_restores_parent_both_leaf_versions_and_hidden_lock() {
        use crate::{signal_handling::ReifyStep, ReifyOptions};
        use serde_json::json;

        const NESTED: &str = "node_modules/parent/node_modules/leaf";
        const INITIAL: &str = "sha1-98pqIdJ461zmRhGq29t37xUR090=";
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let project = json!({"name":"proj","dependencies":{"parent":"1","leaf":"1"}});
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        let install = |arb: Arborist, version: &str, integrity: &str| {
            // The parent and its request stay fixed. Only the nested resolution
            // changes, and the root's incompatible leaf must remain independent.
            let lock = crate::Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":project,
                    "node_modules/parent":{
                        "version":"1.0.0","dependencies":{"leaf":"2"},
                        "resolved":"https://registry.npmjs.org/parent/-/parent-1.0.0.tgz",
                        "integrity":"sha1-2P050LvdLc8yLYsROQpMWCWxFJU="
                    },
                    "node_modules/leaf":{
                        "version":"1.0.0",
                        "resolved":"https://registry.npmjs.org/leaf/-/leaf-1.0.0.tgz",
                        "integrity":"sha1-mHmCQXSO+syyMDhkN7eHOkePW9Q="
                    },
                    (NESTED):{
                        "version":version,
                        "resolved":format!("https://registry.npmjs.org/leaf/-/leaf-{version}.tgz"),
                        "integrity":integrity
                    }
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            arb.reify_parallel_verified(
                Some(tree),
                ReifyOptions {
                    ignore_scripts: true,
                    ..Default::default()
                },
                1,
                |node, dest, _| {
                    let mut pkg = node.package.clone();
                    pkg["name"] = node.package_name().into();
                    fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
                    Ok(())
                },
                |_| panic!("nested trees must bypass flat payload verification"),
                |_| panic!("all packages are pinned"),
            )
        };
        install(Arborist::new(root), "2.0.0", INITIAL).unwrap();
        let snapshot = || {
            [
                "node_modules/parent/package.json",
                "node_modules/leaf/package.json",
                "node_modules/parent/node_modules/leaf/package.json",
                "node_modules/.package-lock.json",
            ]
            .map(|path| {
                let file = root.join(path);
                (file.metadata().unwrap().ino(), fs::read(file).unwrap())
            })
        };
        let before = snapshot();
        let hidden = root.join("node_modules/.package-lock.json");
        let nested = root.join(NESTED).join("package.json");
        let check_version = move |version: &str| {
            let lock: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
            let pkg: Value = serde_json::from_slice(&fs::read(&nested).unwrap()).unwrap();
            assert_eq!(lock["packages"][NESTED]["version"], version);
            assert_eq!(pkg["version"], version);
        };
        check_version("2.0.0");
        let interrupt = check_version.clone();
        let arb = Arborist::new(root).with_reify_checkpoint(move |step| {
            if step == ReifyStep::Build {
                // Publication has happened, but the old tree is still recoverable.
                interrupt("2.1.0");
                return Some("SIGINT");
            }
            None
        });
        let update = |arb| install(arb, "2.1.0", "sha1-0TJbsYa9gzAyReUE98bs6ufxnkQ=");
        assert_eq!(update(arb).unwrap_err().code, "SIGINT");
        assert_eq!(snapshot(), before);
        let (_, reused) = update(Arborist::new(root)).unwrap();
        assert!(!reused);
        check_version("2.1.0");
    }

    #[test]
    fn multiple_hoisted_leaves_require_direct_production_parents() {
        for (section, fits) in [("dependencies", true), ("devDependencies", false)] {
            let lock = crate::Shrinkwrap::from_json(serde_json::json!({
                "lockfileVersion":3, "packages":{
                    "":{"name":"fixture",(section):{"parent":"1"}},
                    "node_modules/parent":{"version":"1.0.0","dependencies":{"leaf":"1","@s/other":"1"}},
                    "node_modules/leaf":{"version":"1.0.0"},
                    "node_modules/@s/other":{"version":"1.0.0"}
                }
            })).unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            assert_eq!(
                checked_hoists(&tree, &tree.root().unwrap().package).is_some(),
                fits
            );
        }
    }

    #[test]
    fn transitive_hoists_require_stable_resolved_edges_and_reachable_nodes() {
        for reachable in [true, false] {
            let request = if reachable {
                serde_json::json!({"middle":"1"})
            } else {
                serde_json::json!({})
            };
            let lock = crate::Shrinkwrap::from_json(serde_json::json!({
                "lockfileVersion":3,"packages":{
                    "":{"name":"fixture","dependencies":{"parent":"1"}},
                    "node_modules/parent":{"version":"1.0.0","dependencies":request},
                    "node_modules/middle":{"version":"1.0.0","dependencies":{"leaf":"^1"}},
                    "node_modules/leaf":{"version":"1.0.0","dependencies":{"middle":"^1"}}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let flags = tree.calc_dep_flags(Flags::default());
            let names = BTreeSet::from(["node_modules/middle", "node_modules/leaf"]);
            let absent = IndexSet::new();
            for name in &names {
                let node = tree.inventory.get(name).unwrap();
                assert!(hoisted_production(&tree, node));
                assert_eq!(flags[*name] == Flags::default(), reachable);
                assert!(retained_edges(&tree, node, &absent, &absent, &names).is_some());
                let changed = IndexSet::from([name.to_string()]);
                assert!(retained_edges(&tree, node, &changed, &absent, &names).is_none());
            }
        }
    }

    #[test]
    fn count_only_preflight_does_not_certify_unexamined_hoists() {
        let tree = shared_tree("^1", "1", "other");
        let mut root = tree.root().unwrap().package.clone();
        let normal = checked_hoists(&tree, &root).unwrap();
        assert_eq!(normal, BTreeSet::from(["node_modules/leaf"]));
        root["dependencies"]["missing"] = "1".into();
        assert!(checked_hoists(&tree, &root).unwrap().is_empty());
    }

    #[test]
    fn only_hoisted_leaves_with_direct_production_parents_are_retained() {
        let tree = shared_tree("^1", "1", "other");
        let parent = tree.inventory.get("node_modules/parent").unwrap();
        let leaf = tree.inventory.get("node_modules/leaf").unwrap();
        assert!(hoisted_production(&tree, leaf));
        let allowed = checked_hoists(&tree, &tree.root().unwrap().package).unwrap();
        assert_eq!(allowed, BTreeSet::from([leaf.location.as_str()]));
        let none = IndexSet::new();
        assert!(retained_edges(&tree, parent, &none, &none, &allowed).is_some());
        for name in ["parent", "leaf"] {
            let changed = IndexSet::from([format!("node_modules/{name}")]);
            assert!(retained_edges(&tree, parent, &changed, &none, &allowed).is_none());
            assert!(retained_edges(&tree, parent, &none, &changed, &allowed).is_none());
        }
        let mut invalid = leaf.clone();
        invalid
            .edges_in
            .push(("node_modules/orphan".into(), "leaf".into()));
        assert!(!hoisted_production(&tree, &invalid));
        invalid.edges_in.clear();
        assert!(!hoisted_production(&tree, &invalid));
        let mut nested = leaf.clone();
        nested.location = "node_modules/parent/node_modules/leaf".into();
        assert!(!hoisted_production(&tree, &nested));
    }

    #[test]
    fn nested_restore_requires_one_conflicting_dev_leaf() {
        let lock = crate::Shrinkwrap::from_json(serde_json::json!({
            "lockfileVersion":3, "packages":{
                "":{"devDependencies":{"extra":"1","tool":"1"},"dependencies":{"leaf":"1"}},
                "node_modules/extra":{"version":"1.0.0","dev":true},
                "node_modules/tool":{"version":"1.0.0","dev":true,"dependencies":{"leaf":"2"}},
                "node_modules/leaf":{"version":"1.0.0"},
                "node_modules/tool/node_modules/leaf":{
                    "version":"2.0.0","dev":true,"integrity":"sha512-fixture",
                    "resolved":"https://registry.npmjs.org/leaf/-/leaf-2.0.0.tgz"
                }
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let nested = "node_modules/tool/node_modules/leaf";
        let accepts = |tree: &Tree| {
            let flags = tree.calc_dep_flags(Flags::default());
            dev_subtree(tree, &flags, Path::new(".")).is_some()
        };
        tree.carry_registry_names();
        assert!(accepts(&tree));
        let extra = "node_modules/extra";
        tree.inventory.nodes[extra].package["dependencies"] = serde_json::json!({"absent":"1"});
        assert!(!accepts(&tree));
        tree.inventory.nodes[extra].package["dependencies"] = Value::Null;
        assert!(accepts(&tree));
        tree.inventory.nodes[nested].package["hasInstallScript"] = true.into();
        assert!(!accepts(&tree));
        tree.inventory.nodes[nested].package["hasInstallScript"] = Value::Null;
        tree.inventory.nodes[nested].package["version"] = "1.0.0".into();
        assert!(!accepts(&tree));
    }

    #[test]
    fn nested_batch_accepts_a_second_parent_only_with_stable_edges() {
        let lock = crate::Shrinkwrap::from_json(serde_json::json!({
            "lockfileVersion":3, "packages":{
                "":{"devDependencies":{"shared":"1","tool":"1"},"dependencies":{"leaf":"1"}},
                "node_modules/shared":{"version":"1.0.0","dev":true,"dependencies":{"leaf":"1"}},
                "node_modules/tool":{"version":"1.0.0","dev":true,"dependencies":{"leaf":"2"}},
                "node_modules/leaf":{"version":"1.0.0"},
                "node_modules/tool/node_modules/leaf":{
                    "version":"2.0.0","dev":true,"integrity":"sha512-fixture",
                    "resolved":"https://registry.npmjs.org/leaf/-/leaf-2.0.0.tgz"
                }
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.carry_registry_names();
        let accepts = |tree: &Tree| {
            let flags = tree.calc_dep_flags(Flags::default());
            dev_subtree(tree, &flags, Path::new(".")).is_some()
        };
        assert!(accepts(&tree));
        let shared = &mut tree.inventory.nodes["node_modules/shared"];
        shared.package["dependencies"]["leaf"] = "2".into();
        assert!(!accepts(&tree));
    }

    #[test]
    fn conflicting_parent_can_also_request_a_stable_production_dependency() {
        let lock = crate::Shrinkwrap::from_json(serde_json::json!({
            "lockfileVersion":3, "packages":{
                "":{"devDependencies":{"tool":"1"},"dependencies":{"leaf":"1","shared":"1"}},
                "node_modules/shared":{"version":"1.0.0"},
                "node_modules/tool":{"version":"1.0.0","dev":true,"dependencies":{"leaf":"2","shared":"1"}},
                "node_modules/leaf":{"version":"1.0.0"},
                "node_modules/tool/node_modules/leaf":{
                    "version":"2.0.0","dev":true,"integrity":"sha512-fixture",
                    "resolved":"https://registry.npmjs.org/leaf/-/leaf-2.0.0.tgz"
                }
            }
        }))
        .unwrap();
        let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        tree.carry_registry_names();
        let accepts = |tree: &Tree| {
            let flags = tree.calc_dep_flags(Flags::default());
            dev_subtree(tree, &flags, Path::new(".")).is_some()
        };
        assert!(accepts(&tree));
        let tool = &mut tree.inventory.nodes["node_modules/tool"];
        tool.package["dependencies"]["shared"] = "2".into();
        assert!(!accepts(&tree));
    }

    #[test]
    fn dev_parent_requires_stable_production_targets() {
        let lock = crate::Shrinkwrap::from_json(serde_json::json!({
            "lockfileVersion":3, "packages":{
                "":{"devDependencies":{"tool":"1"},"dependencies":{"leaf":"1"}},
                "node_modules/tool":{"version":"1.0.0","dev":true,"dependencies":{"leaf":"^1"}},
                "node_modules/leaf":{"version":"1.0.0"}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let node = tree.inventory.get("node_modules/tool").unwrap();
        let none = IndexSet::new();
        let tool = IndexSet::from([node.location.clone()]);
        let leaf = IndexSet::from([String::from("node_modules/leaf")]);
        let check =
            |n: &Node, absent, omitted| retained_edges(&tree, n, absent, omitted, &BTreeSet::new());
        assert!(check(node, &tool, &none).is_some());
        assert!(check(node, &none, &tool).is_some());
        assert!(check(node, &leaf, &tool).is_none());
        assert!(check(node, &tool, &leaf).is_none());
        let mut shared = node.clone();
        shared
            .edges_in
            .push(("node_modules/other".into(), "tool".into()));
        assert!(check(&shared, &none, &tool).is_none());
    }

    #[test]
    fn retained_production_edges_require_two_unchanged_direct_endpoints() {
        let tree = shared_tree("^1", "1", "dependencies");
        let node = tree.inventory.get("node_modules/parent").unwrap();
        let none = IndexSet::new();
        assert!(retained_edges(&tree, node, &none, &none, &BTreeSet::new()).is_some());
        for name in ["parent", "leaf"] {
            let changed = IndexSet::from([format!("node_modules/{name}")]);
            assert!(retained_edges(&tree, node, &changed, &none, &BTreeSet::new()).is_none());
            assert!(retained_edges(&tree, node, &none, &changed, &BTreeSet::new()).is_none());
        }
        let mut manifest =
            serde_json::json!({"name":"parent", "version":"1.0.0","dependencies":{"leaf":"^1"}});
        assert!(retained_manifest(node, &manifest));
        for dependencies in [
            serde_json::json!({"leaf":"1"}),
            serde_json::json!({"other":"^1"}),
            Value::Null,
        ] {
            manifest["dependencies"] = dependencies;
            assert!(!retained_manifest(node, &manifest));
        }
    }

    #[test]
    fn retained_edges_exclude_aliases_dev_targets_invalid_ranges_and_redirects() {
        for (spec, target, section) in [
            ("npm:leaf@1", "1", "dependencies"),
            ("1", "npm:leaf@1", "dependencies"),
            ("1", "1", "devDependencies"),
            ("2", "1", "dependencies"),
        ] {
            let tree = shared_tree(spec, target, section);
            let node = tree.inventory.get("node_modules/parent").unwrap();
            assert!(
                retained_edges(
                    &tree,
                    node,
                    &IndexSet::new(),
                    &IndexSet::new(),
                    &BTreeSet::new()
                )
                .is_none(),
                "{spec} {target} {section}"
            );
        }
        let tree = shared_tree("1", "1", "dependencies");
        let mut parent = tree.inventory.get("node_modules/parent").unwrap().clone();
        for destination in [
            None,
            Some("node_modules/parent".into()),
            Some("node_modules/parent/node_modules/leaf".into()),
        ] {
            parent.edges_out["leaf"].to = destination;
            assert!(retained_edges(
                &tree,
                &parent,
                &IndexSet::new(),
                &IndexSet::new(),
                &BTreeSet::new()
            )
            .is_none());
        }
    }

    #[test]
    fn empty_dependency_maps_do_not_add_edges() {
        let mut manifest = serde_json::json!({"name":"leaf","version":"1.0.0"});
        let node = Node::new("node_modules/leaf", manifest.clone()).unwrap();
        for field in [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
        ] {
            manifest[field] = serde_json::json!({});
            assert!(retained_manifest(&node, &manifest));
            for value in [
                serde_json::json!({"child": "1"}),
                serde_json::json!({"child": {"optional":true}}),
                serde_json::json!([]),
                serde_json::json!(false),
                serde_json::json!(""),
            ] {
                let mut other = manifest.clone();
                other[field] = value;
                assert!(!retained_manifest(&node, &other), "{other}");
            }
        }
    }

    #[test]
    fn verified_command_metadata_cannot_enable_rebuild_hooks() {
        let mut pkg = serde_json::json!({
            "name": "tool",
            "version": "1.0.0",
            "scripts": {"test": "node test.js", "lint": "eslint ."}
        });
        let node = Node::new("node_modules/tool", pkg.clone()).unwrap();
        assert!(retained_manifest(&node, &pkg));
        for event in ["preinstall", "install", "postinstall", "prepare"] {
            let mut hook = pkg.clone();
            hook["scripts"][event] = "node hook.js".into();
            assert!(!retained_manifest(&node, &hook));
        }
        pkg["hasInstallScript"] = true.into();
        assert!(!retained_manifest(&node, &pkg));
        pkg["hasInstallScript"] = Value::Null;
        for malformed in [serde_json::json!({"test": true}), serde_json::json!([])] {
            pkg["scripts"] = malformed;
            assert!(!retained_manifest(&node, &pkg));
        }
    }

    #[test]
    fn direct_aliases_require_one_matching_registry_identity_and_version() {
        let mut node = Node::new(
            "node_modules/@local/alias",
            serde_json::json!({"name":"@registry/target","version":"1.0.0"}),
        )
        .unwrap();
        let accepts =
            |node: &Node, request: &str| direct_request(node, request, "1.0.0", Path::new("."));
        let selector = "npm:@registry/target@^1.0.0";
        assert!(!accepts(&node, selector));
        node.registry_names = vec!["@registry/target".into()];
        assert!(accepts(&node, selector));
        assert!(accepts(&node, "npm:@registry/target@1.0.0"));
        for wrong in [
            "^1",
            "npm:@registry/other@1",
            "npm:@registry/target@2",
            "npm:@registry/target@latest",
            "npm:@registry/target@file:../local",
            "npm:nested@npm:@registry/target@1",
        ] {
            assert!(!accepts(&node, wrong), "{wrong}");
        }
        node.registry_names.push("other".into());
        assert!(!accepts(&node, selector));
        node.registry_names = vec!["@local/alias".into()];
        assert!(!accepts(&node, selector));
        node.package["name"] = Value::String("@local/alias".into());
        assert!(!accepts(&node, selector));
        assert!(accepts(&node, "^1.0.0"));
    }

    #[test]
    fn interrupted_dev_batch_restores_flat_leaf_subtree_and_lock() {
        for adding in [false, true] {
            let (_root, current, staged, mut plan) = pair(adding);
            plan.nested = Some(("development".into(), "leaf".into()));
            let source = if adding { &staged } else { &current };
            let nested = "development/node_modules/leaf";
            fs::create_dir_all(source.join(nested)).unwrap();
            fs::write(source.join(nested).join("asset"), "child").unwrap();
            let paths = [
                current.join(LOCK),
                source.join("development/asset"),
                source.join(nested).join("asset"),
                source.join("second/asset"),
            ];
            let snapshot = || {
                paths
                    .each_ref()
                    .map(|path| (path.metadata().unwrap().ino(), fs::read(path).unwrap()))
            };
            let before = snapshot();
            let result = plan.publish(&current, &staged, || {
                assert_eq!(current.join(nested).exists(), adding);
                assert_eq!(current.join("second").exists(), adding);
                assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
                Err(Error::new("EINTR", "interrupted dev batch"))
            });
            assert_eq!(result.unwrap_err().code, "EINTR");
            assert_eq!(snapshot(), before);
            assert_eq!(current.join(nested).exists(), !adding);
            assert_eq!(current.join("second").exists(), !adding);
        }
    }

    #[test]
    fn nested_retirement_commits_or_restores_both_payloads_with_the_lock() {
        for interrupt in [false, true] {
            let (_root, current, staged, mut plan) = fixture(false);
            plan.nested = Some(("development".into(), "leaf".into()));
            let parent = current.join("development");
            let child = parent.join("node_modules/leaf");
            fs::create_dir_all(&child).unwrap();
            fs::write(child.join("asset"), "v2").unwrap();
            let paths = [
                parent.join("asset"),
                child.join("asset"),
                current.join(LOCK),
            ];
            let snapshot = || {
                paths
                    .each_ref()
                    .map(|path| (path.metadata().unwrap().ino(), fs::read(path).unwrap()))
            };
            let before = snapshot();
            let result = plan.publish(&current, &staged, || {
                assert!(!parent.exists());
                assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
                if interrupt {
                    return Err(Error::new("EINTR", "interrupted subtree retirement"));
                }
                Ok(())
            });
            if interrupt {
                assert_eq!(result.unwrap_err().code, "EINTR");
                assert_eq!(snapshot(), before);
            } else {
                result.unwrap();
                assert!(!parent.exists());
                assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
            }
        }
    }

    #[test]
    fn nested_retirement_keeps_recovery_data_if_a_sibling_appears() {
        let (root, current, staged, mut plan) = fixture(false);
        plan.nested = Some(("development".into(), "leaf".into()));
        let modules = "development/node_modules";
        fs::create_dir_all(current.join(modules).join("leaf")).unwrap();
        let backup = || {
            let prefix = ".modpkg-restore-";
            let name = root
                .path()
                .read_dir()
                .unwrap()
                .map(Result::unwrap)
                .map(|e| e.file_name())
                .find(|n| n.to_string_lossy().starts_with(prefix))
                .unwrap();
            root.path().join(name).join(modules)
        };
        let err = plan
            .publish(&current, &staged, || {
                fs::create_dir(backup().join("foreign")).unwrap();
                Ok(())
            })
            .unwrap_err();
        assert_eq!(err.code, "EREIFYROLLBACK");
        assert!(backup().join("foreign").is_dir());
        assert!(backup().join("leaf").is_dir());
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
    }

    #[test]
    fn nested_restore_preserves_foreign_children_during_rollback() {
        let (_root, current, staged, mut plan) = fixture(true);
        plan.nested = Some(("development".into(), "leaf".into()));
        let modules = "development/node_modules";
        fs::create_dir_all(staged.join(modules).join("leaf")).unwrap();
        let extra = current.join(modules).join("foreign");
        let err = plan
            .publish(&current, &staged, || {
                fs::create_dir(&extra).unwrap();
                Err(Error::new("EINTR", "interrupted with extra child"))
            })
            .unwrap_err();
        assert_eq!(err.code, "EREIFYROLLBACK");
        assert!(extra.is_dir());
        assert!(!staged.join("development").exists());
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
    }

    #[test]
    fn nested_restore_rejects_unplanned_siblings() {
        let (_root, current, staged, mut plan) = fixture(true);
        plan.nested = Some(("development".into(), "leaf".into()));
        let modules = staged.join("development/node_modules");
        fs::create_dir_all(modules.join("leaf")).unwrap();
        fs::create_dir(modules.join("extra")).unwrap();
        let err = plan.publish(&current, &staged, || Ok(())).unwrap_err();
        assert_eq!(err.code, "ESTALE");
        assert!(modules.join("extra").is_dir());
        assert!(!current.join("development").exists());
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
    }

    // PERF-008: simulate an interruption after publication, before cleanup.
    #[test]
    fn new_parent_stages_its_nested_leaf_and_rolls_back_as_one_unit() {
        let (_root, current, staged, mut plan) = fixture(true);
        plan.nested = Some(("development".into(), "leaf".into()));
        let nested = "development/node_modules/leaf";
        fs::create_dir_all(staged.join(nested)).unwrap();
        let child_asset = staged.join(nested).join("asset");
        fs::write(&child_asset, "v2").unwrap();
        fs::create_dir(current.join("leaf")).unwrap();
        let direct = current.join("leaf/asset");
        fs::write(&direct, "v1").unwrap();
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        assert!(plan.retains("node_modules/leaf"));
        assert!(!plan.retains("node_modules/development/node_modules/leaf"));

        let paths = [current.join(LOCK), direct, child_asset];
        let snapshot = || {
            paths
                .each_ref()
                .map(|path| (path.metadata().unwrap().ino(), fs::read(path).unwrap()))
        };
        let before = snapshot();
        let result = plan.publish(&current, &staged, || {
            assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
            assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "v1");
            let asset = current.join(nested).join("asset");
            assert_eq!(fs::read_to_string(asset).unwrap(), "v2");
            Err(Error::new("EINTR", "interrupted subtree addition"))
        });
        assert_eq!(result.unwrap_err().code, "EINTR");
        assert_eq!(snapshot(), before);
        assert!(!current.join("development").exists());
    }

    fn fixture(adding: bool) -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join("node_modules");
        let staged = root.path().join("stage");
        for path in [&current, &staged] {
            fs::create_dir(path).unwrap();
        }
        fs::write(current.join(LOCK), "previous").unwrap();
        fs::write(staged.join(LOCK), "next").unwrap();
        let package = if adding { &staged } else { &current }.join("development");
        fs::create_dir(&package).unwrap();
        fs::write(package.join("asset"), "payload").unwrap();
        let plan = Plan {
            launcher: None,
            last_launcher: false,
            nested: None,
            create: BTreeSet::new(),
            edits: BTreeMap::from([(
                "development".to_owned(),
                if adding { Edit::Add } else { Edit::Retire },
            )]),
            stamps: BTreeMap::from([(current.clone(), stamp(&current).unwrap())]),
        };
        (root, current, staged, plan)
    }

    #[cfg(target_os = "linux")]
    fn last_launcher_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        use std::os::unix::fs::symlink;
        let (root, current, stage, mut plan) = fixture(false);
        let bin = current.join(".bin");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(stage.join(".bin")).unwrap();
        let link = bin.join("tool");
        symlink("../development/asset", &link).unwrap();
        let stable = current.join("stable");
        fs::create_dir(&stable).unwrap();
        fs::write(stable.join("asset"), "unchanged").unwrap();
        let name = ".bin/tool".to_owned();
        plan.launcher = Some(name.clone());
        plan.last_launcher = true;
        plan.edits.insert(name, Edit::Retire);
        plan.stamps = [
            current.clone(),
            current.join(LOCK),
            current.join("development"),
            current.join("development/asset"),
            bin,
            link,
            stable.clone(),
            stable.join("asset"),
        ]
        .into_iter()
        .map(|p| {
            let value = stamp(&p).unwrap();
            (p, value)
        })
        .collect();
        (root, current, stage, plan)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn last_launcher_retirement_preserves_empty_live_parent_and_rolls_back_owned_link() {
        for interrupted in [false, true] {
            let (_root, current, stage, plan) = last_launcher_fixture();
            let bin = current.join(".bin");
            let link = bin.join("tool");
            let stable = current.join("stable/asset");
            let paths = [
                current.clone(),
                current.join(LOCK),
                current.join("development"),
                current.join("development/asset"),
                bin.clone(),
                link.clone(),
                stable.clone(),
            ];
            let identity = |path: &Path| {
                let m = path.symlink_metadata().unwrap();
                (m.dev(), m.ino(), m.mode())
            };
            let before = paths.each_ref().map(|p| identity(p));
            let result = plan.publish(&current, &stage, || {
                assert!(!current.join("development").exists());
                assert!(names(&bin).unwrap().is_empty());
                assert_eq!(identity(&bin), before[4]);
                assert_eq!(identity(&current), before[0]);
                assert_eq!(identity(&stable), before[6]);
                assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"next");
                if interrupted {
                    Err(Error::new("EINTR", "interrupted last launcher retirement"))
                } else {
                    Ok(())
                }
            });
            if interrupted {
                assert_eq!(result.unwrap_err().code, "EINTR");
                assert_eq!(paths.each_ref().map(|p| identity(p)), before);
                assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
                assert_eq!(
                    fs::read_link(&link).unwrap(),
                    Path::new("../development/asset")
                );
                assert_eq!(fs::read(&link).unwrap(), b"payload");
            } else {
                result.unwrap();
                assert!(!current.join("development").exists());
                assert!(names(&bin).unwrap().is_empty());
                assert_eq!(identity(&bin), before[4]);
                assert_eq!(identity(&current), before[0]);
                assert_eq!(identity(&stable), before[6]);
                assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"next");
            }
            assert_eq!(fs::read(&stable).unwrap(), b"unchanged");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn last_launcher_retirement_rejects_unexpected_membership_even_with_current_stamp() {
        let (_root, current, stage, mut plan) = last_launcher_fixture();
        let bin = current.join(".bin");
        let other = bin.join("unrelated");
        fs::write(&other, "keep").unwrap();
        // A matching directory stamp alone is not proof of its membership.
        plan.stamps.insert(bin.clone(), stamp(&bin).unwrap());
        let before = [
            current.join(LOCK),
            current.join("development/asset"),
            bin.join("tool"),
            current.join("stable/asset"),
            other.clone(),
        ]
        .map(|p| (p.clone(), stamp(&p).unwrap()));
        let result = plan.publish(&current, &stage, || panic!("unexpected publication"));
        assert_eq!(result.unwrap_err().code, "ESTALE");
        assert!(before.iter().all(|(p, s)| stamp(p).as_ref() == Some(s)));
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        assert_eq!(
            fs::read_link(bin.join("tool")).unwrap(),
            Path::new("../development/asset")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn last_launcher_retirement_requires_an_unchanged_real_bin_directory() {
        use std::os::unix::fs::symlink;
        for kind in ["absent", "file", "redirected"] {
            let (root, current, stage, plan) = last_launcher_fixture();
            let bin = current.join(".bin");
            let original = root.path().join("original-bin");
            fs::rename(&bin, &original).unwrap();
            let outside = root.path().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("marker"), "outside").unwrap();
            match kind {
                "file" => fs::write(&bin, "keep").unwrap(),
                "redirected" => symlink(&outside, &bin).unwrap(),
                _ => {}
            }
            let payload = current.join("development/asset");
            let old_lock = current.join(LOCK);
            let stable = current.join("stable/asset");
            let paths = [payload.clone(), old_lock.clone(), stable.clone()];
            let before = paths.each_ref().map(|p| stamp(p).unwrap());
            let result = plan.publish(&current, &stage, || panic!("unexpected publication"));
            assert!(result.is_err());
            assert!(paths
                .iter()
                .zip(&before)
                .all(|(p, s)| stamp(p).as_ref() == Some(s)));
            assert_eq!(fs::read(&old_lock).unwrap(), b"previous");
            assert_eq!(fs::read(&payload).unwrap(), b"payload");
            assert_eq!(fs::read(&stable).unwrap(), b"unchanged");
            assert_eq!(fs::read(outside.join("marker")).unwrap(), b"outside");
            assert_eq!(
                fs::read_link(original.join("tool")).unwrap(),
                Path::new("../development/asset")
            );
            match kind {
                "file" => assert_eq!(fs::read(&bin).unwrap(), b"keep"),
                "redirected" => assert_eq!(fs::read_link(&bin).unwrap(), outside),
                _ => assert!(bin.symlink_metadata().is_err()),
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn last_launcher_retirement_preserves_foreign_entry_and_reports_rollback_conflict() {
        let (root, current, stage, plan) = last_launcher_fixture();
        let bin = current.join(".bin");
        let other = bin.join("unrelated");
        let stable = current.join("stable/asset");
        let link = bin.join("tool");
        let before = link.symlink_metadata().unwrap().ino();
        let stable_inode = stable.metadata().unwrap().ino();
        let result = plan.publish(&current, &stage, || {
            assert!(names(&bin).unwrap().is_empty());
            fs::write(&other, "keep").unwrap();
            Ok(())
        });
        assert_eq!(result.unwrap_err().code, "EREIFYROLLBACK");
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        assert_eq!(link.symlink_metadata().unwrap().ino(), before);
        assert_eq!(
            fs::read_link(&link).unwrap(),
            Path::new("../development/asset")
        );
        assert_eq!(fs::read(&link).unwrap(), b"payload");
        assert_eq!(stable.metadata().unwrap().ino(), stable_inode);
        assert_eq!(fs::read(&stable).unwrap(), b"unchanged");
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
        assert!(root.path().read_dir().unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".modpkg-restore-")
        }));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn last_launcher_rollback_refuses_replaced_moved_link() {
        use std::os::unix::fs::symlink;
        let (root, current, stage, plan) = last_launcher_fixture();
        let link = current.join(".bin/tool");
        let stable = current.join("stable/asset");
        let owned_inode = link.symlink_metadata().unwrap().ino();
        let stable_inode = stable.metadata().unwrap().ino();
        let recovery = || {
            root.path()
                .read_dir()
                .unwrap()
                .flatten()
                .find(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".modpkg-restore-")
                })
                .unwrap()
                .path()
        };
        let result = plan.publish(&current, &stage, || {
            let saved = recovery();
            let parked = saved.join(".bin/tool");
            fs::rename(&parked, saved.join("owned-link")).unwrap();
            symlink("../unrelated", &parked).unwrap();
            Ok(())
        });
        assert_eq!(result.unwrap_err().code, "EREIFYROLLBACK");
        let saved = recovery();
        assert!(link.symlink_metadata().is_err());
        assert_eq!(
            fs::read_link(saved.join(".bin/tool")).unwrap(),
            Path::new("../unrelated")
        );
        assert_eq!(
            saved.join("owned-link").symlink_metadata().unwrap().ino(),
            owned_inode
        );
        assert_eq!(
            fs::read_link(saved.join("owned-link")).unwrap(),
            Path::new("../development/asset")
        );
        assert_eq!(
            fs::read(current.join("development/asset")).unwrap(),
            b"payload"
        );
        assert_eq!(stable.metadata().unwrap().ino(), stable_inode);
        assert_eq!(fs::read(&stable).unwrap(), b"unchanged");
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pure_prune_restores_owned_launcher_package_and_hidden_lock_on_finish_error() {
        use std::os::unix::fs::symlink;
        let (_root, current, stage, mut plan) = fixture(false);
        let bin = current.join(".bin");
        fs::create_dir(&bin).unwrap();
        let link = bin.join("tool");
        symlink("../development/asset", &link).unwrap();
        let unrelated = current.join("unrelated");
        fs::write(&unrelated, "user bytes").unwrap();
        let name = ".bin/tool".to_owned();
        plan.launcher = Some(name.clone());
        plan.edits.insert(name, Edit::Retire);
        let paths = [
            current.clone(),
            current.join(LOCK),
            current.join("development"),
            current.join("development/asset"),
            bin,
            link.clone(),
            unrelated.clone(),
        ];
        plan.stamps = paths
            .iter()
            .map(|p| (p.clone(), stamp(p).unwrap()))
            .collect();
        let identities = || {
            paths
                .each_ref()
                .map(|p| p.symlink_metadata().unwrap().ino())
        };
        let before = identities();
        let result = plan.publish(&current, &stage, || {
            assert!(!current.join("development").exists());
            assert!(link.symlink_metadata().is_err());
            assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"next");
            Err(Error::new("EINTR", "deliberate finish error"))
        });
        assert_eq!(result.unwrap_err().code, "EINTR");
        assert_eq!(identities(), before);
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
        assert_eq!(
            fs::read_link(&link).unwrap(),
            Path::new("../development/asset")
        );
        assert_eq!(fs::read(&link).unwrap(), b"payload");
        assert_eq!(fs::read(&unrelated).unwrap(), b"user bytes");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pure_prune_refuses_replaced_launcher_before_touching_live_entries() {
        use std::os::unix::fs::symlink;
        let (_root, current, stage, mut plan) = fixture(false);
        let bin = current.join(".bin");
        fs::create_dir(&bin).unwrap();
        let link = bin.join("tool");
        symlink("../development/asset", &link).unwrap();
        let name = ".bin/tool".to_owned();
        plan.launcher = Some(name.clone());
        plan.edits.insert(name, Edit::Retire);
        plan.stamps = [current.clone(), current.join(LOCK), bin, link.clone()]
            .into_iter()
            .map(|p| {
                let value = stamp(&p).unwrap();
                (p, value)
            })
            .collect();
        let replacement = stage.join("new-link");
        symlink("../other/asset", &replacement).unwrap();
        fs::rename(replacement, &link).unwrap();
        let result = plan.publish(&current, &stage, || {
            panic!("stale plan reached publication")
        });
        assert_eq!(result.unwrap_err().code, "ESTALE");
        assert_eq!(fs::read_link(link).unwrap(), Path::new("../other/asset"));
        assert_eq!(
            fs::read(current.join("development/asset")).unwrap(),
            b"payload"
        );
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
    }

    #[test]
    fn exclusive_and_swap_probe_is_private_and_rejects_stale_inputs() {
        let (_root, current, stage, mut plan) = fixture(true);
        let before = names(&stage).unwrap();
        assert!(plan.supported(&current, &stage));
        assert_eq!(names(&stage).unwrap(), before);
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
        assert_eq!(fs::read(stage.join(LOCK)).unwrap(), b"next");
        assert!(!plan.supported(&current, &stage.join(LOCK)));
        fs::create_dir(current.join("development")).unwrap();
        assert!(!plan.supported(&current, &stage));
        fs::remove_dir(current.join("development")).unwrap();
        plan.stamps.get_mut(&current).unwrap().0 ^= 1;
        assert!(!plan.supported(&current, &stage));
    }

    #[test]
    fn readable_pins_reject_redirects_hardlinks_and_special_files() {
        use std::os::unix::fs::symlink;
        let (_root, current, _stage, _plan) = fixture(false);
        let parent = fs::File::open(&current).unwrap();
        for (name, dir) in [(LOCK, false), ("development", true)] {
            let pinned = readable_pin(&parent, name, dir).unwrap();
            assert!(same_entry(&parent, name, &pinned));
            assert!(readable_pin(&parent, name, !dir).is_err());
            let link = current.join("redirect");
            symlink(current.join(name), &link).unwrap();
            assert!(readable_pin(&parent, "redirect", dir).is_err());
            fs::remove_file(link).unwrap();
        }
        fs::hard_link(current.join(LOCK), current.join("alias")).unwrap();
        assert!(readable_pin(&parent, LOCK, false).is_err());
        rustix::fs::mkfifoat(&parent, "pipe", Mode::RWXU).unwrap();
        assert!(readable_pin(&parent, "pipe", false).is_err());
    }

    fn pair(adding: bool) -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let (root, current, staged, mut plan) = fixture(adding);
        let parent = if adding { &staged } else { &current };
        fs::create_dir(parent.join("second")).unwrap();
        fs::write(parent.join("second/asset"), "two").unwrap();
        plan.edits.insert(
            "second".into(),
            if adding { Edit::Add } else { Edit::Retire },
        );
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        (root, current, staged, plan)
    }

    fn mixed(added: &str) -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let (root, current, staged, mut plan) = fixture(false);
        fs::create_dir(current.join("stable")).unwrap();
        fs::write(current.join("stable/asset"), "kept").unwrap();
        fs::create_dir(staged.join(added)).unwrap();
        fs::write(staged.join(added).join("asset"), "installed").unwrap();
        plan.edits.insert(added.into(), Edit::Add);
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        assert!(plan.retains("node_modules/stable"));
        assert!(!plan.retains("node_modules/development"));
        assert!(!plan.retains(&format!("node_modules/{added}")));
        (root, current, staged, plan)
    }

    fn scoped() -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        use std::os::unix::fs::PermissionsExt;
        let (root, current, staged, mut plan) = mixed("production");
        for dir in [&current, &staged] {
            let scope = dir.join("@fixture");
            fs::create_dir(&scope).unwrap();
            fs::set_permissions(&scope, fs::Permissions::from_mode(0o755)).unwrap();
        }
        for name in ["development", "stable"] {
            fs::rename(current.join(name), current.join("@fixture").join(name)).unwrap();
        }
        fs::rename(
            staged.join("production"),
            staged.join("@fixture/production"),
        )
        .unwrap();
        plan.edits = BTreeMap::from([
            ("@fixture/development".into(), Edit::Retire),
            ("@fixture/production".into(), Edit::Add),
        ]);
        for path in [current.clone(), current.join("@fixture")] {
            plan.stamps.insert(path.clone(), stamp(&path).unwrap());
        }
        (root, current, staged, plan)
    }

    #[test]
    fn every_edited_scope_needs_its_own_verified_parent() {
        let edits = BTreeMap::from([
            ("@one/old".into(), Edit::Retire),
            ("@two/new".into(), Edit::Add),
            ("plain".into(), Edit::Add),
        ]);
        let check = |names: &[&str], unclaimed: &[&str]| {
            let entries = unclaimed.iter().map(|s| (*s).to_owned()).collect();
            new_scopes(&edits, names.iter().copied(), &entries).is_some_and(|s| s.is_empty())
        };
        assert!(!check(&["@one/old"], &[]));
        assert!(!check(&["@one/stable", "@two-extra/stable"], &[]));
        assert!(check(&["@one/stable", "@two/stable"], &[]));
        assert!(check(&["@one/old", "@two/stable"], &[]));
        assert!(check(&["@one/old"], &["@two"]));
        assert!(!check(&["@one/old"], &["@two", "@unrelated"]));
        assert!(!check(&["@one/old"], &["@two/unknown"]));
        assert!(!check(&["@one/old"], &["@two", "extra"]));
    }

    fn new_scope_plan() -> (tempfile::TempDir, PathBuf, PathBuf, Plan) {
        let (root, current, staged, mut plan) = fixture(true);
        let parent = staged.join("@fresh");
        fs::create_dir(&parent).unwrap();
        fs::rename(staged.join("development"), parent.join("one")).unwrap();
        fs::create_dir(parent.join("two")).unwrap();
        plan.edits = BTreeMap::from([
            ("@fresh/one".to_owned(), Edit::Add),
            ("@fresh/two".to_owned(), Edit::Add),
        ]);
        plan.create = new_scopes(&plan.edits, ["stable"].into_iter(), &BTreeSet::new()).unwrap();
        assert_eq!(plan.create, BTreeSet::from(["@fresh".to_owned()]));
        (root, current, staged, plan)
    }

    #[test]
    fn new_scope_moves_as_one_unit_and_rolls_back_with_its_children() {
        for interrupt in [true, false] {
            let (_root, current, staged, plan) = new_scope_plan();
            let source = staged.join("@fresh");
            let live = current.join("@fresh");
            let parent = source.metadata().unwrap().ino();
            let result = plan.publish(&current, &staged, || {
                assert_eq!(live.metadata().unwrap().ino(), parent);
                assert!(live.join("one/asset").is_file());
                assert!(live.join("two").is_dir());
                if interrupt {
                    return Err(Error::new("EINTR", "interrupted"));
                }
                Ok(())
            });
            if interrupt {
                assert_eq!(result.unwrap_err().code, "EINTR");
                assert_eq!(source.metadata().unwrap().ino(), parent);
                assert!(!live.exists());
                assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
            } else {
                result.unwrap();
                assert_eq!(live.metadata().unwrap().ino(), parent);
                assert!(!source.exists());
                assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"next");
            }
        }
    }

    #[test]
    fn new_scope_does_not_replace_a_colliding_parent() {
        let (_root, current, staged, mut plan) = new_scope_plan();
        let existing = current.join("@fresh");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("owner"), "unrelated").unwrap();
        // Simulate a collision after the final stale-plan check.
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        let result = plan.publish(&current, &staged, || panic!("overwrote a scope"));
        assert!(result.is_err());
        assert_eq!(fs::read(existing.join("owner")).unwrap(), b"unrelated");
        assert!(staged.join("@fresh/one/asset").is_file());
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
    }

    #[test]
    fn new_scope_rejects_foreign_children_before_commit_and_during_rollback() {
        for early in [true, false] {
            let (_root, current, staged, plan) = new_scope_plan();
            let path = if early { &staged } else { &current }.join("@fresh/extra");
            if early {
                fs::write(&path, "unrelated").unwrap();
            }
            let result = plan.publish(&current, &staged, || {
                assert!(!early);
                fs::write(&path, "unrelated").unwrap();
                Err(Error::new("EINTR", "interrupted"))
            });
            let expected = if early { "ESTALE" } else { "EREIFYROLLBACK" };
            assert_eq!(result.unwrap_err().code, expected);
            assert_eq!(fs::read(path).unwrap(), b"unrelated");
            assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
        }
    }

    #[test]
    fn empty_scope_survives_last_child_omission_restore_and_rollback() {
        for adding in [false, true] {
            for interrupt in [false, true] {
                let (_root, current, staged, mut plan) = fixture(adding);
                let live = current.join("@fixture");
                let source = staged.join("@fixture");
                fs::create_dir(&live).unwrap();
                let origin = if adding {
                    fs::create_dir(&source).unwrap();
                    &staged
                } else {
                    &current
                };
                let child = "@fixture/development";
                fs::rename(origin.join("development"), origin.join(child)).unwrap();
                plan.edits = BTreeMap::from([(
                    child.to_owned(),
                    if adding { Edit::Add } else { Edit::Retire },
                )]);
                for path in [&current, &live] {
                    plan.stamps.insert(path.clone(), stamp(path).unwrap());
                }
                let parent = live.metadata().unwrap().ino();
                let original = origin.join(child).metadata().unwrap().ino();
                let result = plan.publish(&current, &staged, || {
                    assert_eq!(current.join(child).is_dir(), adding);
                    assert_eq!(live.metadata().unwrap().ino(), parent);
                    if interrupt {
                        return Err(Error::new("EINTR", "interrupted"));
                    }
                    Ok(())
                });
                if interrupt {
                    assert_eq!(result.unwrap_err().code, "EINTR");
                    assert_eq!(origin.join(child).metadata().unwrap().ino(), original);
                    assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
                } else {
                    result.unwrap();
                    assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"next");
                }
                assert_eq!(live.metadata().unwrap().ino(), parent);
                assert_eq!(current.join(child).is_dir(), adding != interrupt);
            }
        }
    }

    #[test]
    fn redirected_empty_scope_cannot_receive_a_restored_child() {
        use std::os::unix::fs::symlink;

        let (root, current, staged, mut plan) = fixture(true);
        let live = current.join("@fixture");
        let outside = root.path().join("outside");
        let child = "@fixture/development";
        fs::create_dir(&live).unwrap();
        fs::create_dir(staged.join("@fixture")).unwrap();
        fs::rename(staged.join("development"), staged.join(child)).unwrap();
        plan.edits = BTreeMap::from([(child.to_owned(), Edit::Add)]);
        for path in [&current, &live] {
            plan.stamps.insert(path.clone(), stamp(path).unwrap());
        }
        fs::rename(&live, &outside).unwrap();
        symlink(&outside, &live).unwrap();
        let result = plan.publish(&current, &staged, || panic!("followed a redirect"));
        assert_eq!(result.unwrap_err().code, "ESTALE");
        assert!(names(&outside).unwrap().is_empty());
        assert!(staged.join(child).join("asset").is_file());
        assert_eq!(fs::read(current.join(LOCK)).unwrap(), b"previous");
        assert_eq!(fs::read(staged.join(LOCK)).unwrap(), b"next");
    }

    #[test]
    fn mixed_scoped_edits_preserve_siblings_and_roll_back_both_directions() {
        for interrupt in [false, true] {
            let (root, current, staged, plan) = scoped();
            let scope = current.join("@fixture");
            let id = |path: PathBuf| path.metadata().unwrap().ino();
            let sibling = id(scope.join("stable/asset"));
            let parent = id(scope.clone());
            let previous = id(current.join(LOCK));
            let next = id(staged.join(LOCK));
            let retired = id(scope.join("development/asset"));
            let added = id(staged.join("@fixture/production/asset"));
            let outcome = plan.publish(&current, &staged, || {
                assert_eq!(id(current.join(LOCK)), next);
                assert_eq!(id(scope.join("production/asset")), added);
                assert!(!scope.join("development").exists());
                if interrupt {
                    return Err(Error::new("EINTR", "interrupted"));
                }
                Ok(())
            });
            if interrupt {
                assert_eq!(outcome.unwrap_err().code, "EINTR");
                assert_eq!(id(current.join(LOCK)), previous);
                assert_eq!(id(scope.join("development/asset")), retired);
                assert_eq!(id(staged.join("@fixture/production/asset")), added);
                assert!(!scope.join("production").exists());
            } else {
                outcome.unwrap();
                assert_eq!(id(current.join(LOCK)), next);
                assert_eq!(id(scope.join("production/asset")), added);
                assert!(!scope.join("development").exists());
            }
            assert_eq!(id(scope.clone()), parent);
            assert_eq!(id(scope.join("stable/asset")), sibling);
            assert_eq!(names(root.path()).unwrap().len(), 2);
        }
    }

    #[test]
    fn same_leaf_in_two_scopes_and_at_the_root_rolls_back_independently() {
        let (root, current, staged, mut plan) = scoped();
        let mut entries = Vec::new();
        for prefix in ["@other/", "", "@fixture/"] {
            let old = format!("{prefix}development");
            let new = format!("{prefix}production");
            if prefix != "@fixture/" {
                fs::create_dir_all(current.join(&old)).unwrap();
                fs::create_dir_all(staged.join(&new)).unwrap();
                fs::create_dir_all(current.join(format!("{prefix}stable"))).unwrap();
                plan.edits.insert(old.clone(), Edit::Retire);
                plan.edits.insert(new.clone(), Edit::Add);
            }
            let before = current.join(&old).metadata().unwrap().ino();
            let after = staged.join(&new).metadata().unwrap().ino();
            entries.push((old, new, before, after));
        }
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        let result = plan.publish(&current, &staged, || {
            for (old, new, _, after) in &entries {
                assert!(!current.join(old).exists());
                assert_eq!(current.join(new).metadata().unwrap().ino(), *after);
            }
            Err(Error::new("EINTR", "interrupted"))
        });
        assert_eq!(result.unwrap_err().code, "EINTR");
        for (old, new, before, after) in entries {
            assert_eq!(current.join(old).metadata().unwrap().ino(), before);
            assert!(!current.join(&new).exists());
            assert_eq!(staged.join(new).metadata().unwrap().ino(), after);
        }
        assert_eq!(names(root.path()).unwrap().len(), 2);
    }

    #[test]
    fn unexpected_staged_scope_child_rejects_the_entire_plan() {
        let (root, current, staged, plan) = scoped();
        fs::create_dir(staged.join("@fixture/extra")).unwrap();
        let result = plan.publish(&current, &staged, || panic!("unplanned package"));
        assert_eq!(result.unwrap_err().code, "ESTALE");
        assert!(current.join("@fixture/development/asset").is_file());
        assert!(staged.join("@fixture/production/asset").is_file());
        assert!(staged.join("@fixture/extra").is_dir());
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert_eq!(fs::read_to_string(staged.join(LOCK)).unwrap(), "next");
        assert_eq!(names(root.path()).unwrap().len(), 2);
    }

    #[test]
    fn identity_probes_reject_links_back_to_the_original_inode() {
        use std::os::unix::fs::symlink;
        let (_root, current, _staged, _plan) = scoped();
        let parent = fs::File::open(&current).unwrap();
        for (name, directory) in [(LOCK, false), ("@fixture", true)] {
            let pinned = pin(&parent, name, directory).unwrap();
            let leaf = current.join(name);
            let moved = current.join("moved");
            assert!(same_entry(&parent, name, &pinned));
            fs::rename(&leaf, &moved).unwrap();
            assert!(!same_entry(&parent, name, &pinned));
            symlink(&moved, &leaf).unwrap();
            assert!(!same_entry(&parent, name, &pinned));
            fs::remove_file(&leaf).unwrap();
            fs::rename(&moved, &leaf).unwrap();
            assert!(same_entry(&parent, name, &pinned));
        }
    }

    #[test]
    fn redirected_scope_is_never_an_incremental_endpoint() {
        use std::os::unix::fs::symlink;
        for redirect_stage in [true, false] {
            let (root, current, staged, plan) = scoped();
            let scope = if redirect_stage { &staged } else { &current }.join("@fixture");
            let outside = root.path().join("outside");
            fs::rename(&scope, &outside).unwrap();
            symlink(&outside, &scope).unwrap();
            let before = names(&outside);
            let result = plan.publish(&current, &staged, || panic!("followed a redirect"));
            assert_eq!(result.unwrap_err().code, "ESTALE");
            assert_eq!(names(&outside), before);
            assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
            assert_eq!(fs::read_to_string(staged.join(LOCK)).unwrap(), "next");
        }
    }

    #[test]
    fn detached_scope_cannot_redirect_rollback_and_retired_data_stays_recoverable() {
        use std::os::unix::fs::symlink;
        let (root, current, staged, plan) = scoped();
        let outside = tempfile::tempdir().unwrap();
        let scope = current.join("@fixture");
        let displaced = root.path().join("moved");
        let error = plan
            .publish(&current, &staged, || {
                fs::rename(&scope, &displaced).unwrap();
                symlink(outside.path(), &scope).unwrap();
                Err(Error::new("EINTR", "interrupted"))
            })
            .unwrap_err();
        assert_eq!(error.code, "EREIFYROLLBACK");
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert!(names(outside.path()).unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(displaced.join("production/asset")).unwrap(),
            "installed"
        );
        let saved = names(root.path())
            .unwrap()
            .into_iter()
            .find(|name| name.starts_with(".modpkg-restore-"))
            .unwrap();
        let asset = root.path().join(saved).join("@fixture/development/asset");
        assert_eq!(fs::read_to_string(asset).unwrap(), "payload");
    }

    #[test]
    fn mixed_edits_commit_one_hidden_lock_and_preserve_the_untouched_package() {
        let (root, current, staged, plan) = mixed("production");
        let original = current.join("stable/asset").metadata().unwrap().ino();
        let next = staged.join(LOCK).metadata().unwrap().ino();
        plan.publish(&current, &staged, || Ok(())).unwrap();
        assert_eq!(
            names(&current).unwrap(),
            BTreeSet::from([LOCK.into(), "production".into(), "stable".into()])
        );
        assert_eq!(current.join(LOCK).metadata().unwrap().ino(), next);
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
        assert_eq!(
            current.join("stable/asset").metadata().unwrap().ino(),
            original
        );
        assert_eq!(
            fs::read_to_string(current.join("production/asset")).unwrap(),
            "installed"
        );
        assert_eq!(names(root.path()).unwrap().len(), 2);
    }

    #[test]
    fn interrupted_mixed_edits_reverse_both_directions_in_either_order() {
        for added in ["added-first", "production"] {
            let (root, current, staged, plan) = mixed(added);
            let paths = [
                current.join(LOCK),
                current.join("development/asset"),
                current.join("stable/asset"),
                staged.join(added).join("asset"),
            ];
            let snapshot = || {
                paths
                    .each_ref()
                    .map(|path| (path.metadata().unwrap().ino(), fs::read(path).unwrap()))
            };
            let before = snapshot();
            let failure = plan.publish(&current, &staged, || {
                assert!(!current.join("development").exists());
                assert!(current.join(added).join("asset").is_file());
                assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "next");
                Err(Error::new("EINTR", "interrupted mixed publication"))
            });
            assert_eq!(failure.unwrap_err().code, "EINTR");
            assert_eq!(snapshot(), before);
            assert!(!current.join(added).exists());
            assert_eq!(names(root.path()).unwrap().len(), 2);
        }
    }

    #[test]
    fn a_mixed_addition_collision_restores_an_already_retired_package() {
        let (_root, current, staged, mut plan) = mixed("production");
        let original = current.join("development/asset").metadata().unwrap().ino();
        fs::create_dir(current.join("production")).unwrap();
        fs::write(current.join("production/foreign"), "unowned").unwrap();
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        let result = plan.publish(&current, &staged, || panic!("unexpected commit"));
        assert_eq!(result.unwrap_err().code, "EIO");
        assert_eq!(
            current.join("development/asset").metadata().unwrap().ino(),
            original
        );
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert_eq!(
            fs::read_to_string(current.join("production/foreign")).unwrap(),
            "unowned"
        );
        assert_eq!(
            fs::read_to_string(staged.join("production/asset")).unwrap(),
            "installed"
        );
    }

    #[test]
    fn second_move_failure_undoes_the_first_without_replacing_the_collision() {
        let (_root, current, staged, mut plan) = pair(true);
        fs::create_dir(current.join("second")).unwrap();
        fs::write(current.join("second/unowned"), "outside").unwrap();
        plan.stamps
            .insert(current.clone(), stamp(&current).unwrap());
        let previous = current.join(LOCK).metadata().unwrap().ino();
        let err = plan
            .publish(&current, &staged, || panic!("unexpected commit"))
            .unwrap_err();
        assert_eq!(err.code, "EIO");
        assert_eq!(current.join(LOCK).metadata().unwrap().ino(), previous);
        assert_eq!(
            fs::read_to_string(current.join("second/unowned")).unwrap(),
            "outside"
        );
        assert!(!current.join("development").exists());
        assert_eq!(
            fs::read_to_string(staged.join("development/asset")).unwrap(),
            "payload"
        );
        assert_eq!(
            fs::read_to_string(staged.join("second/asset")).unwrap(),
            "two"
        );
    }

    #[test]
    fn rollback_attempts_every_retired_package_even_after_a_conflict() {
        let (root, current, staged, plan) = pair(false);
        let first = current.join("development/asset").metadata().unwrap().ino();
        let result = plan.publish(&current, &staged, || {
            assert!(!current.join("development").exists());
            assert!(!current.join("second").exists());
            fs::create_dir(current.join("second")).unwrap();
            fs::write(current.join("second/unowned"), "outside").unwrap();
            Err(Error::new("EINTR", "interrupted"))
        });
        assert_eq!(result.unwrap_err().code, "EREIFYROLLBACK");
        assert_eq!(
            current.join("development/asset").metadata().unwrap().ino(),
            first
        );
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert_eq!(
            fs::read_to_string(current.join("second/unowned")).unwrap(),
            "outside"
        );
        let saved = root
            .path()
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".modpkg-restore-")
            })
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(saved.join("second/asset")).unwrap(),
            "two"
        );
    }

    #[test]
    fn a_scope_can_only_be_retained_beneath_a_real_parent() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        for name in ["@scope/", "@scope", "@scope/../x", "@s/a/b", "@/pkg", "a/b"] {
            assert!(!top_level(name), "{name}");
        }
        assert!(top_level("@scope/pkg"));
        let root = tempfile::tempdir().unwrap();
        let scope = root.path().join("@scope");
        fs::create_dir_all(scope.join("pkg")).unwrap();
        fs::set_permissions(&scope, fs::Permissions::from_mode(0o755)).unwrap();
        let mut stamps = BTreeMap::new();
        assert_eq!(
            installed_packages(root.path(), Some(&mut stamps)).unwrap(),
            BTreeSet::from(["@scope/pkg".to_owned()])
        );
        assert!(stamps.contains_key(&scope));
        fs::remove_dir(scope.join("pkg")).unwrap();
        assert_eq!(
            installed_packages(root.path(), Some(&mut stamps)).unwrap(),
            BTreeSet::from(["@scope".to_owned()])
        );
        assert!(installed_packages(root.path(), None).is_none());
        let external = tempfile::tempdir().unwrap();
        fs::create_dir(external.path().join("pkg")).unwrap();
        fs::remove_dir_all(&scope).unwrap();
        symlink(external.path(), &scope).unwrap();
        assert!(installed_packages(root.path(), Some(&mut stamps)).is_none());
        assert!(external.path().join("pkg").is_dir());
    }

    #[test]
    fn payload_inventory_includes_subdirectories_but_never_follows_links() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("lib/data");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("asset"), "original").unwrap();
        let mut seen = BTreeMap::new();
        assert!(record_payload(root.path(), &mut seen, None).is_some());
        assert_eq!(seen.len(), 3);
        assert!(seen.contains_key(&nested));
        assert!(seen.contains_key(&nested.join("asset")));
        for name in ["file-link", "directory-link", "hard-link", "node_modules"] {
            let child = nested.join(name);
            match name {
                "file-link" => std::os::unix::fs::symlink("asset", &child).unwrap(),
                "directory-link" => std::os::unix::fs::symlink(root.path(), &child).unwrap(),
                "hard-link" => fs::hard_link(nested.join("asset"), &child).unwrap(),
                _ => fs::create_dir(&child).unwrap(),
            }
            assert!(record_payload(root.path(), &mut BTreeMap::new(), None).is_none());
            if name == "node_modules" {
                fs::remove_dir(&child).unwrap();
            } else {
                fs::remove_file(&child).unwrap();
            }
        }
    }

    #[test]
    fn interrupted_build_restores_the_same_package_and_hidden_lock() {
        for adding in [true, false] {
            let (root, current, staged, plan) = fixture(adding);
            let original = if adding { &staged } else { &current }.join("development/asset");
            let inode = original.metadata().unwrap().ino();
            let lock = current.join(LOCK);
            let lock_inode = lock.metadata().unwrap().ino();
            let failure = plan
                .publish(&current, &staged, || {
                    assert_eq!(current.join("development").exists(), adding);
                    assert_eq!(fs::read_to_string(&lock).unwrap(), "next");
                    Err(Error::new("EINTR", "interrupted"))
                })
                .unwrap_err();
            assert_eq!(failure.code, "EINTR");
            assert_eq!(lock.metadata().unwrap().ino(), lock_inode);
            assert_eq!(fs::read_to_string(lock).unwrap(), "previous");
            assert_eq!(original.metadata().unwrap().ino(), inode);
            assert_eq!(fs::read_to_string(original).unwrap(), "payload");
            assert_eq!(current.join("development").exists(), !adding);
            assert_eq!(root.path().read_dir().unwrap().count(), 2);
        }
    }

    #[test]
    fn a_rollback_collision_preserves_the_retired_directory_for_recovery() {
        let (root, current, staged, plan) = fixture(false);
        let failure = plan
            .publish(&current, &staged, || {
                fs::create_dir(current.join("development")).unwrap();
                Err(Error::new("EINTR", "interrupted"))
            })
            .unwrap_err();
        assert_eq!(failure.code, "EREIFYROLLBACK");
        let saved = root
            .path()
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".modpkg-restore-")
            })
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(saved.join("development/asset")).unwrap(),
            "payload"
        );
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
    }

    #[test]
    fn an_unrelated_replacement_cannot_be_discarded_during_rollback() {
        let (root, current, staged, plan) = fixture(true);
        let failure = plan
            .publish(&current, &staged, || {
                fs::rename(current.join(LOCK), root.path().join("exchanged")).unwrap();
                fs::write(current.join(LOCK), "concurrent").unwrap();
                fs::rename(current.join("development"), root.path().join("moved")).unwrap();
                fs::create_dir(current.join("development")).unwrap();
                fs::write(current.join("development/foreign"), "foreign").unwrap();
                Err(Error::new("EINTR", "interrupted"))
            })
            .unwrap_err();
        assert_eq!(failure.code, "EREIFYROLLBACK");
        assert_eq!(
            fs::read_to_string(current.join(LOCK)).unwrap(),
            "concurrent"
        );
        assert_eq!(
            fs::read_to_string(current.join("development/foreign")).unwrap(),
            "foreign"
        );
        let saved = root
            .path()
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".modpkg-restore-")
            })
            .unwrap()
            .path();
        assert_eq!(fs::read_to_string(saved.join(LOCK)).unwrap(), "previous");
    }

    #[test]
    fn changed_installation_cannot_publish_a_stale_plan() {
        let (root, current, staged, plan) = fixture(true);
        fs::rename(&current, root.path().join("old")).unwrap();
        fs::create_dir(&current).unwrap();
        fs::write(current.join(LOCK), "previous").unwrap();
        let result = plan.publish(&current, &staged, || panic!("stale transaction"));
        assert_eq!(result.unwrap_err().code, "ESTALE");
        assert_eq!(fs::read_to_string(current.join(LOCK)).unwrap(), "previous");
        assert!(!current.join("development").exists());
    }
}
