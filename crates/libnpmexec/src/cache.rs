//! Registry-only npm exec cache. Resolution and verified extraction use the
//! caller's transport. This module never launches the selected executable.
use crate::{
    strict_allow_scripts_preflight::{self, Candidate, GraphFacts, Policy},
    with_lock,
};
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
    // libnpmexec sorts with localeCompare(..., 'en'), not ASCII order.
    // Punctuation is significant even for valid lowercase registry names.
    sorted.sort_by(|left, right| modpkg_arborist::printable::compare_english(left, right));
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
fn save_lock(dir: &Path, tree: &modpkg_arborist::Tree, manifest: &Value) -> io::Result<()> {
    let mut lock = tree.lockfile_v3().map_err(io::Error::other)?;
    lock["packages"][""] = json!({"dependencies": manifest["dependencies"]});
    write_lock(dir, "package-lock.json", &lock)
}

pub(super) fn write_lock(dir: &Path, name: &str, lock: &Value) -> io::Result<()> {
    let path = dir.join(name);
    let original = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => fs::read(&path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        _ => return Err(io::Error::other("Expected ordinary cache lockfile")),
    };
    let text = modpkg_arborist::Shrinkwrap::render(lock, &original).map_err(io::Error::other)?;
    if text.as_bytes() != original {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(text.as_bytes())?;
        file.persist(path).map_err(|error| error.error)?;
    }
    Ok(())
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
        let mut root = json!({"private":true,"dependencies":{},"_npx":{"packages":packages}});
        let mut names = Vec::new();
        let mut refresh_range = false;
        for (index, raw) in packages.iter().enumerate() {
            let spec = npa(raw, cache).map_err(|e| e.to_string())?;
            let name = spec
                .name
                .filter(|_| matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag))
                .ok_or("Expected a registry package")?;
            if raw.chars().any(char::is_control) {
                return Err("Invalid registry package request".into());
            }
            if names.contains(&name) {
                // An explicitly approved, identical pin is one dependency.
                // Keep the original list for the cache key and _npx.packages.
                if self.prompt.yes == Some(true)
                    && spec.kind == Kind::Version
                    && packages[..index].contains(raw)
                {
                    continue;
                }
                return Err("Invalid registry package request".into());
            }
            refresh_range |= spec.kind == Kind::Range && spec.raw_spec != "*";
            root["dependencies"][&name] = spec.raw_spec.into();
            names.push(name);
        }
        let install = cache.join(cache_key(packages));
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
        let arb = Arborist::new(&install).with_script_policy(self.policy.allow_scripts.clone());
        let mut tree = arb
            .build_ideal_tree_with_bundles(root, None, &[], fetch, &mut extract)
            .map_err(|e| e.to_string())?;
        // npm saves ranges for the selected versions. The original specs
        // remain in _npx.packages and determine the cache directory.
        let mut ranges = Vec::with_capacity(names.len());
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
                ranges.push((
                    name.clone(),
                    Value::String(format!("{save_prefix}{version}")),
                ));
                Ok(format!("{name}@{version}"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        // @npmcli/package-json's update-dependencies sorts the saved keys
        // independently of the request list and the install/prompt order.
        // JSON.stringify enumerates an object's canonical array-index keys
        // numerically first. Numeric-looking names such as "01" are strings.
        let index = |key: &str| modpkg_run_script::array_index(key).unwrap_or(u32::MAX);
        ranges.sort_by(|(a, _), (b, _)| {
            index(a)
                .cmp(&index(b))
                .then_with(|| modpkg_arborist::printable::compare_english(a, b))
        });
        let mut saved = json!({
            "dependencies": Value::Object(ranges.into_iter().collect()),
            "_npx": {"packages": packages}
        });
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
                    let previous = &manifest.content["dependencies"][name];
                    let node = tree.inventory.get(&format!("node_modules/{name}"));
                    if let Some(version) = node.and_then(|node| node.version.as_deref())
                        && let Some(range) = previous.as_str()
                        && range.ends_with(version)
                        && modpkg_node_semver::satisfies(version, range)
                    {
                        saved["dependencies"][name] = previous.clone();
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
            save_lock(&install, &installed, &manifest.content)?;
            consume(&install, &names, cached_alias).map_err(io::Error::other)
        })
        .map_err(|e| e.to_string())
    }
}
