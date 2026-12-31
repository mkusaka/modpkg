//! Frozen registry subset of reify. Stage a clean tree before replacing the old one.
pub(super) mod linked;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod partial;
mod scheduler;
use super::workspace_modules as workspace;
use crate::node::optional_peer;
use crate::{Arborist, Error, Flags, Node, Shrinkwrap, Tree};
use indexmap::IndexSet;
use modpkg_npm_install_checks::{check_platform, Environment};
use modpkg_pacote::extracted::{archive_hint, VerifiedContent};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const DEPENDENCY_EVENTS: [&str; 3] = ["predependencies", "dependencies", "postdependencies"];

type VerifyContent<'a> = dyn Fn(&Node) -> Option<VerifiedContent> + Sync + 'a;

fn io_error(error: io::Error) -> Error {
    Error::new("EIO", error.to_string())
}

pub(super) fn read_manifest(dir: &Path) -> Result<Value, Error> {
    let bytes = fs::read(dir.join("package.json")).map_err(io_error)?;
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|e| Error::new("EJSONPARSE", e.to_string()))
}

// npm normalizes each linked store manifest as part of extraction. A
// missing file is an optional extraction failure. Do not suppress other
// I/O errors, a dangling symlink, or a missing extraction directory.
fn store_manifest_failure(error: &Error, dir: &Path) -> bool {
    error.code == "EJSONPARSE"
        || error.code == "EIO"
            && dir.symlink_metadata().is_ok_and(|meta| meta.is_dir())
            && dir
                .join("package.json")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

// The lock does not carry overrides. Use the live rules even when
// validating the old dependency set before accepting registry edits.
fn restore_overrides(root: &mut Value, manifest: &Value) {
    if let Some(fields) = root.as_object_mut() {
        fields.remove("overrides");
        if let Some(rules) = manifest.get("overrides") {
            fields.insert("overrides".into(), rules.clone());
        }
    }
}

// Older npm locks can repeat optional dependencies in dependencies.
// Arborist loads optional edges first and ignores those production edges.
fn same_field(locked: &Value, manifest: &Value, key: &str) -> bool {
    if locked[key] == manifest[key]
        || (matches!(
            key,
            "dependencies"
                | "devDependencies"
                | "peerDependencies"
                | "optionalDependencies"
                | "peerDependenciesMeta"
        ) && crate::diff::same_declarations(&locked[key], &manifest[key]))
    {
        return true;
    }
    if key != "dependencies" {
        return false;
    }
    let Some(optional) = manifest["optionalDependencies"].as_object() else {
        return false;
    };
    let required = |pkg: &Value| {
        if !pkg[key].is_null() && !pkg[key].is_object() {
            return None;
        }
        let mut deps = pkg[key].as_object().cloned().unwrap_or_default();
        deps.retain(|name, _| !optional.contains_key(name));
        Some(deps)
    };
    required(locked).is_some_and(|deps| Some(deps) == required(manifest))
}

// npm --save-peer can write optional:false to the lock while preserving
// optional:true in the manifest. Also allow adding/removing an optional
// peer declaration. Match Node._loadDeps truthiness for the optional
// marker and compare every other piece of metadata verbatim.
fn saved_optional_peer(locked: &Value, manifest: &Value) -> bool {
    let mut meta = match locked.get("peerDependenciesMeta") {
        None => serde_json::Map::new(),
        Some(Value::Object(map)) => map.clone(),
        _ => return false,
    };
    meta.retain(|name, entry| {
        !(locked["peerDependencies"][name].is_string()
            && manifest["peerDependencies"].get(name).is_none()
            && optional_peer(entry)
            && entry.as_object().is_some_and(|m| m.len() == 1))
    });
    let Some(next) = manifest["peerDependenciesMeta"].as_object() else {
        return manifest.get("peerDependenciesMeta").is_none() && meta.is_empty();
    };
    for (name, entry) in next {
        if !optional_peer(entry) || !manifest["peerDependencies"][name].is_string() {
            continue;
        }
        let old = meta
            .entry(name.clone())
            .or_insert_with(|| serde_json::json!({}));
        if old.is_object() {
            old["optional"].clone_from(&entry["optional"]);
        }
    }
    &meta == next
}

pub(super) fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && !part.ends_with('.')
        && !part.eq_ignore_ascii_case("node_modules")
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
}

fn validate_location(location: &str, lock: &Shrinkwrap) -> Result<(), Error> {
    validate_parents(location, |parent| {
        lock.packages
            .get(parent)
            .is_some_and(|meta| parent == location || meta["link"] != true)
    })
}

// The registry link created for a nesting cycle may point only to an
// identically named package on its own chain of physical ancestors.
fn ancestor_link(location: &str, target: &str) -> bool {
    let Some(name) = target.strip_prefix("node_modules/") else {
        return false;
    };
    location
        .strip_prefix(target)
        .is_some_and(|rest| rest.starts_with("/node_modules/"))
        && location
            .rsplit_once("/node_modules/")
            .is_some_and(|(_, leaf)| name.rsplit("/node_modules/").next() == Some(leaf))
}

fn stage_ancestor_link(stage: &Path, location: &str, target: &str) -> Result<(), Error> {
    // Walk the extracted directories without following any archive links.
    let mut parent = stage.to_path_buf();
    let (base, _) = location
        .rsplit_once("/node_modules/")
        .ok_or_else(|| Error::new("EINVALIDLOCATION", location))?;
    let existing = base.split('/').count();
    for (index, component) in location
        .split('/')
        .take(location.matches('/').count())
        .enumerate()
    {
        parent.push(component);
        match parent.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(Error::new("EINVALIDLOCATION", location)),
            Err(e) if index >= existing && e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&parent).map_err(io_error)?
            }
            Err(e) => return Err(io_error(e)),
        }
    }
    super::local::link_directory(location, target, stage, false)
}

pub(super) fn validate_parents(
    location: &str,
    present: impl Fn(&str) -> bool,
) -> Result<(), Error> {
    let mut parts = location.split('/').peekable();
    let mut parent = String::new();
    let invalid = || Error::new("EINVALIDLOCATION", location);
    while parts.peek().is_some() {
        if parts.next() != Some("node_modules") {
            return Err(invalid());
        }
        let mut name = parts.next().ok_or_else(invalid)?;
        let mut prefix = String::new();
        if let Some(scope) = name.strip_prefix('@') {
            if !valid_part(scope) {
                return Err(invalid());
            }
            prefix = format!("{name}/");
            name = parts.next().ok_or_else(invalid)?;
        }
        if !valid_part(name) {
            return Err(invalid());
        }
        parent = super::super::can_place_dep::child_location(&parent, &format!("{prefix}{name}"));
        if !present(&parent) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Dependency checks run before staging. The CLI supplies its cached Node
/// probe only when a manifest actually declares an engines.node range.
#[derive(Clone, Copy, Debug)]
pub struct EnginePolicy {
    pub node_version: fn() -> Option<&'static str>,
    pub npm_version: &'static str,
    pub strict: bool,
    pub force: bool,
    pub warn: Option<fn(&Error)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ReifyOptions<'a> {
    /// Optional dependencies can target a different platform from the host.
    pub platform: Option<Environment<'a>>,
    pub dependency_engines: Option<EnginePolicy>,
    pub ignore_scripts: bool,
    pub strict_allow_scripts: bool,
    pub run_root_scripts: bool,
    pub no_bin_links: bool,
    pub omit: Flags,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InstallMode {
    Frozen,
    Fresh,
    Incremental,
}

struct ValidatedLocals {
    unnamed: Vec<String>,
    copies: Vec<Node>,
    peer_edits: Vec<(String, Value)>,
}

// npm ci reloads link targets from disk. Validate registry requests
// separately from the local package's other dependencies, then check the
// projected graph against the same providers before pruning.
fn linked_peer_edit(locked: &Value, live: &Value) -> Option<Value> {
    if !saved_optional_peer(locked, live) && !saved_optional_peer(live, locked) {
        return None;
    }
    for pkg in [locked, live] {
        if let Some(peers) = pkg.get("peerDependencies") {
            for (name, spec) in peers.as_object()? {
                let spec = spec.as_str()?;
                if !super::local::optional_directory_peer(pkg, name, spec) {
                    modpkg_node_semver::Range::parse(spec).ok()?;
                }
            }
        }
    }
    let mut projected = locked.clone();
    for field in ["peerDependencies", "peerDependenciesMeta"] {
        if let Some(value) = live.get(field) {
            projected[field] = value.clone();
        } else {
            projected.as_object_mut()?.shift_remove(field);
        }
    }
    Some(projected)
}

// The project must request the registry pin independently of this
// consumer. A peerOptional alone cannot keep an installed provider.
fn linked_peer_valid(tree: &Tree, location: &str, old: &Value, name: &str) -> bool {
    use crate::EdgeType::{Dev, Optional, Peer, Prod};

    let owner = &tree.inventory.nodes[location];
    let live = &owner.package;
    if old["peerDependencies"][name] == live["peerDependencies"][name]
        && old["peerDependenciesMeta"][name] == live["peerDependenciesMeta"][name]
    {
        return true;
    }
    let edge = owner.edges_out.get(name);
    if live["peerDependencies"].get(name).is_some() && !edge.is_some_and(crate::Edge::peer) {
        return false;
    }
    let Some(to) = tree.resolve(location, name) else {
        // A removed peer no longer needs a provider, even when the
        // original request was required. A new required peer still does.
        return edge.is_none_or(crate::Edge::optional);
    };
    let provider = &tree.inventory.nodes[&to];
    let Some(root) = tree.root().and_then(|root| root.edges_out.get(name)) else {
        return false;
    };
    matches!(root.kind, Prod | Dev | Optional | Peer)
        && root.spec == root.raw_spec
        && modpkg_node_semver::Range::parse(&root.spec).is_ok()
        && root.to.as_deref() == Some(to.as_str())
        && tree.edge_valid(root)
        && provider.target.is_none()
        && provider.package_name() == name
        && tree.registry_package_names(provider) == [name]
        && edge.is_none_or(|peer| peer.optional() || tree.edge_valid(peer))
}

fn activate_locked_peer(tree: &mut Tree, pkg: &Value, name: &str) -> bool {
    let Some(edge) = tree.root().and_then(|root| root.edges_out.get(name)) else {
        return false;
    };
    let Some(node) = edge.to.as_deref().and_then(|to| tree.inventory.get(to)) else {
        return false;
    };
    if edge.kind != crate::EdgeType::PeerOptional
        || edge.override_key.is_some()
        || edge.spec != edge.raw_spec
        || node.target.is_some()
        || node.package_name() != name
        || tree.registry_package_names(node) != [name]
        || !modpkg_node_semver::satisfies(node.version(), &edge.spec)
        || !pkg["peerDependencies"][name]
            .as_str()
            .is_some_and(|spec| modpkg_node_semver::satisfies(node.version(), spec))
    {
        return false;
    }
    tree.inventory.nodes[""].edges_out[name].kind = crate::EdgeType::Peer;
    true
}

fn check_supported(pkg: &Value) -> Result<(), Error> {
    if !pkg.is_object() {
        return Err(Error::new(
            "EINVALIDPACKAGEDATA",
            "Expected a package object",
        ));
    }
    for key in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "scripts",
        "peerDependencies",
        "peerDependenciesMeta",
    ] {
        if !pkg[key].is_null() && !pkg[key].is_object() {
            return Err(Error::new("EINVALIDPACKAGEDATA", format!("Invalid {key}")));
        }
    }

    super::bundles::names(pkg)?;
    if !pkg["inBundle"].is_null() && !pkg["inBundle"].is_boolean() {
        return Err(Error::new("EINVALIDBUNDLE", "Expected boolean inBundle"));
    }
    for key in [
        "npmExtensionApplied",
        "npmExtensionHash",
        "hasShrinkwrap",
        "link",
    ] {
        if !pkg[key].is_null() && pkg[key] != false {
            return Err(Error::new(
                "ENOTSUP",
                format!("Unsupported install field: {key}"),
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InertPhase {
    OptionalFailures,
    BeforeDiff,
    AfterDiff,
}

impl Tree {
    /// Predict the set skipped by reify before extraction. A failed fetch can
    /// make additional optional dependencies inert during the actual install.
    pub fn inert(&self, options: ReifyOptions) -> Result<IndexSet<String>, Error> {
        self.inert_with_flags(options, &self.calc_dep_flags(Flags::default()))
    }

    /// Return failed versionless optional entries before the reify diff.
    pub fn versionless_optional_failures(
        &self,
        options: ReifyOptions,
    ) -> Result<IndexSet<String>, Error> {
        self.versionless_lock_omissions(options, false)
    }

    /// Shrinkwrap.commit skips inert nodes without a package version.
    /// Lock-only skips the diff and linked installs diff a separate tree.
    pub fn versionless_lock_omissions(
        &self,
        options: ReifyOptions,
        apply_omit: bool,
    ) -> Result<IndexSet<String>, Error> {
        if !self
            .inventory
            .iter()
            .any(|(loc, node)| !loc.is_empty() && node.version().is_empty() && !node.inert())
        {
            return Ok(IndexSet::new());
        }
        let flags = self.calc_dep_flags(Flags::default());
        let mut failed = self.checked_inert(options, &flags, InertPhase::OptionalFailures)?;
        failed.retain(|loc| {
            flags[loc.as_str()].optional && self.inventory.nodes[loc].version().is_empty()
        });
        if apply_omit && (options.omit.dev || options.omit.optional || options.omit.peer) {
            for (loc, node) in self.inventory.iter() {
                // Diff visits package slots, not physical filesystem tops.
                // Omitting a file: link does not mark its target inert.
                if node.version().is_empty()
                    && node.in_node_modules().is_some()
                    && self.should_omit_at(loc, flags[loc], options.omit)
                {
                    failed.insert(loc.to_owned());
                }
            }
        }
        Ok(failed)
    }

    pub(super) fn inert_with_flags(
        &self,
        options: ReifyOptions,
        flags: &indexmap::IndexMap<&str, Flags>,
    ) -> Result<IndexSet<String>, Error> {
        self.checked_inert(options, flags, InertPhase::AfterDiff)
    }

    pub(super) fn checked_inert(
        &self,
        options: ReifyOptions,
        flags: &indexmap::IndexMap<&str, Flags>,
        phase: InertPhase,
    ) -> Result<IndexSet<String>, Error> {
        // npm checks required dependencies on the running host. Only
        // optional packages use the requested os, cpu and libc overrides.
        let host = Environment::current();
        // npm checks optional failures in build-ideal-tree before diff.js
        // marks omitted nodes inert. An omitted consumer still protects its
        // shared descendants during optionalSet, regardless of lock order.
        let mut omitted = Vec::new();
        let mut inert = IndexSet::new();
        for (location, node) in self.inventory.iter() {
            if node.inert() {
                inert.insert(location.to_owned());
                continue;
            }
            let optional = flags[location].optional;
            if phase == InertPhase::OptionalFailures && !optional {
                continue;
            }
            if phase != InertPhase::OptionalFailures
                && self.should_omit_at(location, flags[location], options.omit)
            {
                if phase == InertPhase::AfterDiff {
                    omitted.push(location);
                }
                if !optional {
                    continue;
                }
            }
            if optional && inert.contains(location) {
                continue;
            }
            if let Some(policy) = options.dependency_engines {
                // The CLI checks the project root separately. npm visits
                // both a local link and its target. Omitting the link does
                // not exempt a non-workspace physical top from engine checks.
                if !location.is_empty() && node.package["engines"].is_object() {
                    let version = if node.package["engines"]["node"].is_string() {
                        (policy.node_version)()
                    } else {
                        None
                    };
                    if let Err(err) = modpkg_npm_install_checks::check_engine(
                        &node.package,
                        Some(policy.npm_version),
                        version,
                        policy.force && !optional,
                    ) {
                        if optional {
                            inert.extend(self.optional_set(location, &inert).unwrap());
                            continue;
                        }
                        let error = Error::new(
                            err.code,
                            format!(
                                "{} for {}, required {}",
                                err.message,
                                node.package_name(),
                                err.required
                            ),
                        );
                        // check_engine already applies force to engines.node.
                        // A remaining engines.npm mismatch still obeys strict.
                        if policy.strict {
                            if let Some(runtime) = version.or_else(policy.node_version) {
                                let message = err.engine_message(
                                    node.package_name(),
                                    node.version.as_deref().unwrap_or_default(),
                                    runtime,
                                    policy.npm_version,
                                );
                                return Err(Error::new(err.code, message));
                            }
                            return Err(error);
                        }
                        if let Some(warn) = policy.warn {
                            warn(&error);
                        }
                    }
                }
            }
            let force = options.dependency_engines.is_some_and(|p| p.force) && !optional;
            let environment = if optional {
                options.platform.unwrap_or(host)
            } else {
                host
            };
            if let Err(err) = check_platform(&node.package, force, environment) {
                if !optional {
                    return Err(Error::new(
                        err.code,
                        err.platform_message(&node.pkgid(), environment),
                    ));
                }
                inert.extend(self.optional_set(location, &inert).unwrap());
            }
        }
        inert.extend(omitted.into_iter().map(str::to_owned));
        Ok(inert)
    }
}

impl Arborist {
    pub fn frozen_tree(&self) -> Result<Tree, Error> {
        self.frozen_tree_with_options(ReifyOptions::default())
    }

    pub fn frozen_tree_with_options(&self, options: ReifyOptions) -> Result<Tree, Error> {
        self.read_frozen_tree(options, false)
    }

    /// Plan a dry run without requiring tarball digests needed only for extraction.
    pub fn preview_frozen_tree(&self, options: ReifyOptions) -> Result<Tree, Error> {
        self.read_frozen_tree(options, true)
    }

    pub(super) fn lock_only_hidden(
        &self,
        tree: &Tree,
        options: ReifyOptions,
        inert: &IndexSet<String>,
    ) -> Result<Value, Error> {
        let mut hidden = tree.hidden_lockfile()?;
        if self.omit_registry_resolved {
            tree.omit_registry_urls(&mut hidden);
        }
        if self.linked {
            let base = self.path.canonicalize().map_err(io_error)?;
            let layout = tree.isolated_tree_with_options(&base, options, inert)?;
            hidden = linked::Layout::hidden_for(tree, &layout, &hidden)?;
        }
        Ok(hidden)
    }

    /// npm ci still validates and cleans the project with packageLockOnly,
    /// but Arborist skips the diff and package extraction. The hidden lock
    /// describes the complete ideal tree if node_modules already exists.
    pub fn reify_frozen_lock_only(
        &self,
        options: ReifyOptions,
        mut fetch: impl FnMut(&crate::Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        use crate::signal_handling::ReifyStep;
        self.interrupted(ReifyStep::Prepare)?;
        let mut tree = self.preview_frozen_tree(options)?;
        tree.inflate_legacy(&[], &mut fetch, self.legacy_warnings);
        let root = tree
            .root()
            .ok_or_else(|| Error::new("EUSAGE", "Missing root"))?;
        let declared = workspace::workspace_paths(root);
        let inert = tree.inert(options)?;
        let hidden = self.lock_only_hidden(&tree, options, &inert)?;
        workspace::clean(&self.path, &declared)?;
        self.root_script(&tree, "preinstall", options)?;
        // A hook may have removed or redirected the directory. Check it
        // again before writing, and never follow a replacement symlink.
        let modules = self.path.join("node_modules");
        if workspace::directory(&modules)? {
            let reference = fs::read(self.path.join("package.json")).map_err(io_error)?;
            Tree::write_hidden(&hidden, &modules, &reference)?;
        }
        self.interrupted(ReifyStep::Committed)?;
        self.run_root_postinstall(options)?;
        Ok(tree)
    }

    // npm ci validates the ideal inventory against the lock. Changes to
    // registry edges are possible without new resolutions when every new
    // requirement is satisfied by a reachable package at the root.
    fn frozen_registry_edits(
        &self,
        lock: &std::sync::Arc<Shrinkwrap>,
        pkg: &Value,
    ) -> Result<bool, Error> {
        let mut original = lock.packages[""].clone();
        restore_overrides(&mut original, pkg);
        let mut previous = self.read_virtual_shared(std::sync::Arc::clone(lock), Some(original))?;
        // A removed or newly optional peer cannot require a missing pin.
        // Only retire unresolved registry edges from this validation view.
        // Keep installed providers and all their incoming constraints.
        previous.inventory.nodes[""].edges_out.retain(|name, edge| {
            if edge.kind != crate::EdgeType::Peer
                || edge.to.is_some()
                || edge.override_key.is_some()
                || edge.raw_spec != edge.spec
                || modpkg_node_semver::Range::parse(&edge.spec).is_err()
            {
                return true;
            }
            pkg["peerDependencies"].get(name).is_some()
                && !optional_peer(&pkg["peerDependenciesMeta"][name])
        });
        // A peer-only pin becomes reachable when its optional marker is
        // removed. Check both ranges before counting that provider in the
        // validation graph. The public lock retains its original flags.
        if !self.legacy_peer_deps {
            if let Some(meta) = lock.packages[""]["peerDependenciesMeta"].as_object() {
                for (name, prior) in meta {
                    if !optional_peer(prior)
                        || optional_peer(&pkg["peerDependenciesMeta"][name])
                        || pkg["peerDependencies"].get(name).is_none()
                    {
                        continue;
                    }
                    if !activate_locked_peer(&mut previous, pkg, name) {
                        return Ok(false);
                    }
                }
            }
        }
        self.validate_graph(&previous, true)?;
        let flags = previous.calc_dep_flags(Flags::default());
        let empty = serde_json::Map::new();
        for key in ["dependencies", "devDependencies", "peerDependencies"] {
            if key == "peerDependencies"
                && (self.legacy_peer_deps || same_field(&lock.packages[""], pkg, key))
            {
                continue;
            }
            let old = match lock.packages[""].get(key) {
                None => &empty,
                Some(Value::Object(map)) => map,
                _ => return Ok(false),
            };
            let new = match pkg.get(key) {
                None => &empty,
                Some(Value::Object(map)) => map,
                _ => return Ok(false),
            };
            for (name, spec) in old
                .iter()
                .filter(|(name, spec)| new.get(*name) != Some(*spec))
            {
                if key == "peerDependencies"
                    && !self.install_links
                    && !lock.packages.contains_key(&format!("node_modules/{name}"))
                    && spec.as_str().is_some_and(|s| {
                        super::local::optional_directory_peer(&lock.packages[""], name, s)
                    })
                {
                    continue;
                }
                if !spec
                    .as_str()
                    .is_some_and(|s| modpkg_node_semver::Range::parse(s).is_ok())
                    || pkg["optionalDependencies"].get(name).is_some()
                {
                    return Ok(false);
                }
            }
            for (name, spec) in new
                .iter()
                .filter(|(name, spec)| old.get(*name) != Some(*spec))
            {
                let Some(node) = previous.inventory.get(&format!("node_modules/{name}")) else {
                    // No provider to install. Directory peers here are
                    // declarations only and never authorize a local read.
                    if key == "peerDependencies"
                        && optional_peer(&pkg["peerDependenciesMeta"][name])
                        && spec.as_str().is_some_and(|s| {
                            modpkg_node_semver::Range::parse(s).is_ok()
                                || !self.install_links
                                    && super::local::optional_directory_peer(pkg, name, s)
                        })
                    {
                        continue;
                    }
                    return Ok(false);
                };
                if flags[node.location.as_str()].extraneous
                    || node.target.is_some()
                    || node.package_name() != name
                    || previous.registry_package_names(node) != [name.as_str()]
                    || !node
                        .version
                        .as_deref()
                        .zip(spec.as_str())
                        .is_some_and(|(v, s)| modpkg_node_semver::satisfies(v, s))
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn read_frozen_tree(&self, options: ReifyOptions, preview: bool) -> Result<Tree, Error> {
        let _loading = crate::timing::start_load_trees();
        let mut lock = Shrinkwrap::load(&self.path)?;
        if lock.packages.is_empty() {
            lock.packages.insert(String::new(), serde_json::json!({}));
        }
        lock.validate_install_locations(self.legacy_peer_deps, |_| false)?;
        let pkg = read_manifest(&self.path)?;
        check_supported(&pkg)?;
        crate::package_extensions::PackageExtensions::new(pkg.get("packageExtensions"))?
            .validate_frozen(&lock)?;
        let root = lock
            .packages
            .get("")
            .ok_or_else(|| Error::new("EUSAGE", "Lockfile has no root"))?;
        let edited = !same_field(root, &pkg, "dependencies")
            || !same_field(root, &pkg, "devDependencies")
            || !self.legacy_peer_deps
                && (!same_field(root, &pkg, "peerDependencies")
                    || !same_field(root, &pkg, "peerDependenciesMeta"));
        for key in ["workspaces", "optionalDependencies", "peerDependenciesMeta"] {
            // Legacy mode creates no peer edges. Ordinary peer range edits
            // must pass the same registry checks as production requests.
            if self.legacy_peer_deps && key == "peerDependenciesMeta" {
                continue;
            }
            if !(same_field(root, &pkg, key)
                || key == "peerDependenciesMeta"
                    && (saved_optional_peer(root, &pkg) || saved_optional_peer(&pkg, root)))
            {
                return Err(Error::new("EUSAGE", format!("Lockfile out of sync: {key}")));
            }
        }
        // npm can retain explicitly extraneous descendants of packages
        // removed from the lock. They have no parent to resolve them from.
        let mut orphans = Vec::new();
        for (path, meta) in &lock.packages {
            if meta["extraneous"] != true {
                continue;
            }
            let relative = if path.starts_with("node_modules/") {
                path.as_str()
            } else if let Some((base, _)) = path.split_once("/node_modules/") {
                // Only consider local packages actually linked by this project.
                if !lock.packages.contains_key(base)
                    || !lock
                        .packages
                        .values()
                        .any(|p| p["link"] == true && p["resolved"] == base)
                {
                    continue;
                }
                self.local_package(base)?;
                &path[base.len() + 1..]
            } else {
                continue;
            };
            let offset = path.len() - relative.len();
            if relative
                .match_indices("/node_modules/")
                .any(|(i, _)| !lock.packages.contains_key(&path[..offset + i]))
            {
                validate_parents(relative, |_| true)?;
                orphans.push(path.clone());
            }
        }
        let orphans: Vec<_> = orphans
            .into_iter()
            .filter_map(|path| lock.packages.shift_remove(&path).map(|meta| (path, meta)))
            .collect();
        // All planning views share this immutable input. Their nodes remain
        // independent, including any preview pruned for an edited manifest.
        let mut lock = std::sync::Arc::new(lock);
        if edited && !self.frozen_registry_edits(&lock, &pkg)? {
            return Err(Error::new("EUSAGE", "Lockfile out of sync: dependencies"));
        }
        let mut prepared = None;
        if options.strict_allow_scripts && !options.ignore_scripts && !self.allow_all_scripts {
            let mut candidate =
                self.read_virtual_shared(std::sync::Arc::clone(&lock), Some(pkg.clone()))?;
            if edited {
                candidate.prune_extraneous();
            }
            candidate.preflight_scripts(self, options)?;
            // Preflight only borrows this tree. A pruned preview must never
            // substitute for the full inventory during final validation.
            if !edited {
                prepared = Some(candidate);
            }
        }
        let ValidatedLocals {
            unnamed,
            copies,
            mut peer_edits,
        } = self.validate_lock(&lock, options, &Default::default(), Some(&pkg), preview)?;
        if !peer_edits.is_empty() {
            // Discard the preflight view before editing the private input.
            // Keep the original entries to restore the public snapshot.
            prepared = None;
            let packages = &mut std::sync::Arc::make_mut(&mut lock).packages;
            for (location, meta) in &mut peer_edits {
                std::mem::swap(packages.get_mut(location.as_str()).unwrap(), meta);
            }
        }
        let mut tree = match prepared {
            Some(candidate) => {
                drop(lock);
                candidate
            }
            None => self.read_virtual_shared(lock, Some(pkg))?,
        };
        for location in unnamed {
            if let Some(node) = tree.inventory.nodes.get_mut(&location) {
                node.unnamed_local = true;
            }
        }
        for (location, old) in &peer_edits {
            let live = &tree.inventory.nodes[location].package;
            let mut names = [old, live]
                .into_iter()
                .filter_map(|pkg| pkg["peerDependencies"].as_object())
                .flat_map(|peers| peers.keys());
            if names.any(|name| !linked_peer_valid(&tree, location, old, name)) {
                return Err(Error::new("EUSAGE", format!("Stale peers in {location}")));
            }
        }
        if let Some(original) = &mut tree.original {
            let packages = &mut std::sync::Arc::make_mut(original).packages;
            packages.extend(orphans);
            packages.extend(peer_edits);
        }
        if self.legacy_peer_deps || edited {
            tree.prune_extraneous();
        }
        tree.repair_shadowed_edges()?;
        self.verify_patches(&tree)?;
        self.validate_graph(&tree, true)?;
        // npm ci compares ideal and locked inventories before omissions.
        // A failed optional registry resolution creates an inert ideal
        // node even though the edge itself is valid without a target.
        if self.frozen_locations.is_none() {
            for edge in tree.inventory.nodes[""].edges_out.values() {
                if edge.kind == crate::EdgeType::Optional
                    && edge.to.is_none()
                    && edge.registry_request()
                {
                    return Err(Error::new(
                        "EUSAGE",
                        format!("Missing: {}@ from lock file", edge.name),
                    ));
                }
            }
        }
        // Validate the original link graph first. A different install-links
        // setting changes the materialized tree, never the public lock.
        if !copies.is_empty() {
            for copy in copies {
                tree.inventory.add(copy);
            }
            tree.resolve_edges();
            tree.prune_extraneous();
            tree.mark_project_bundle_members()?;
            self.verify_patches(&tree)?;
            self.validate_graph(&tree, true)?;
            if options.strict_allow_scripts && !options.ignore_scripts && !self.allow_all_scripts {
                tree.preflight_scripts(self, options)?;
            }
        }
        // A clean install trusts peerOptional lock entries but omits providers
        // reachable only through optional peer edges.
        if tree.inventory.iter().any(|(_, n)| {
            n.edges_out
                .values()
                .any(|e| e.kind == crate::EdgeType::PeerOptional)
        }) {
            tree.prune_extraneous();
        }
        Ok(tree)
    }

    fn validate_lock(
        &self,
        lock: &Shrinkwrap,
        options: ReifyOptions,
        overlays: &super::Overlays,
        frozen_manifest: Option<&Value>,
        preview: bool,
    ) -> Result<ValidatedLocals, Error> {
        let mut paths = std::collections::HashSet::new();
        let mut root = Node::for_install(
            "",
            lock.packages
                .get("")
                .ok_or_else(|| Error::new("EUSAGE", "Missing lockfile root"))?
                .clone(),
            self.legacy_peer_deps,
        )?;
        // The public lock omits root overrides. Only the actual manifest
        // can authorize a workspace to redirect a local directory request.
        let frozen = frozen_manifest.is_some();
        if let Some(pkg) = frozen_manifest {
            restore_overrides(&mut root.package, pkg);
        }
        let locals = self.load_locked_local_nodes(&mut root, overlays, frozen.then_some(lock))?;
        let mut peer_edits = Vec::new();
        let workspaces = workspace::workspace_paths(&root);
        let module_paths = workspace::active_paths(
            &root,
            &locals,
            &workspaces,
            lock.packages.keys().map(String::as_str),
        );
        workspace::check(&self.path, &module_paths)?;
        for (location, node) in locals.iter() {
            let meta = lock.packages.get(location).ok_or_else(|| {
                Error::new("EUSAGE", format!("Missing local dependency: {location}"))
            })?;
            if let Some(target) = &node.target {
                if meta["link"] != true || meta["resolved"] != target.as_str() {
                    return Err(Error::new("EINVALIDLOCATION", location));
                }
            } else {
                if meta["link"] == true
                    || meta["name"]
                        .as_str()
                        .is_some_and(|name| name != node.package_name())
                {
                    return Err(Error::new("EINVALIDLOCATION", location));
                }
                check_supported(&node.package)?;
                if !node.is_top() {
                    validate_location(location, lock)?;
                    // A declared root bundle still needs to be packed from
                    // the checked directory. validate_bundle_layout also
                    // checks reachability from the live project manifest.
                    if meta["resolved"] != node.package["resolved"]
                        || meta.get("integrity").is_some()
                        || meta["inBundle"] == true
                            && (location.strip_prefix("node_modules/") != Some(node.name.as_str())
                                || !root.bundles(&node.name)
                                || !root.edges_out.contains_key(&node.name))
                    {
                        return Err(Error::new("EINVALIDLOCATION", location));
                    }
                } else if !node.package["bin"].is_null() && !options.no_bin_links {
                    let base = self.path.join(location).canonicalize().map_err(io_error)?;
                    for (_, src) in modpkg_bin_links::bins(&node.package) {
                        let path = base.join(src);
                        if path.try_exists().map_err(io_error)?
                            && !path.canonicalize().map_err(io_error)?.starts_with(&base)
                        {
                            return Err(Error::new("EINVALIDLOCATION", location));
                        }
                    }
                }
                let peer_edit = frozen
                    && !self.legacy_peer_deps
                    && node.is_top()
                    && !location.starts_with("../")
                    && (workspaces.contains(location) || !self.install_links)
                    && (!same_field(meta, &node.package, "peerDependencies")
                        || !same_field(meta, &node.package, "peerDependenciesMeta"));
                if peer_edit {
                    let Some(edited) = linked_peer_edit(meta, &node.package) else {
                        return Err(Error::new("EUSAGE", format!("Stale peers in {location}")));
                    };
                    peer_edits.push((location.to_owned(), edited));
                }
                for field in [
                    "version",
                    "dependencies",
                    "devDependencies",
                    "peerDependencies",
                    "peerDependenciesMeta",
                    "optionalDependencies",
                ] {
                    // ci links the workspace on disk but reports the locked
                    // version. An incremental install still checks for drift.
                    if frozen && field == "version" && workspaces.contains(location) {
                        continue;
                    }
                    if frozen
                        && (self.legacy_peer_deps || peer_edit)
                        && node.is_top()
                        && matches!(field, "peerDependencies" | "peerDependenciesMeta")
                    {
                        continue;
                    }
                    if !same_field(meta, &node.package, field) {
                        return Err(Error::new("EUSAGE", format!("Stale {field} in {location}")));
                    }
                }
            }
        }
        for (location, meta) in &lock.packages {
            if location.is_empty() {
                check_supported(meta)?;
                continue;
            }
            if !paths.insert(location.to_ascii_lowercase()) {
                return Err(Error::new(
                    "EINVALIDLOCATION",
                    format!("Case collision: {location}"),
                ));
            }
            if let Some(local) = locals.get(location) {
                if local.target.is_some() {
                    if let Some((base, relative)) = workspace::split(location, &module_paths) {
                        if local.target.as_deref() != Some(base) {
                            return Err(Error::new("EINVALIDLOCATION", location));
                        }
                        validate_parents(relative, |key| key == relative)?;
                    } else {
                        validate_location(location, lock)?;
                    }
                }
                continue;
            }
            if !self.linked
                && !self.install_links
                && (meta["link"] == true || meta.get("resolved").is_none())
                && super::archive_links::record(&lock.packages, location)
            {
                continue;
            }
            if !self.linked
                && meta["link"] == true
                && meta["resolved"].as_str().is_some_and(|target| {
                    ancestor_link(location, target)
                        && lock.packages.get(target).is_some_and(|ancestor| {
                            ancestor["link"] != true
                                && ancestor["inBundle"] != true
                                && ancestor["version"].is_string()
                                && ancestor.get("resolved").is_none_or(|v| {
                                    v.as_str().is_some_and(|url| {
                                        url.starts_with("https://") || url.starts_with("http://")
                                    })
                                })
                        })
                })
            {
                validate_location(location, lock)?;
                continue;
            }
            check_supported(meta)?;
            if let Some((base, relative)) = workspace::split(location, &module_paths) {
                validate_parents(relative, |parent| {
                    lock.packages.contains_key(&format!("{base}/{parent}"))
                })?;
            } else {
                validate_location(location, lock)?;
            }
            if location.match_indices("/node_modules/").any(|(i, _)| {
                locals.get(&location[..i]).is_some() && !module_paths.contains(&location[..i])
            }) {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            if meta.get("resolved").is_none() {
                // omit-lockfile-registry-resolved retains integrity. A present
                // but invalid digest must not fall back to registry metadata.
                if meta.get("integrity").is_some_and(|sri| {
                    !sri.as_str()
                        .is_some_and(|raw| modpkg_ssri::Integrity::parse(raw).is_ok())
                }) {
                    return Err(Error::new("EINTEGRITY", location));
                }
                // Verify the registry identity from resolved incoming edges
                // after constructing the graph. Do not infer it from the path.
                continue;
            }
            if let Some(url) = meta["resolved"].as_str().filter(|s| s.starts_with("git+")) {
                let local = url.starts_with("git+file:///");
                let github = url.split_once('#').is_some_and(|(repo, _)| {
                    modpkg_hosted_git_info::github_lock_remote(repo).is_some()
                });
                if !(local || github || url.starts_with("git+https://"))
                    || !url.split_once('#').is_some_and(|(_, sha)| {
                        matches!(sha.len(), 40 | 64) && sha.bytes().all(|c| c.is_ascii_hexdigit())
                    })
                    || !meta["version"].is_string()
                {
                    return Err(Error::new("EINVALIDGIT", location));
                }
                if local {
                    let candidate = std::cell::OnceCell::new();
                    let matches = |edge: &crate::Edge| {
                        edge.raw_spec == edge.spec
                            && edge.raw_spec.starts_with("git+file:///")
                            && candidate
                                .get_or_init(|| {
                                    Node::for_install(location, meta.clone(), self.legacy_peer_deps)
                                })
                                .as_ref()
                                .is_ok_and(|node| node.dep_valid(&edge.raw_spec))
                    };
                    let top = location.strip_prefix("node_modules/");
                    let declared = top
                        .and_then(|name| root.edges_out.get(name))
                        .is_some_and(matches);
                    if !declared
                        && !workspaces.iter().any(|member| {
                            let Some(owner) = locals.get(member) else {
                                return false;
                            };
                            let Some(name) = top.or_else(|| {
                                location
                                    .strip_prefix(member.as_str())?
                                    .strip_prefix("/node_modules/")
                            }) else {
                                return false;
                            };
                            // A member's own installed copy shadows a root slot.
                            // The resolved graph checks the exact incoming edge again.
                            owner.edges_out.get(name).is_some_and(matches)
                                && (top.is_none()
                                    || !lock
                                        .packages
                                        .contains_key(&format!("{member}/node_modules/{name}")))
                        })
                    {
                        return Err(Error::new("EINVALIDGIT", location));
                    }
                }
                continue;
            }
            let local_tarball = meta["resolved"]
                .as_str()
                .filter(|url| url.starts_with("file:"));
            if let Some(spec) = local_tarball {
                self.validate_tarball(spec)?;
            }
            // Only a direct project file request can lack a release
            // version. Keep the separate global bundled-archive exception.
            let unversioned_file = meta.get("version").is_none()
                && local_tarball.is_some_and(|spec| {
                    location
                        .strip_prefix("node_modules/")
                        .and_then(|name| root.edges_out.get(name))
                        .is_some_and(|edge| edge.raw_spec == spec && edge.spec == spec)
                        || !self.global_install
                            && workspaces.iter().any(|member| {
                                locals.get(member).is_some_and(|owner| {
                                    lock.file_declared_by(member, &owner.package, location, spec)
                                })
                            })
                })
                && if self.global_install {
                    self.install_strategy == crate::InstallStrategy::Shallow
                        && !frozen
                        && !super::bundles::names(meta)?.is_empty()
                } else {
                    meta["inBundle"] != true && super::bundles::names(meta)?.is_empty()
                };
            if local_tarball.is_none()
                && !meta["resolved"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://"))
                || !(meta["integrity"].as_str().is_some_and(|s| !s.is_empty())
                    // Unselected packages are never fetched on install -w.
                    // As in a preview, allow an absent digest only there.
                    || (preview || !frozen && self.outside_selection(location))
                        && local_tarball.is_none() && meta.get("integrity").is_none())
                || (meta["version"].as_str().is_none() && !unversioned_file)
            {
                if meta["inBundle"] == true {
                    return Err(Error::new("EINVALIDBUNDLE", location));
                }
                return Err(Error::new(
                    "ENOTSUP",
                    format!("Expected registry metadata for {location}"),
                ));
            }
        }
        let unnamed = locals
            .iter()
            .filter(|(_, node)| node.unnamed_local)
            .map(|(loc, _)| loc.to_owned())
            .collect();
        let mut copies = Vec::new();
        if frozen && self.install_links && self.directories.is_none() {
            for edge in root.edges_out.values() {
                if edge.workspace() || edge.spec != edge.raw_spec {
                    continue;
                }
                let Some(target) = super::local::edge_directory(edge) else {
                    continue;
                };
                let location = format!("node_modules/{}", edge.name);
                let Some(link) = locals.get(&location) else {
                    continue;
                };
                if link.target.as_deref() == Some(target.as_str()) && !workspaces.contains(&target)
                {
                    copies.push(self.directory_copy(&location, &target, link.package.clone())?);
                }
            }
        }
        Ok(ValidatedLocals {
            unnamed,
            copies,
            peer_edits,
        })
    }

    fn validate_graph(&self, tree: &Tree, frozen: bool) -> Result<(), Error> {
        let global_archive = self.global_install
            && self.install_strategy == crate::InstallStrategy::Shallow
            && !frozen
            && tree.original.is_none();
        let deferred = tree.validate_bundle_layout(self.linked && frozen, global_archive)?;
        // A file URL in the lock alone is not an authorization. Trace only
        // matching archive edges from the project, excluding disconnected
        // cycles and file requests originating in registry packages.
        let mut archives = std::collections::HashSet::new();
        let mut pending = vec![tree
            .root()
            .ok_or_else(|| Error::new("EUSAGE", "Missing root"))?];
        pending.extend(
            tree.inventory
                .iter()
                .filter_map(|(_, n)| (n.is_top() && tree.is_workspace(n)).then_some(n)),
        );
        while let Some(parent) = pending.pop() {
            if self.install_links && parent.location.is_empty() {
                for edge in parent.edges_out.values() {
                    if edge.workspace()
                        || edge.spec != edge.raw_spec
                        || !tree.edge_valid(edge)
                        || (super::local::edge_directory(edge).is_none()
                            && !self.directories.as_ref().is_some_and(|dirs| {
                                edge.to
                                    .as_deref()
                                    .and_then(|to| tree.inventory.get(to))
                                    .is_some_and(|target| dirs.matches(edge, parent, target))
                            }))
                    {
                        continue;
                    }
                    if let Some(location) = edge.to.as_deref() {
                        archives.insert(location);
                    }
                }
            }
            for edge in parent
                .edges_out
                .values()
                .filter(|e| super::local::is_tarball(&e.raw_spec))
            {
                let Some(node) = edge.to.as_deref().and_then(|to| tree.inventory.get(to)) else {
                    continue;
                };
                let declared = if parent.location.is_empty() {
                    edge.raw_spec == edge.spec
                } else {
                    super::local::archive_request(&parent.location, &parent.package, &edge.raw_spec)
                        .as_deref()
                        == Some(&edge.spec)
                };
                if declared && node.dep_valid(&edge.spec) && archives.insert(node.location.as_str())
                {
                    pending.push(node);
                }
            }
        }
        let flags = tree.flags_for_install(Flags::default(), true);
        for (location, node) in tree.inventory.iter() {
            if node.inert() {
                continue;
            }
            if !node.is_top()
                && node.package["resolved"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("file:"))
                && !archives.contains(location)
            {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            if !node.is_top()
                && node.target.is_none()
                && !tree.is_archive_member(node)
                && node.package.get("resolved").is_none()
                && !tree.archive_child(node)
            {
                let names = tree.registry_package_names(node);
                if names.len() != 1
                    || names[0] != node.package_name()
                    || !node
                        .version
                        .as_deref()
                        .is_some_and(|v| modpkg_node_semver::valid(v).is_some())
                {
                    return Err(Error::new(
                        "EINVALIDLOCK",
                        format!("Missing registry identity for {location}"),
                    ));
                }
            }
            if node.package["resolved"]
                .as_str()
                .is_some_and(|s| s.starts_with("git+"))
                && !node.edges_in.iter().any(|(from, name)| {
                    let edge = &tree.inventory.nodes[from].edges_out[name];
                    crate::dep_valid::is_git(&edge.spec) && node.dep_valid(&edge.spec)
                })
            {
                return Err(Error::new("EINVALIDGIT", location));
            }
            if flags[location].extraneous && !tree.shadowed_local(location, None) {
                return Err(Error::new(
                    "EUSAGE",
                    format!("Extraneous lock entry: {location}"),
                ));
            }
            if self.unfollowed_sibling(location) {
                continue;
            }
            for edge in node.edges_out.values() {
                edge.check_remote(node.is_top() && tree.is_workspace(node))?;
                if tree.local_bundle_edge(edge)
                    || deferred.contains(location) && node.bundles(&edge.name)
                {
                    continue;
                }
                // Frozen installs trust optional peer ranges in existing locks.
                if (frozen && edge.kind == crate::EdgeType::PeerOptional)
                    || tree.locked_optional_peer(edge)
                {
                    continue;
                }
                if !tree.edge_installable(edge) && !self.check_peer_override(tree, edge)? {
                    return Err(Error::new(
                        "EUSAGE",
                        format!(
                            "Missing or invalid {}@{} at {location}",
                            edge.name, edge.spec
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    // Load archive metadata only after validating all locked locations,
    // origins and direct declarations. Run the full checks before staging.
    fn hydrate_linked_bundles(
        &self,
        tree: &mut Tree,
        options: ReifyOptions,
        mut extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if !self.linked {
            return Ok(());
        }
        let mut pending = Vec::new();
        for (loc, node) in tree.inventory.iter() {
            if tree.implicit_bundle(node)? {
                pending.push(loc.to_owned());
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        let inert = tree.inert(options)?;
        let mut loads = None;
        for loc in pending {
            if inert.contains(&loc) || self.outside_selection(&loc) {
                continue;
            }
            tree.load_bundle(&loc, &mut extract, false, None, &mut loads)?;
        }
        drop(loads);
        self.validate_graph(tree, true)?;
        if options.strict_allow_scripts && !options.ignore_scripts && !self.allow_all_scripts {
            tree.preflight_scripts(self, options)?;
        }
        Ok(())
    }

    pub fn reify(
        &self,
        extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<Tree, Error> {
        self.reify_with_options(ReifyOptions::default(), extract)
    }

    pub fn reify_with_options(
        &self,
        options: ReifyOptions,
        mut extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<Tree, Error> {
        let mut tree = self.frozen_tree_with_options(options)?;
        self.hydrate_linked_bundles(&mut tree, options, &mut extract)?;
        self.install_tree(tree, options, InstallMode::Frozen, 1, None, |jobs| {
            scheduler::serial(jobs, &mut extract)
        })
        .map(|(tree, _)| tree)
    }

    pub fn reify_tree(
        &self,
        tree: Tree,
        options: ReifyOptions,
        mut extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<Tree, Error> {
        self.validate_ideal(&tree, options)?;
        self.install_tree(tree, options, InstallMode::Fresh, 1, None, |jobs| {
            scheduler::serial(jobs, &mut extract)
        })
        .map(|(tree, _)| tree)
    }

    /// Install may reuse an unchanged tree. Frozen CI always takes the clean path.
    /// The boolean reports whether all installed dependencies were reused.
    pub fn reify_incremental(
        &self,
        tree: Tree,
        options: ReifyOptions,
        mut extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<(Tree, bool), Error> {
        self.validate_ideal(&tree, options)?;
        self.install_tree(tree, options, InstallMode::Incremental, 1, None, |jobs| {
            scheduler::serial(jobs, &mut extract)
        })
    }

    /// Independent sibling directories can be populated concurrently. Keep
    /// validation, optional-set handling, and lifecycle events deterministic.
    pub fn reify_parallel(
        &self,
        ideal: Option<Tree>,
        options: ReifyOptions,
        limit: usize,
        extract: impl Fn(&Node, &Path) -> Result<(), Error> + Sync,
    ) -> Result<(Tree, bool), Error> {
        self.reify_parallel_with_metadata(ideal, options, limit, extract, |_| {
            Err(Error::new("ENOTCACHED", "No metadata provider"))
        })
    }

    /// A v1 frozen install needs supplemental metadata before computing platform
    /// omissions and writing its hidden lock. The public lock stays untouched.
    pub fn reify_parallel_with_metadata(
        &self,
        ideal: Option<Tree>,
        options: ReifyOptions,
        limit: usize,
        extract: impl Fn(&Node, &Path) -> Result<(), Error> + Sync,
        fetch: impl FnMut(&crate::Edge) -> Result<Value, Error>,
    ) -> Result<(Tree, bool), Error> {
        self.reify_parallel_with_reuse(
            ideal,
            options,
            limit,
            |node, dest, _| extract(node, dest),
            fetch,
        )
    }

    /// A reuse hint selects an extraction strategy. Source policy, digest
    /// verification and per-destination patching still apply to each alias.
    pub fn reify_parallel_with_reuse(
        &self,
        ideal: Option<Tree>,
        options: ReifyOptions,
        limit: usize,
        extract: impl Fn(&Node, &Path, bool) -> Result<(), Error> + Sync,
        fetch: impl FnMut(&crate::Edge) -> Result<Value, Error>,
    ) -> Result<(Tree, bool), Error> {
        self.reify_parallel_inner(ideal, options, limit, extract, None, fetch)
    }

    /// Supply a registry-authorized, already verified snapshot for comparison.
    /// Returning None always requires the ordinary staging path.
    pub fn reify_parallel_verified(
        &self,
        ideal: Option<Tree>,
        options: ReifyOptions,
        limit: usize,
        extract: impl Fn(&Node, &Path, bool) -> Result<(), Error> + Sync,
        verified: impl Fn(&Node) -> Option<VerifiedContent> + Sync,
        fetch: impl FnMut(&crate::Edge) -> Result<Value, Error>,
    ) -> Result<(Tree, bool), Error> {
        self.reify_parallel_inner(ideal, options, limit, extract, Some(&verified), fetch)
    }

    fn reify_parallel_inner(
        &self,
        ideal: Option<Tree>,
        options: ReifyOptions,
        limit: usize,
        extract: impl Fn(&Node, &Path, bool) -> Result<(), Error> + Sync,
        verified: Option<&VerifyContent<'_>>,
        mut fetch: impl FnMut(&crate::Edge) -> Result<Value, Error>,
    ) -> Result<(Tree, bool), Error> {
        let mode = if ideal.is_some() {
            InstallMode::Incremental
        } else {
            InstallMode::Frozen
        };
        let tree = match ideal {
            Some(t) => {
                self.validate_ideal(&t, options)?;
                t
            }
            None => {
                let mut tree = self.frozen_tree_with_options(options)?;
                self.hydrate_linked_bundles(&mut tree, options, |node, path| {
                    extract(node, path, false)
                })?;
                tree.inflate_legacy(&[], &mut fetch, self.legacy_warnings);
                tree
            }
        };
        let repeated = {
            let mut seen = std::collections::HashMap::new();
            for (_, node) in tree.inventory.iter() {
                if let Some(hint) = node.package["integrity"].as_str().and_then(archive_hint) {
                    let count = seen.entry(hint).or_insert(0u8);
                    *count = count.saturating_add(1);
                }
            }
            // This is an upper bound before platform and dev omissions.
            // Avoid unpacking a third private copy for a pair on Linux and
            // Windows. Each original pin is still independently verified.
            let avoid_pair_seed = cfg!(any(target_os = "linux", windows));
            let minimum = if avoid_pair_seed { 3 } else { 2 };
            seen.into_iter()
                .filter(|(_, count)| *count >= minimum)
                .map(|(hint, _)| hint.into_owned())
                .collect::<std::collections::HashSet<_>>()
        };
        let extract = |node: &Node, dest: &Path| {
            let reuse = node.package["integrity"]
                .as_str()
                .and_then(archive_hint)
                .is_some_and(|hint| repeated.contains(hint.as_ref()));
            extract(node, dest, reuse)
        };
        let mut scheduler = scheduler::Scheduler::new(limit);
        self.install_tree(
            tree,
            options,
            mode,
            scheduler.batch_size(),
            verified,
            |jobs| scheduler.run(jobs, &extract),
        )
    }

    pub fn validate_ideal(&self, tree: &Tree, options: ReifyOptions) -> Result<(), Error> {
        self.check_ideal(tree, options, false)
    }

    /// Read-only install plans may describe registry packages without digests.
    /// The plan carries no authorization to extract or persist those packages.
    pub fn preview_ideal(&self, tree: &Tree, options: ReifyOptions) -> Result<(), Error> {
        self.check_ideal(tree, options, true)
    }

    fn check_ideal(&self, tree: &Tree, options: ReifyOptions, preview: bool) -> Result<(), Error> {
        let lock = Shrinkwrap {
            ancient: false,
            bundle_inference: Default::default(),
            header: Default::default(),
            extra: Default::default(),
            version: 3,
            packages: tree
                .inventory
                .iter()
                .filter(|(_, node)| !node.inert())
                .map(|(key, n)| {
                    (
                        key.to_owned(),
                        n.target.as_deref().map_or_else(
                            || n.package.clone(),
                            |target| serde_json::json!({"link":true,"resolved":target}),
                        ),
                    )
                })
                .collect(),
        };
        self.validate_lock(&lock, options, &tree.overlays, None, preview)?;
        self.verify_patches(tree)?;
        self.validate_graph(tree, tree.trust_optional_peers)
    }

    fn root_script(&self, tree: &Tree, event: &str, options: ReifyOptions) -> Result<(), Error> {
        if options.ignore_scripts || !options.run_root_scripts {
            return Ok(());
        }
        if self.clean_before_scripts && event == "preinstall" {
            return self.run_root_preinstall(options);
        }
        let root = tree
            .root()
            .ok_or_else(|| Error::new("EINVALIDPACKAGEDATA", "Missing root"))?;
        self.run_project_script(&root.package, event, options, true)
    }

    /// Run the project owner's dependency events after a physical change.
    /// Callers provide the live owner manifest, never a lockfile entry.
    pub fn run_dependency_hooks(
        &self,
        project: &Value,
        options: ReifyOptions,
    ) -> Result<(), Error> {
        if !options.ignore_scripts {
            for event in DEPENDENCY_EVENTS {
                if project["scripts"][event].is_string() {
                    let _run = crate::timing::start_node("reify:run", event);
                    self.run_project_script(project, event, options, false)?;
                }
            }
        }
        Ok(())
    }

    fn run_project_script(
        &self,
        package: &Value,
        event: &str,
        options: ReifyOptions,
        inherit: bool,
    ) -> Result<(), Error> {
        let mut opts = self.script_options(&self.path, event, package);
        opts.inherit |= inherit;
        if options.omit.dev {
            opts.env.insert("NODE_ENV".into(), "production".into());
        }
        if let Some(notices) = self.root_script_notices.as_ref().filter(|_| opts.inherit) {
            let mut notify = notices.0.lock().unwrap_or_else(|e| e.into_inner());
            notify(&opts, package);
        }
        // Only CLI owner hooks use foreground signal semantics. The
        // reify guard defers termination until transaction cleanup.
        let result = if inherit && self.root_script_diagnostic.is_some() {
            modpkg_run_script::run_foreground_pkg(&opts, package)
        } else {
            modpkg_run_script::run_script_pkg(&opts, package)
        }
        .map_err(|e| {
            if let (std::io::ErrorKind::NotFound, Some(render), Some(shell)) = (
                e.kind(),
                self.missing_root_shell,
                self.script_shell.as_deref(),
            ) {
                return Error::new("ENOENT", render(shell, &self.path));
            }
            io_error(e)
        })?;
        if result.code != 0 {
            if let Some(render) = self
                .root_script_diagnostic
                .filter(|_| result.signal.is_none())
            {
                return Err(Error::new(
                    "ELIFECYCLE",
                    format!(
                        "command failed\ncode {}\ncommand {}",
                        result.code,
                        render(&opts, package)
                    ),
                ));
            }
            return Err(Error::new(
                "ELIFECYCLE",
                format!("{event} exited with {}", result.code),
            ));
        }
        Ok(())
    }

    /// The extractor must confine all archive writes to its empty destination,
    /// reject symlinks and verify integrity before returning success.
    fn install_tree(
        &self,
        mut tree: Tree,
        options: ReifyOptions,
        mode: InstallMode,
        limit: usize,
        _verified: Option<&VerifyContent<'_>>,
        mut extract: impl FnMut(&[(&Node, PathBuf)]) -> Vec<Result<(), Error>>,
    ) -> Result<(Tree, bool), Error> {
        use crate::signal_handling::ReifyStep;
        let _reify = crate::timing::start("reify");
        self.interrupted(ReifyStep::Prepare)?;
        let incremental = mode == InstallMode::Incremental;
        if mode != InstallMode::Frozen {
            // npm/arborist#252. Only create a missing project on a real
            // install. Never infer ownership or change existing permissions.
            fs::create_dir_all(&self.path).map_err(io_error)?;
        }
        let allow_missing =
            incremental || (mode == InstallMode::Fresh && tree.inventory.iter().len() == 1);
        let creating_manifest = || {
            allow_missing
                && self
                    .path
                    .join("package.json")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        // Remove the entire failed branch from the physical installation.
        // Resolved owners can still have a valid public lock entry.
        let failed: Vec<_> = tree
            .inventory
            .iter()
            .filter(|(_, n)| n.inert())
            .map(|(loc, _)| loc.to_owned())
            .collect();
        if !failed.is_empty() {
            for location in failed {
                tree.inventory.delete(&location);
            }
            tree.resolve_edges();
        }
        if incremental {
            for link in &self.retained_links {
                if tree.inventory.get(&link.location).is_none()
                    && tree
                        .root()
                        .is_some_and(|root| !root.edges_out.contains_key(&link.name))
                {
                    tree.inventory.add(link.clone());
                }
            }
        }
        tree.carry_registry_names();
        let root = tree
            .root()
            .ok_or_else(|| Error::new("EUSAGE", "Missing root"))?;
        let extensions = crate::package_extensions::PackageExtensions::new(
            root.package.get("packageExtensions"),
        )?;
        let declared = workspace::workspace_paths(root);
        let flags = tree.calc_dep_flags(Flags::default());
        let mut inert = tree.inert_with_flags(options, &flags)?;
        // npm/cli reify.js filters the linked diff, but #saveLinkedHiddenLockfile
        // walks the isolated ideal graph. Retain actual omissions separately.
        let mut linked_omissions =
            (self.linked && self.frozen_locations.is_some()).then(|| inert.clone());
        if self.frozen_locations.is_some() {
            inert.extend(
                tree.inventory
                    .iter()
                    .filter(|(loc, _)| self.outside_selection(loc))
                    .map(|(loc, _)| loc.to_owned()),
            );
        }
        let workspaces = workspace::active_paths(
            root,
            &tree.inventory,
            &declared,
            tree.inventory
                .iter()
                .map(|(loc, _)| loc)
                .filter(|loc| !inert.contains(*loc)),
        );
        // Never walk a redirected project installation. Remove only the link
        // itself before preinstall, reuse checks or staging can see its target.
        // Workspace roots still require independent canonical path validation.
        let modules = self.path.join("node_modules");
        if modules.is_symlink() {
            // Resolve the parent only. Resolving node_modules would report
            // the link target and would fail on a dangling link.
            let link_path = self
                .path
                .canonicalize()
                .map_err(io_error)?
                .join("node_modules");
            #[cfg(windows)]
            {
                use std::os::windows::fs::FileTypeExt;
                let meta = modules.symlink_metadata().map_err(io_error)?;
                if meta.file_type().is_symlink_dir() {
                    fs::remove_dir(&modules).map_err(io_error)?;
                } else {
                    fs::remove_file(&modules).map_err(io_error)?;
                }
            }
            #[cfg(not(windows))]
            fs::remove_file(&modules).map_err(io_error)?;
            eprintln!(
                "mod warn reify Removing non-directory {}",
                link_path.display()
            );
        }
        // The root preinstall hook must see a clean tree. When there is
        // no such hook, keep the old installation until integrity checks
        // have succeeded and the staged tree can be published.
        let clean_before_preinstall = self.clean_before_scripts
            && !incremental
            && !options.ignore_scripts
            && options.run_root_scripts
            && tree.root().is_some_and(|root| {
                root.package["scripts"]["preinstall"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            });
        if clean_before_preinstall {
            workspace::clean(&self.path, &declared)?;
        }
        self.root_script(&tree, "preinstall", options)?;
        // install.js dispatches the owner's preinstall first. Check only
        // reachable packages in the pruned ideal tree before extraction.
        if (incremental || (self.linked && mode == InstallMode::Fresh))
            && options.strict_allow_scripts
            && !options.ignore_scripts
            && !self.allow_all_scripts
        {
            tree.preflight_scripts(self, options)?;
        }
        // Only incremental installs compare the proposed layout with the
        // installed tree. Frozen and fresh installs always replace it.
        let compare_linked =
            self.linked && self.frozen_locations.is_none() && self.retained_links.is_empty();
        let diff =
            (incremental && (!self.linked || compare_linked)).then(crate::timing::start_diff_trees);
        let linked_reuse = incremental
            && compare_linked
            && linked::current::reuse(self, &tree, options, &declared, &inert, &flags)?;
        let unchanged = linked_reuse
            || (incremental
                && !self.linked
                && self
                    .path
                    .join("node_modules/.store")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                && (workspaces.is_empty() || self.frozen_locations.is_none())
                && self.reuse_unchanged(&tree, options, &flags, &inert));
        drop(diff);
        if unchanged {
            if !inert.is_empty() {
                for location in &inert {
                    tree.inventory.delete(location);
                }
                tree.resolve_edges();
            }
            // A manually created empty directory may have no cached tree.
            // Keep unrelated files in place and create only the cache.
            let modules = self.path.join("node_modules");
            if tree.inventory.iter().len() == 1
                && modules
                    .join(".package-lock.json")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            {
                let reference = if creating_manifest() {
                    b"{}".to_vec()
                } else {
                    fs::read(self.path.join("package.json")).map_err(io_error)?
                };
                Tree::write_hidden(&tree.hidden_lockfile()?, &modules, &reference)?;
            }
            self.interrupted(ReifyStep::Build)?;
            self.finish_install(&tree, options)?;
            self.installation_committed(options)?;
            return Ok((tree, true));
        }
        let mut staged = Vec::new();
        let mut payload_peers = Vec::new();
        let old_version = tree.original.as_ref().map(|lock| lock.version);
        // With both build operations disabled npm skips the queues. Keep
        // tasks for linked publication and the old-lock peer flag check.
        // Workspace links below still supply their current hidden metadata.
        let queue_payloads = !options.ignore_scripts
            || !options.no_bin_links
            || self.linked
            || (mode != InstallMode::Frozen && matches!(old_version, Some(1 | 2)));

        let sparse = crate::timing::start("reify:createSparse");
        let stage = workspace::sparse_tree(&self.path, workspace::Filesystem, || {
            self.interrupted(ReifyStep::Stage)
        })?;
        drop(sparse);
        let modules = stage.0.join("node_modules");
        let current = self.path.join("node_modules");
        // Our staged install retains unchanged payloads before publication.
        // Include the initial check for a previous tree, but never count
        // extraction time toward the cost of preserving existing files.
        let mut unretire = incremental.then(|| crate::timing::Batch::new("reify:unretire"));
        let check = unretire.as_mut().map(|timer| timer.interval());
        let has_modules =
            incremental && !self.linked && current.symlink_metadata().is_ok_and(|m| m.is_dir());
        let uncached = has_modules
            && current
                .join(".package-lock.json")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        drop(check);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let partial = _verified
            .filter(|_| {
                has_modules
                    && !uncached
                    && options.ignore_scripts
                    && declared.is_empty()
                    && workspaces.is_empty()
                    && !creating_manifest()
            })
            .and_then(|verify| partial::Plan::prepare(self, &tree, &flags, &inert, verify, limit));
        #[cfg(target_os = "macos")]
        let partial = partial.filter(|plan| plan.supported(&current, &stage.0));
        let mut skipped_patches = Vec::new();
        let mut attempted_extraction = false;
        let unpack = crate::timing::start("reify:unpack");
        let mut nodes: Vec<_> = tree
            .inventory
            .iter()
            .filter(|(loc, node)| {
                (loc.starts_with("node_modules/") || workspace::split(loc, &workspaces).is_some())
                    && node.target.is_none()
                    && !tree.archive_child(node)
            })
            .collect();
        nodes.sort_by_key(|(loc, _)| loc.matches('/').count());
        self.interrupted(ReifyStep::Plan)?;
        for level in nodes.chunk_by(|a, b| a.0.matches('/').count() == b.0.matches('/').count()) {
            for batch in level.chunks(limit) {
                let mut jobs = Vec::new();
                let mut reused = std::collections::HashSet::new();
                for &(location, node) in batch {
                    if inert.contains(location) || tree.is_archive_member(node) {
                        continue;
                    }
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    if partial.as_ref().is_some_and(|p| p.retains(location)) {
                        continue;
                    }
                    let dest = stage.0.join(location);
                    // The staging root was created before the first batch.
                    // Scoped and nested packages still need their parents.
                    let parent = dest.parent().unwrap();
                    if parent != modules {
                        fs::create_dir_all(parent).map_err(io_error)?;
                    }
                    fs::create_dir(&dest).map_err(io_error)?;
                    attempted_extraction = true;
                    if uncached {
                        let _reuse = unretire.as_mut().map(|timer| timer.interval());
                        if crate::diff::stage_version_only(&self.path, node, &dest)
                            .map_err(io_error)?
                        {
                            reused.insert(location);
                        }
                    }
                    jobs.push((node, dest));
                }
                let results = if jobs.is_empty() {
                    Vec::new()
                } else if reused.is_empty() {
                    extract(&jobs)
                } else {
                    // Publish results in the original order, including retained siblings.
                    let missing: Vec<_> = jobs
                        .iter()
                        .filter(|(node, _)| !reused.contains(node.location.as_str()))
                        .cloned()
                        .collect();
                    let mut fetched = if missing.is_empty() {
                        Vec::new()
                    } else {
                        extract(&missing)
                    }
                    .into_iter();
                    jobs.iter()
                        .map(|(node, _)| {
                            if reused.contains(node.location.as_str()) {
                                Ok(())
                            } else {
                                fetched.next().expect("one result per job")
                            }
                        })
                        .collect()
                };
                let bundled = batch
                    .iter()
                    .filter(|(_, node)| tree.is_archive_member(node))
                    .map(|(loc, node)| ((*node, stage.0.join(loc)), Ok(())));
                for ((node, dest), result) in jobs.into_iter().zip(results).chain(bundled) {
                    let location = node.location.as_str();
                    if inert.contains(location) {
                        continue;
                    }
                    if let Err(error) = result {
                        if flags[location].optional
                            && matches!(error.code, "EFETCH" | "E404" | "ETAR" | "ENOTCACHED")
                        {
                            inert.extend(tree.optional_set(location, &inert).unwrap());
                            continue;
                        }
                        return Err(error);
                    }
                    if let Err(error) = self.apply_patch(node, &dest) {
                        if self.patch_policy.is_none() || error.code != "EPATCHFAILED" {
                            return Err(error);
                        }
                        if self.linked {
                            return Err(Error::new(
                                "EPATCHFAILED",
                                format!(
                                    "Cannot skip the failed patch for {} under install-strategy=linked",
                                    node.name
                                ),
                            ));
                        }
                        // A failed multi-file patch may have already changed earlier files.
                        // Restore from the same verified source, never from the partial tree.
                        // Archive members have no independent source to restore from.
                        if tree.is_archive_member(node) {
                            return Err(error);
                        }
                        fs::remove_dir_all(&dest).map_err(io_error)?;
                        fs::create_dir(&dest).map_err(io_error)?;
                        extract(&[(node, dest.clone())])
                            .pop()
                            .expect("one result per job")?;
                        skipped_patches.push((location.to_owned(), error));
                    }
                    // A failed optional store package must leave the plan
                    // before native-build detection or any second read. Do
                    // not downgrade integrity, identity or policy failures.
                    let pkg = match read_manifest(&dest) {
                        Err(e)
                            if self.linked
                                && flags[location].optional
                                && store_manifest_failure(&e, &dest) =>
                        {
                            inert.extend(tree.optional_set(location, &inert).unwrap());
                            continue;
                        }
                        Err(error)
                            if error.code == "EJSONPARSE"
                                && options.strict_allow_scripts
                                && !options.ignore_scripts
                                && !self.allow_all_scripts
                                && !flags[location].optional =>
                        {
                            let review = tree.native_review_error(self, node, &dest);
                            return Err(review.unwrap_or(error));
                        }
                        result => result?,
                    };
                    check_supported(&pkg)?;
                    // Validate the effective declarations against the lock,
                    // while preserving the original on-disk package.json.
                    let transformed = match &self.extension_run {
                        Some(run) => run.effective(location, &pkg)?,
                        None => &pkg,
                    };
                    let extended = if node.package.get("packageExtensionsApplied").is_some() {
                        let repaired = extensions
                            .apply(transformed)?
                            .ok_or_else(|| Error::new("EINVALIDPACKAGEDATA", location))?;
                        if repaired.applied != node.package["packageExtensionsApplied"] {
                            return Err(Error::new("EINVALIDPACKAGEDATA", location));
                        }
                        Some(repaired.pkg)
                    } else {
                        None
                    };
                    let effective = extended.as_ref().unwrap_or(transformed);
                    let missing_peers = mode != InstallMode::Frozen
                        && effective["peerDependencies"].is_object()
                        && node.package.get("peerDependencies").is_none()
                        && node.package.get("peerDependenciesMeta").is_none()
                        && match old_version {
                            Some(1) => tree.legacy_registry_pin(node),
                            Some(2) => tree.is_archive_member(node),
                            _ => false,
                        };
                    if missing_peers && !tree.legacy_peer_deps {
                        payload_peers.push((
                            location.to_owned(),
                            effective["peerDependencies"].clone(),
                            effective["peerDependenciesMeta"].clone(),
                        ));
                    }
                    for (field, description) in [
                        ("optionalDependencies", "optional dependencies"),
                        ("peerDependencies", "peer declarations"),
                        ("peerDependenciesMeta", "peer declarations"),
                        ("dependencies", "dependency declarations"),
                    ] {
                        if missing_peers && field.starts_with("peerDependencies") {
                            continue;
                        }
                        if !crate::diff::same_declarations(&effective[field], &node.package[field])
                        {
                            return Err(Error::new(
                                "EINVALIDPACKAGEDATA",
                                format!("Unexpected {description} at {location}"),
                            ));
                        }
                    }
                    // A validated file: request may supply the install name
                    // for a nameless local payload. Node::new inferred that
                    // name from the location, but the archive stays untouched.
                    let inferred_local = pkg.get("name").is_none()
                        && node.package_name() == node.name
                        && !tree.is_archive_member(node)
                        && node.package["resolved"]
                            .as_str()
                            .is_some_and(|spec| spec.starts_with("file:"));
                    if (!inferred_local && pkg["name"] != node.package_name())
                        || pkg["version"] != node.package["version"]
                    {
                        return Err(Error::new("EINVALIDPACKAGEDATA", location));
                    }
                    if uncached
                        && !reused.contains(location)
                        && !tree.is_archive_member(node)
                        && node.package["patched"].is_null()
                        && (options.ignore_scripts
                            || (node.package["hasInstallScript"] != true
                                && !["preinstall", "install", "postinstall"]
                                    .iter()
                                    .any(|event| pkg["scripts"][event].is_string())
                                && !dest.join("binding.gyp").try_exists().map_err(io_error)?))
                    {
                        let _reuse = unretire.as_mut().map(|timer| timer.interval());
                        crate::diff::retain_payload(&self.path, location, &dest, &pkg)
                            .map_err(io_error)?;
                    }
                    let declared = super::bundles::names(&node.package)?;
                    let unexpected =
                        || Error::new("ENOTSUP", format!("Unexpected node_modules at {location}"));
                    if super::bundles::names(&pkg)? != declared {
                        return Err(unexpected());
                    }
                    // Only discard carrier copies in private staging. A
                    // separately pinned direct child will be extracted at
                    // the next depth, before any build queues are created.
                    for name in super::bundles::children(&dest, location)? {
                        let key = format!("{location}/node_modules/{name}");
                        let child = tree.inventory.get(&key).ok_or_else(unexpected)?;
                        if tree.is_archive_member(child) {
                            continue;
                        }
                        let independent = !declared.is_empty()
                            && !node.bundles(&name)
                            && child.target.is_none()
                            && child.package["integrity"].is_string()
                            && node.edges_out.get(&name).is_some_and(|edge| {
                                edge.prod() && edge.to.as_deref() == Some(key.as_str())
                            })
                            && !tree.registry_package_names(child).is_empty();
                        if !independent {
                            return Err(unexpected());
                        }
                        fs::remove_dir_all(dest.join("node_modules").join(name))
                            .map_err(io_error)?;
                    }
                    if queue_payloads {
                        staged.push(super::rebuild::Task {
                            location: location.to_owned(),
                            path: dest,
                            manifest: pkg,
                            metadata: node.package.clone(),
                            flags: flags[location],
                            link: false,
                        });
                    }
                }
            }
        }
        self.interrupted(ReifyStep::Extract)?;
        drop(unpack);
        drop(unretire);
        staged.retain(|task| {
            !inert.contains(&task.location)
                && (self.rebuild_bundle
                    || !tree.is_archive_member(&tree.inventory.nodes[&task.location]))
        });
        for (location, node) in tree.inventory.iter() {
            if let Some(target) = &node.target {
                if inert.contains(location) {
                    continue;
                }
                if ancestor_link(location, target) {
                    if !inert.contains(target) {
                        stage_ancestor_link(&stage.0, location, target)?;
                    }
                    continue;
                }
                if tree
                    .inventory
                    .get(target)
                    .is_some_and(|t| tree.archive_child(t))
                {
                    if !inert.contains(target) {
                        tree.stage_archive_link(&stage.0, node)?;
                    }
                    continue;
                }
                if workspace::split(location, &workspaces).is_some_and(|(base, _)| base == target) {
                    // The parent link already owns the lifecycle queue.
                    super::local::link_directory(location, target, &stage.0, false)?;
                    continue;
                }
                let manifest = if target.is_empty() {
                    let pkg = read_manifest(&self.path)?;
                    if pkg["name"] != node.name {
                        return Err(Error::new("EINVALIDLOCATION", location));
                    }
                    pkg
                } else {
                    self.local_package(target)?.1
                };
                if !self.linked {
                    super::local::link_directory(
                        location,
                        target,
                        &stage.0,
                        workspaces.is_empty(),
                    )?;
                }
                staged.push(super::rebuild::Task {
                    location: location.to_owned(),
                    manifest,
                    path: stage.0.join(location),
                    metadata: serde_json::json!({"resolved":format!("file:{target}")}),
                    flags: super::rebuild::lifecycle_flags(node, &flags),
                    link: true,
                });
            }
        }
        // npm preserves ideal-tree flags when pruning the physical install.
        // A shared dev/optional child remains devOptional after --omit=dev.
        if let Some(omissions) = &mut linked_omissions {
            // Include selected optional packages that failed during extraction.
            omissions.extend(
                inert
                    .iter()
                    .filter(|loc| !self.outside_selection(loc))
                    .cloned(),
            );
        }
        let hidden_inert = linked_omissions.as_ref().unwrap_or(&inert);
        let mut hidden = if payload_peers.is_empty() {
            tree.hidden_lockfile_for(&flags, hidden_inert)?
        } else {
            let original: Vec<_> = staged
                .iter()
                .map(|task| flags[task.location.as_str()])
                .collect();
            tree.restore_payload_peers(payload_peers)?;
            self.validate_graph(&tree, false)?;
            let updated = tree.calc_dep_flags(Flags::default());
            for (task, own) in staged.iter().zip(original) {
                let location = task.location.as_str();
                let node = &tree.inventory.nodes[location];
                if updated[location] != own
                    || super::rebuild::lifecycle_flags(node, &updated) != task.flags
                {
                    return Err(Error::new("EINVALIDPACKAGEDATA", &task.location));
                }
            }
            tree.hidden_lockfile_for(&updated, hidden_inert)?
        };
        if let Some(run) = &self.extension_run {
            run.annotate(&mut hidden, false);
        }
        if !skipped_patches.is_empty() {
            self.recover_patches(&mut tree, &mut hidden, skipped_patches)?;
        }
        if self.omit_registry_resolved {
            tree.omit_registry_urls(&mut hidden);
        }
        // npm ci copies the lock header verbatim, even when packages[""]
        // disagrees. A normal install derives a fresh header from the project.
        if !incremental {
            if let Some(lock) = &tree.original {
                for (key, value) in ["name", "version"].into_iter().zip(&lock.header) {
                    if let Some(value) = value {
                        hidden[key] = value.clone().into();
                    } else if let Some(object) = hidden.as_object_mut() {
                        object.shift_remove(key);
                    }
                }
            }
        }
        // npm ci keeps the virtual tree for reporting but records each
        // linked workspace's current manifest in the installation cache.
        for task in staged.iter().filter(|task| task.link) {
            let Some(target) = tree.inventory.nodes[&task.location].target.as_deref() else {
                continue;
            };
            let Some(meta) = hidden["packages"]
                .get_mut(target)
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            if declared.contains(target) {
                Shrinkwrap::refresh_hidden_workspace(meta, &task.manifest);
            }
            // Legacy ci links the live manifest without loading peer edges.
            // Cache its current declarations, retaining the public lock.
            if mode == InstallMode::Frozen && self.legacy_peer_deps {
                for key in ["peerDependencies", "peerDependenciesMeta"] {
                    let field = &task.manifest[key];
                    if field.as_object().is_some_and(|map| !map.is_empty()) {
                        meta.insert(key.to_owned(), field.clone());
                    } else {
                        meta.shift_remove(key);
                    }
                }
            }
        }
        // npm constructs the isolated proxy graph before pruning omitted
        // nodes. Their identities can contribute to a surviving store key,
        // but only installed packages and links enter the publication plan.
        let mut omitted_links = Vec::new();
        let linked_plan = if self.linked {
            let base = self.path.canonicalize().map_err(io_error)?;
            let full_install = incremental && self.frozen_locations.is_none();
            let prior = full_install.then_some(&mut omitted_links);
            if let Some(omissions) = &linked_omissions {
                // This layout supplies metadata only. Never stage packages,
                // create links or run scripts outside the requested scope.
                let ideal = tree.isolated_layout(&base, options, omissions, None, None)?;
                hidden = linked::Layout::hidden_for(&tree, &ideal, &hidden)?;
            }
            let mut plan = tree.isolated_layout(&base, options, &inert, None, prior)?;
            // A shared store package can be in the member closure while its
            // root symlink is outside the filtered diff. Keep workspace links
            // and links owned by store packages or workspace directories.
            if self
                .frozen_locations
                .as_ref()
                .is_some_and(|selected| !selected.contains(""))
            {
                plan.links.retain(|location, target| {
                    !target.starts_with("node_modules/.store/")
                        || !location.starts_with("node_modules/")
                        || location.contains("/node_modules/")
                });
            }
            // Isolated root metadata includes local fsChildren even when
            // their optional links are omitted. Read it before pruning.
            if linked_omissions.is_none() {
                hidden = linked::Layout::hidden_for(&tree, &plan, &hidden)?;
            }
            Some(plan)
        } else {
            None
        };
        for location in &inert {
            if !location.starts_with("node_modules/")
                && workspace::split(location, &workspaces).is_none()
            {
                tree.inventory.delete(location);
                continue;
            }
            match fs::remove_dir_all(stage.0.join(location)) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(io_error(err)),
                _ => {}
            }
            tree.inventory.delete(location);
        }
        if !inert.is_empty() {
            tree.resolve_edges();
        }
        self.interrupted(ReifyStep::Link)?;
        let creating_manifest = creating_manifest();
        let project = if creating_manifest {
            serde_json::json!({})
        } else {
            read_manifest(&self.path)?
        };
        // Unlike install hooks these project scripts also run for add and
        // remove. Only consult the project's own manifest, never lock data.
        let changed = !options.ignore_scripts
            && DEPENDENCY_EVENTS
                .iter()
                .any(|event| project["scripts"][event].is_string())
            && self.dependencies_changed(&tree, incremental)?;
        let finish = || {
            self.interrupted(ReifyStep::Build)?;
            if changed {
                self.run_dependency_hooks(&project, options)?;
            }
            self.finish_install(&tree, options)?;
            self.interrupted(ReifyStep::Build)
        };
        if let Some(plan) = linked_plan {
            let layout = linked::Layout {
                plan,
                tree: &tree,
                arb: self,
                options,
                project: &project,
                declared: &declared,
            };
            let unreviewed = layout.publish(
                &stage.0,
                staged,
                hidden,
                incremental,
                &omitted_links,
                finish,
            )?;
            tree.unreviewed_scripts = unreviewed;
            self.installation_committed(options)?;
            return Ok((tree, false));
        }
        let mut active = workspaces.clone();
        if incremental && self.frozen_locations.is_some() {
            active.retain(|name| !self.outside_selection(name));
            workspace::preserve_unselected(self, &stage.0, &mut hidden)?;
            // Untouched workspaces may still consume linked store packages
            // until the first full non-linked install (npm/cli #9615).
            linked::preserve_store(&self.path, &stage.0)?;
        }
        if incremental || clean_before_preinstall {
            let selected = active.intersection(&declared).cloned().collect();
            workspace::preserve_unmanaged(&self.path, &stage.0, &selected, incremental)?;
        }
        let mut failed_scripts = IndexSet::new();
        // Explicitly enabled archive hooks, like workspace hooks, must see
        // their final paths. Restore every directory together on failure.
        let build_bundles = self.allow_all_scripts
            && !options.ignore_scripts
            && !creating_manifest
            && staged
                .iter()
                .any(|task| tree.is_archive_member(&tree.inventory.nodes[&task.location]));
        if !workspaces.is_empty() || build_bundles {
            workspace::check(&self.path, &active)?;
            for path in active.difference(&declared).cloned().collect::<Vec<_>>() {
                if stage.0.join(&path).join("node_modules").is_dir() {
                    workspace::preserve_linked(&self.path, &stage.0, &path)?;
                } else {
                    active.remove(&path);
                }
            }
            workspace::retain_workspace_dirs(&self.path, &stage.0, &active)?;
            for task in &mut staged {
                task.path = self.path.join(&task.location);
            }
            let mut unreviewed = Vec::new();
            workspace::publish(&self.path, &stage.0, &active, || {
                let build = crate::timing::start("reify:build");
                unreviewed = tree
                    .build_install_queues(
                        self,
                        staged,
                        options,
                        &project["allowScripts"],
                        Some((&mut failed_scripts, &mut hidden)),
                    )?
                    .unreviewed_scripts;
                drop(build);
                let reference = fs::read(self.path.join("package.json")).map_err(io_error)?;
                Tree::write_hidden(&hidden, &self.path.join("node_modules"), &reference)?;
                finish()
            })?;
            tree.drop_failed_scripts(failed_scripts);
            tree.unreviewed_scripts = unreviewed;
            self.installation_committed(options)?;
            return Ok((tree, false));
        }
        let build = crate::timing::start("reify:build");
        let report = tree.build_install_queues(
            self,
            staged,
            options,
            &project["allowScripts"],
            Some((&mut failed_scripts, &mut hidden)),
        )?;
        drop(build);
        for (location, node) in tree.inventory.iter() {
            if let Some(target) = &node.target {
                if ancestor_link(location, target)
                    || tree
                        .inventory
                        .get(target)
                        .is_some_and(|t| tree.archive_child(t))
                {
                    continue;
                }
                let temp = stage.0.join(location);
                if !temp.is_symlink() {
                    return Err(Error::new("EINVALIDLOCATION", location));
                }
                #[cfg(windows)]
                fs::remove_dir(&temp).map_err(io_error)?;
                #[cfg(not(windows))]
                fs::remove_file(&temp).map_err(io_error)?;
                super::local::link_directory(location, target, &stage.0, false)?;
            }
        }
        // npm saves the hidden lock only if node_modules exists. Avoid
        // publishing the empty staging directory on a dependency-free CI.
        // A failed optional extraction still created node_modules in npm.
        if !attempted_extraction
            && tree.inventory.iter().all(|(_, node)| node.is_top())
            && self
                .path
                .join("node_modules")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            finish()?;
            self.installation_committed(options)?;
            return Ok((tree, false));
        }
        {
            let reference = if creating_manifest {
                b"{}".to_vec()
            } else {
                fs::read(self.path.join("package.json")).map_err(io_error)?
            };
            Tree::write_hidden(&hidden, &modules, &reference)?;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(plan) = partial {
            plan.publish(&current, &modules, finish)?;
        } else {
            workspace::publish(&self.path, &stage.0, &workspaces, finish)?;
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        workspace::publish(&self.path, &stage.0, &workspaces, finish)?;
        tree.drop_failed_scripts(failed_scripts);
        tree.unreviewed_scripts = report.unreviewed_scripts;
        self.installation_committed(options)?;
        Ok((tree, false))
    }

    const POST_INSTALL_EVENTS: [&'static str; 6] = [
        "install",
        "postinstall",
        "prepublish",
        "preprepare",
        "prepare",
        "postprepare",
    ];

    // @npmcli/run-script receives only the owner path. Normalize a fresh
    // copy for the child environment without mutating the tree or lock.
    fn owner_manifest(&self) -> Result<Value, Error> {
        let mut pkg = modpkg_package_json::PackageJson::load_for_normalize(&self.path)
            .map_err(|message| self.owner_read_error(message))?;
        pkg.normalize()
            .map_err(|message| Error::new("EINVALIDPACKAGEDATA", message))?;
        Ok(pkg.content)
    }

    // A previous owner hook may have rewritten or removed the file.
    // Keep read-package diagnostics separate from dependency I/O errors.
    fn owner_read_error(&self, message: String) -> Error {
        if let Some(detail) = message.strip_prefix("EJSONPARSE: ") {
            return Error::new("EJSONPARSE", detail);
        }
        if let Some(detail) = message.strip_prefix("EISDIR: ") {
            return Error::new("EISDIR", detail);
        }
        if message.starts_with("ENOENT: ") {
            let path = self.path.join("package.json");
            let path = std::path::absolute(&path).unwrap_or(path);
            let reason = "Could not read package.json: Error: ENOENT: no such file or directory";
            return Error::new("ENOENT", format!("{reason}, open '{}'", path.display()));
        }
        if message == modpkg_package_json::NO_CONTENT {
            return Error::new("EINVALIDPACKAGEDATA", message);
        }
        Error::new("EIO", message)
    }

    /// npm's CLI runs project hooks even when it skips extraction. Keep
    /// hook execution separate from the side-effect-free preview APIs.
    /// Only the owner's manifest can supply scripts, never a lock entry.
    pub fn run_root_preinstall(&self, options: ReifyOptions) -> Result<(), Error> {
        if options.ignore_scripts || !options.run_root_scripts {
            return Ok(());
        }
        self.run_project_script(&self.owner_manifest()?, "preinstall", options, true)
    }

    pub fn run_root_postinstall(&self, options: ReifyOptions) -> Result<(), Error> {
        if options.ignore_scripts || !options.run_root_scripts {
            return Ok(());
        }
        // npm passes a path rather than a cached package to run-script.
        // Each executed owner hook can add, replace or remove the next
        // script. Avoid rereading the manifest between absent hooks.
        let mut package = self.owner_manifest()?;
        for event in Self::POST_INSTALL_EVENTS {
            if modpkg_run_script::package_script(&self.path, event, &package).is_none() {
                continue;
            }
            self.run_project_script(&package, event, options, true)?;
            // A successful hook may finish after the console handler records
            // an interrupt. Stop before reloading or starting another hook.
            self.interrupted(crate::signal_handling::ReifyStep::Committed)?;
            if event != "postprepare" {
                package = self.owner_manifest()?;
            }
        }
        Ok(())
    }

    fn installation_committed(&self, options: ReifyOptions) -> Result<(), Error> {
        self.interrupted(crate::signal_handling::ReifyStep::Committed)?;
        // npm ci runs owner post hooks after reify has committed. Failing
        // dependency hooks still roll back the staged tree before this point.
        if self.clean_before_scripts {
            self.run_root_postinstall(options)?;
        }
        Ok(())
    }

    fn finish_install(&self, tree: &Tree, options: ReifyOptions) -> Result<(), Error> {
        if self.clean_before_scripts {
            return Ok(());
        }
        for event in Self::POST_INSTALL_EVENTS {
            self.root_script(tree, event, options)?;
        }
        Ok(())
    }
}

impl Tree {
    fn drop_failed_scripts(&mut self, failed: IndexSet<String>) {
        if !failed.is_empty() {
            for location in failed {
                self.inventory.delete(&location);
            }
            self.resolve_edges();
        }
    }
}
