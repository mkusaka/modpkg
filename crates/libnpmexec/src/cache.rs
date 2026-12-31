//! Registry-only npm exec cache. Resolution and verified extraction use the
//! caller's transport. This module never launches the selected executable.
use crate::{
    strict_allow_scripts_preflight::{self, Candidate, GraphFacts, Policy},
    with_lock,
};
use modpkg_arborist::add_rm_pkg_deps::{self, SaveType};
use modpkg_arborist::{Arborist, Edge, Error, Node, ReifyOptions};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

/// npm's first sixteen hexadecimal SHA-512 digits over sorted requests.
pub fn cache_key(packages: &[String]) -> String {
    let mut sorted: Vec<_> = packages.iter().map(String::as_str).collect();
    sorted.sort_by(|a, b| modpkg_arborist::add_rm_pkg_deps::compare_names(a, b));
    let digest = Sha512::digest(sorted.join("\n").as_bytes());
    format!("{digest:x}")[..16].to_owned()
}

#[derive(Default)]
pub struct Prompt {
    pub yes: Option<bool>,
    pub ci: bool,
    pub tty: bool,
}
impl Prompt {
    fn confirm(
        &self,
        packages: &[String],
        ask: impl FnOnce(&str, &str) -> Result<String, String>,
        warn: impl FnOnce(&str, &str),
    ) -> Result<(), String> {
        match self.yes {
            Some(true) => return Ok(()),
            Some(false) => {
                return Err(format!(
                    "npx canceled due to missing packages and no YES option: {}",
                    json!(packages)
                ));
            }
            None => {}
        }
        if !self.tty || self.ci {
            let suffix = if packages.len() == 1 {
                " was"
            } else {
                "s were"
            };
            warn(
                "exec",
                &format!(
                    "The following package{suffix} not found and will be installed: {}",
                    packages.join(", ")
                ),
            );
        } else {
            let answer = ask(
                &format!(
                    "Need to install the following packages:\n{}\nOk to proceed? ",
                    packages.join("\n")
                ),
                "y",
            )?;
            if !answer.trim().to_ascii_lowercase().starts_with('y') {
                return Err("canceled".into());
            }
        }
        Ok(())
    }
}

pub struct RegistryCache<'a> {
    pub path: Option<&'a Path>,
    pub prompt: Prompt,
    pub policy: Policy,
    pub reify: ReifyOptions<'a>,
}
// Publish the cache lock under the same lease as the installed modules.
// An untrusted cache entry must never redirect this write through a link.
fn save_lock(
    dir: &Path,
    tree: &modpkg_arborist::Tree,
    manifest: &Value,
    options: CommandOptions,
) -> io::Result<()> {
    if options.skip_lock {
        return Ok(());
    }
    let mut lock = tree
        .lockfile_for_install(options.lockfile_version, options.omit_registry_resolved)
        .map_err(io::Error::other)?;
    if let Some(packages) = lock.get_mut("packages") {
        let section = options.save_type.unwrap_or(SaveType::Prod).section();
        let mut owner = json!({});
        if let Some(bundled) = manifest.get("bundleDependencies") {
            owner["bundleDependencies"] = bundled.clone();
        }
        // libnpmexec adds resolved manifest IDs to Arborist. The optional
        // production mirror in the lock retains those exact versions.
        if options.save_type == Some(SaveType::Optional)
            && let Some(deps) = manifest[section].as_object()
        {
            for name in deps.keys() {
                let slot = format!("node_modules/{name}");
                if let Some(version) = packages.get(&slot).and_then(|p| p.get("version")) {
                    owner["dependencies"][name] = version.clone();
                }
            }
        }
        owner[section] = manifest[section].clone();
        packages[""] = owner;
    }
    write_formatted(dir, "package-lock.json", &lock, options.compact)
}

pub(super) fn write_lock(dir: &Path, name: &str, lock: &Value) -> io::Result<()> {
    write_formatted(dir, name, lock, false)
}

pub(super) fn write_formatted(
    dir: &Path,
    name: &str,
    lock: &Value,
    compact: bool,
) -> io::Result<()> {
    let path = dir.join(name);
    let (original, permissions) = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => (fs::read(&path)?, Some(meta.permissions())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (Vec::new(), None),
        _ => return Err(io::Error::other("Expected ordinary cache lockfile")),
    };
    let text = if compact {
        modpkg_arborist::Shrinkwrap::render_compact(lock)
    } else {
        modpkg_arborist::Shrinkwrap::render(lock, &original)
    }
    .map_err(io::Error::other)?;
    if text.as_bytes() != original {
        // Match fs.writeFile for a new lock while keeping an existing
        // lock's permissions. Never replace a path created after inspection.
        let mut builder = tempfile::Builder::new();
        builder.prefix(".exec-lock-");
        #[cfg(unix)]
        if permissions.is_none() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut file = builder.tempfile_in(dir)?;
        file.write_all(text.as_bytes())?;
        if let Some(permissions) = permissions {
            let meta = path.symlink_metadata()?;
            if !meta.is_file() || fs::read(&path)? != original {
                return Err(io::Error::other("Cache lockfile changed during save"));
            }
            file.as_file().set_permissions(permissions)?;
            file.persist(path).map_err(|error| error.error)?;
        } else {
            file.persist_noclobber(path).map_err(|error| error.error)?;
        }
    }
    Ok(())
}

/// npm/cli passes the caller's peer settings into its isolated Arborist.
#[derive(Clone, Copy, Default)]
pub struct PeerOptions {
    pub strict: bool,
    pub force: bool,
    pub legacy: bool,
}

impl PeerOptions {
    pub fn apply(self, arb: Arborist) -> Arborist {
        arb.with_strict_peer_deps(self.strict)
            .with_force_peer_deps(self.force)
            .with_legacy_peer_deps(self.legacy)
    }
}

/// libnpmexec forces a real install but forwards the caller's lock options.
#[derive(Clone, Copy, Default)]
pub struct CommandOptions {
    /// An explicit --package with --no may reuse a live directory link,
    /// but cannot materialize a missing package before running the child.
    pub refuse_missing_directories: bool,
    pub peers: PeerOptions,
    pub prefer_dedupe: bool,
    pub install_strategy: modpkg_arborist::InstallStrategy,
    pub save_type: Option<SaveType>,
    pub bundle: bool,
    pub skip_lock: bool,
    pub no_bin_links: bool,
    pub compact: bool,
    pub omit_registry_resolved: bool,
    pub lockfile_version: Option<u64>,
}

impl RegistryCache<'_> {
    /// Install a registry request set into its own npm-compatible directory.
    /// The cache path must be supplied by the application, not the package.
    pub fn prepare(
        &self,
        packages: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
        ask: impl FnOnce(&str, &str) -> Result<String, String>,
        warn: impl FnOnce(&str, &str),
    ) -> Result<PathBuf, String> {
        self.with_install(packages, fetch, extract, ask, warn, |dir, _| {
            Ok(dir.to_owned())
        })
    }

    /// Keep the lease until the consumer exits. Concurrent exec invocations
    /// cannot change a package's scripts or replace the active executable.
    pub fn with_install<T>(
        &self,
        packages: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        extract: impl FnMut(&Node, &Path) -> Result<(), Error>,
        ask: impl FnOnce(&str, &str) -> Result<String, String>,
        warn: impl FnOnce(&str, &str),
        consume: impl FnOnce(&Path, &[String]) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_verified_install(
            packages,
            fetch,
            (extract, |_: &Node, _: &Path| false),
            ask,
            warn,
            consume,
        )
    }

    /// Reuse requires a content check under the execution lease, in addition
    /// to the script preflight and Arborist's normal layout validation.
    pub fn with_verified_install<T>(
        &self,
        packages: &[String],
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        materialize: (
            impl FnMut(&Node, &Path) -> Result<(), Error>,
            impl Fn(&Node, &Path) -> bool,
        ),
        ask: impl FnOnce(&str, &str) -> Result<String, String>,
        warn: impl FnOnce(&str, &str),
        consume: impl FnOnce(&Path, &[String]) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_verified_command(
            (packages, "^"),
            fetch,
            materialize,
            ask,
            warn,
            |dir, names, _| consume(dir, names),
        )
    }

    /// A verified cache hit can supply the original Arborist alias order
    /// when several bin names point to the same installed executable.
    pub fn with_verified_command<T>(
        &self,
        (packages, save_prefix): (&[String], &str),
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        materialize: (
            impl FnMut(&Node, &Path) -> Result<(), Error>,
            impl Fn(&Node, &Path) -> bool,
        ),
        ask: impl FnOnce(&str, &str) -> Result<String, String>,
        warn: impl FnOnce(&str, &str),
        consume: impl FnOnce(&Path, &[String], Option<String>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_verified_command_options(
            (packages, save_prefix, CommandOptions::default()),
            fetch,
            materialize,
            ask,
            warn,
            consume,
        )
    }

    /// Apply peer resolution settings before script preflight and cache reuse.
    pub fn with_verified_command_options<T>(
        &self,
        (packages, save_prefix, options): (&[String], &str, CommandOptions),
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
        (mut extract, verify): (
            impl FnMut(&Node, &Path) -> Result<(), Error>,
            impl Fn(&Node, &Path) -> bool,
        ),
        ask: impl FnOnce(&str, &str) -> Result<String, String>,
        warn: impl FnOnce(&str, &str),
        consume: impl FnOnce(&Path, &[String], Option<String>) -> Result<T, String>,
    ) -> Result<T, String> {
        let cache = self
            .path
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or("Must provide a valid npxCache path")?;
        if packages.is_empty() {
            return Err("No registry packages supplied".into());
        }
        let mut root = json!({"private":true,"_npx":{"packages":packages}});
        let section = options.save_type.unwrap_or(SaveType::Prod).section();
        let mut names = Vec::new();
        let mut refresh_range = false;
        for raw in packages {
            let spec = npa(raw, cache).map_err(|e| e.to_string())?;
            let name = spec
                .name
                .filter(|_| matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag))
                .ok_or("Expected a registry package")?;
            // libnpmexec keeps repeated requests in the cache key, prompt
            // and _npx.packages. Identical specs share one dependency edge.
            // Never silently choose between different selectors for a slot.
            let conflict = names
                .iter()
                .zip(packages)
                .any(|(slot, prev)| slot == &name && prev != raw);
            if conflict || raw.chars().any(char::is_control) {
                return Err("Invalid registry package request".into());
            }
            refresh_range |= spec.kind == Kind::Range && spec.raw_spec != "*";
            add_rm_pkg_deps::add(
                &mut root,
                &[(&name, &spec.raw_spec)],
                options.save_type,
                options.bundle,
            );
            names.push(name);
        }
        let key = cache_key(packages);
        let install = cache.join(&key);
        root["name"] = key.into();
        fs::create_dir_all(cache).map_err(|e| e.to_string())?;
        if !cache.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("Expected an ordinary npm exec cache directory".into());
        }
        match fs::create_dir(&install) {
            Ok(()) => {}
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && install.symlink_metadata().is_ok_and(|m| m.is_dir()) => {}
            Err(e) => return Err(e.to_string()),
        }
        let install = std::path::absolute(&install).map_err(|e| e.to_string())?;
        // Exec uses the invoking configuration for both preflight and
        // rebuild. The persistent cache manifest is never an approval source.
        let mut saved = json!({});
        saved[section] = json!({});
        if let Some(bundled) = root.get("bundleDependencies") {
            saved["bundleDependencies"] = bundled.clone();
        }
        saved["_npx"] = root["_npx"].clone();
        let arb = options.peers.apply(Arborist::new(&install));
        let arb = arb
            .with_install_strategy(options.install_strategy)
            .with_prefer_dedupe(options.prefer_dedupe)
            .with_omit_registry_resolved(options.omit_registry_resolved)
            .with_script_policy(self.policy.allow_scripts.clone());
        let mut tree = arb
            .build_ideal_tree_with_bundles(root, None, &[], fetch, &mut extract)
            .map_err(|e| e.to_string())?;
        if options.skip_lock {
            tree.retain_unsaved_header(None);
        }
        // npm saves ranges for the selected versions. The original specs
        // remain in _npx.packages and determine the cache directory.
        let ids = names
            .iter()
            .map(|name| {
                let node = tree
                    .inventory
                    .get(&format!("node_modules/{name}"))
                    .ok_or("Missing ideal package")?;
                let version = node
                    .version
                    .as_deref()
                    .and_then(modpkg_node_semver::valid)
                    .ok_or("Invalid registry version")?;
                saved[section][name] = format!("{save_prefix}{version}").into();
                Ok(format!("{name}@{version}"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.prompt.confirm(&ids, ask, warn)?;
        with_lock(&install.join("concurrency.lock"), |lost| {
            let opts = ReifyOptions {
                strict_allow_scripts: self.policy.strict_allow_scripts,
                ignore_scripts: self.policy.ignore_scripts
                    || (!self.policy.strict_allow_scripts
                        && !self.policy.allow_scripts.is_object()),
                run_root_scripts: false,
                ..self.reify
            };
            let mut candidates = Some(
                tree.inventory
                    .iter()
                    .map(|(_, node)| Candidate {
                        node,
                        facts: GraphFacts {
                            registry: Some(!node.registry_names.is_empty()),
                            resolved: node.package["resolved"].as_str(),
                            ..Default::default()
                        },
                    })
                    .collect(),
            );
            strict_allow_scripts_preflight::check(&self.policy, &mut candidates, || unreachable!())
                .map_err(io::Error::other)?;
            let file = install.join("package.json");
            let mut manifest = match file.symlink_metadata() {
                Ok(m) if m.is_file() => PackageJson::load(&install).map_err(io::Error::other)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => PackageJson::create(&install),
                _ => return Err(io::Error::other("Expected ordinary cache manifest")),
            };
            let modules = install.join("node_modules");
            let reuse = opts.ignore_scripts
                && modules.symlink_metadata().is_ok_and(|m| m.is_dir())
                && tree
                    .inventory
                    .iter()
                    .filter(|(loc, _)| !loc.is_empty())
                    .all(|(loc, node)| {
                        let path = install.join(loc);
                        path.ancestors()
                            .take_while(|p| *p != install)
                            .all(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
                            && verify(node, &path)
                    });
            // missingFromTree treats a repeated range as a new request.
            // On a verified exact hit npm leaves the prior save prefix
            // intact even when today's CLI flags would save differently.
            if reuse && !refresh_range {
                for name in &names {
                    let previous = &manifest.content[section][name];
                    let node = tree.inventory.get(&format!("node_modules/{name}"));
                    if let Some(version) = node.and_then(|node| node.version.as_deref())
                        && let Some(range) = previous.as_str()
                        && range.ends_with(version)
                        && modpkg_node_semver::satisfies(version, range)
                    {
                        saved[section][name] = previous.clone();
                    }
                }
            }
            manifest.content = saved;
            if lost.load(Ordering::Acquire) {
                return Err(io::Error::other("ECOMPROMISED"));
            }
            manifest.save()?;
            let materialize = |node: &Node, path: &Path| {
                if lost.load(Ordering::Acquire) {
                    return Err(Error::new("ECOMPROMISED", "Lock compromised"));
                }
                extract(node, path)
            };
            let mut cached_alias = None;
            let installed = if reuse {
                // The cache was verified against the requested archives. A
                // changed packument must not rename their installed commands.
                for name in &names {
                    let location = format!("node_modules/{name}");
                    let path = install.join(&location);
                    let pkg = PackageJson::load(&path).map_err(io::Error::other)?;
                    let bin = &pkg.content["bin"];
                    if !refresh_range
                        && names.len() == 1
                        && bin.as_object().is_some_and(|entries| entries.len() > 1)
                        && let Ok(lock) = modpkg_arborist::Shrinkwrap::load_hidden(&install, &tree)
                        && let Some(entry) = lock.packages.get(&location)
                        && &entry["bin"] == bin
                    {
                        cached_alias = crate::get_bin_from_manifest(entry).ok();
                    }
                    if tree
                        .inventory
                        .get(&location)
                        .is_some_and(|node| &node.package["bin"] != bin)
                        && let Some(mut node) = tree.inventory.delete(&location)
                    {
                        node.package["bin"] = bin.clone();
                        tree.inventory.add(node);
                    }
                }
                arb.reify_incremental(tree, opts, materialize)
                    .map(|(tree, _)| tree)
            } else {
                arb.reify_tree(tree, opts, materialize)
            }
            .map_err(io::Error::other)?;
            if lost.load(Ordering::Acquire) {
                return Err(io::Error::other("ECOMPROMISED"));
            }
            // npm skips reify on an exact hit. Use the ordinary renderer
            // to keep the original bytes when the verified graph matches.
            let mut output = options;
            if reuse && !refresh_range {
                output.compact = false;
            }
            save_lock(&install, &installed, &manifest.content, output)?;
            consume(&install, &names, cached_alias).map_err(io::Error::other)
        })
        .map_err(|e| e.to_string())
    }
}

// npm/cli 7acc3775 workspaces/libnpmexec/lib/index.js sorts requests
// with localeCompare('en') before selecting the installation and lease.
#[test]
fn cache_keys_follow_english_punctuation_and_case_order() {
    let mut names = ["demo.x", "demo-x", "demo_x", "demo", "@org/demo"].map(String::from);
    assert_eq!(cache_key(&names), "58f8e23cb602753f");
    names.reverse();
    assert_eq!(cache_key(&names), "58f8e23cb602753f");
    let cases = ["Alpha", "alpha", "A", "a"].map(String::from);
    assert_eq!(cache_key(&cases), "4cee6700ae4865de");
}
