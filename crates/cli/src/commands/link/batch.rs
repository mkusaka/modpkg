//! Reify all missing registry requests under a temporary prefix before
//! installing any of them. The caller links only the published paths.
use super::super::install::SAVE_TYPES;
use super::{Config, PackageJson, directory, global_base};
use modpkg_arborist::{Flags, Node, Shrinkwrap};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

fn error(err: io::Error) -> String {
    err.to_string()
}

// Journal new registrations, repaired command sets and completed manifest
// saves. A later error must not remove reused links or replacements.
#[derive(Default)]
pub(super) struct Changes {
    links: Vec<Registration>,
    saved: Vec<Saved>,
    installed: Option<Value>,
}

struct Registration {
    created: bool,
    dest: PathBuf,
    source: PathBuf,
    parent: PathBuf,
    bins: Option<(serde_json::Value, bool)>,
}

struct Saved {
    path: PathBuf,
    before: Option<String>,
    written: String,
}

impl Registration {
    fn undo(self) -> io::Result<()> {
        let dest = &self.dest;
        if !dest.is_symlink()
            || dest.parent().unwrap().canonicalize()? != self.parent
            || dest.canonicalize()? != self.source
        {
            return Err(io::Error::other("registration changed"));
        }
        if let Some((manifest, global)) = self.bins {
            // Match literal Unix targets or complete Windows launchers.
            let paths = if global {
                modpkg_bin_links::owned_paths(dest, &manifest)?
            } else {
                modpkg_bin_links::owned_local_paths(dest, &manifest)?
            };
            for path in paths {
                fs::remove_file(path)?;
            }
        }
        if !self.created {
            return Ok(());
        }
        #[cfg(unix)]
        {
            fs::remove_file(dest)
        }
        #[cfg(windows)]
        {
            fs::remove_dir(dest)
        }
    }
}

impl Saved {
    fn undo(self) -> io::Result<()> {
        use io::Write;
        let meta = self.path.symlink_metadata()?;
        if !meta.is_file() || fs::read_to_string(&self.path)? != self.written {
            return Err(io::Error::other("manifest changed"));
        }
        let Some(before) = self.before else {
            return fs::remove_file(self.path);
        };
        let mut temp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        temp.write_all(before.as_bytes())?;
        temp.as_file().set_permissions(meta.permissions())?;
        temp.persist(self.path)?;
        Ok(())
    }
}

// Build metadata from the already reviewed directories. Do not walk
// arbitrary installed symlinks to reconstruct this small change.
fn metadata(location: &str, pkg: Value, flags: Flags) -> Result<Value, String> {
    Node::new(location, pkg)
        .and_then(|node| Shrinkwrap::meta_from_node(&node, flags))
        .map_err(|e| e.to_string())
}

fn record_link(
    lock: &mut Value,
    project: &Path,
    source: &Path,
    pkg: Value,
    flags: Flags,
) -> Result<String, String> {
    let name = pkg["name"].as_str().ok_or("Missing package name")?;
    super::check(name)?;
    let slot = format!("node_modules/{name}");
    let spec = super::file_spec(project, source)?;
    let key = spec.strip_prefix("file:").unwrap();
    lock["packages"][key] = metadata(key, pkg, flags)?;
    lock["packages"][slot] = json!({"resolved":key,"link":true});
    Ok(key.to_owned())
}

// Keep unrelated resolutions, integrity hashes and custom fields. Only the
// slots changed by link and their declared edges have been re-evaluated.
fn merge_lock(
    raw: Option<&str>,
    patch: &Value,
    requested: Option<u64>,
    warn: Option<&Path>,
) -> Result<Value, String> {
    let invalid = "EINVALIDLOCK: incompatible package table";
    let entries = patch["packages"].as_object().ok_or(invalid)?;
    let mut lock = if let Some(raw) = raw {
        let text = raw.trim_start_matches('\u{feff}');
        let mut old: Value = serde_json::from_str(text).map_err(|e| format!("EJSONPARSE: {e}"))?;
        let version = old["lockfileVersion"].as_u64().ok_or(invalid)?;
        // Shrinkwrap.load upgrades v1 to v3 by default but retains v2.
        // Migrate the entire dependency graph before applying our edits.
        if version == 1 && requested != Some(1) {
            if !old["packages"].is_null()
                && old["dependencies"]
                    .as_object()
                    .is_some_and(|d| !d.is_empty())
            {
                return Err(invalid.into());
            }
            // A previous link --lockfile-version=1 can name a sibling.
            // Rebuild only exact, metadata-free matches from the validated
            // request. Never resolve an external path supplied by the lock.
            let mut legacy = old.clone();
            if let Some(deps) = legacy
                .get_mut("dependencies")
                .and_then(Value::as_object_mut)
            {
                for (slot, entry) in entries {
                    if entry["link"] == true
                        && let Some(name) = slot.strip_prefix("node_modules/")
                        && let Some(path) = entry["resolved"].as_str()
                        && path.starts_with("../")
                        && deps.get(name) == Some(&json!({"version":format!("file:{path}")}))
                    {
                        deps.remove(name);
                    }
                }
            }
            let migrated = Shrinkwrap::from_json(legacy).map_err(|e| e.to_string())?;
            let target = requested.unwrap_or(3);
            old["lockfileVersion"] = target.into();
            old["packages"] = Value::Object(migrated.packages);
            if target == 3 {
                old.as_object_mut().unwrap().remove("dependencies");
            }
        } else if version == 2 && requested == Some(3) {
            // v3 omits the redundant compatibility table. Do not discard
            // unmatched resolutions or metadata unique to that table.
            let packages = old["packages"].as_object().ok_or(invalid)?;
            if let Some(legacy) = old.get("dependencies") {
                for (name, entry) in legacy.as_object().ok_or(invalid)? {
                    let slot = format!("node_modules/{name}");
                    let record = packages.get(&slot).ok_or(invalid)?;
                    if record["link"] == true {
                        let path = record["resolved"].as_str().ok_or(invalid)?;
                        if *entry != json!({"version":format!("file:{path}")})
                            || !packages.contains_key(path)
                        {
                            return Err(invalid.into());
                        }
                    } else {
                        for (key, value) in entry.as_object().ok_or(invalid)? {
                            if record.get(key) != Some(value) {
                                return Err(invalid.into());
                            }
                        }
                    }
                }
            }
            old.as_object_mut().unwrap().remove("dependencies");
            old["lockfileVersion"] = 3.into();
            if let Some(path) = warn {
                let cwd = std::env::current_dir()
                    .and_then(|d| d.canonicalize())
                    .map_err(error)?;
                let path = path.canonicalize().map_err(error)?;
                let rel = modpkg_npm_package_arg::relative(&cwd, &path);
                let text = rel.to_string_lossy();
                let file = crate::utils::error_message::terminal(&text);
                eprintln!("mod warn shrinkwrap Converting lock file ({file}) from v2 -> v3");
            }
        } else if !(1..=3).contains(&version) || requested.is_some_and(|v| v != version) {
            // Downgrading requires reconstructing unrelated legacy entries.
            return Err(invalid.into());
        }
        old
    } else {
        json!({"lockfileVersion":requested.unwrap_or(3),"packages":{}})
    };
    for key in ["name", "version", "requires"] {
        if let Some(value) = patch.get(key) {
            lock[key] = value.clone();
        } else {
            lock.as_object_mut().unwrap().remove(key);
        }
    }
    if lock["lockfileVersion"] != 3 {
        // npm's legacy table stores the file spec for the link itself.
        // The target's dev/optional/peer flags belong only to packages.
        if lock["dependencies"].is_null() {
            lock["dependencies"] = json!({});
        }
        let deps = lock["dependencies"].as_object_mut().ok_or(invalid)?;
        for (slot, entry) in entries {
            if entry["link"] == true
                && let Some(name) = slot.strip_prefix("node_modules/")
            {
                let path = entry["resolved"].as_str().ok_or(invalid)?;
                deps.insert(name.into(), json!({"version":format!("file:{path}")}));
            }
        }
        if lock["lockfileVersion"] == 1 {
            lock.as_object_mut().unwrap().remove("packages");
            return Ok(lock);
        }
    }
    let packages = lock["packages"].as_object_mut().ok_or(invalid)?;
    let names = entries.iter().filter_map(|(key, value)| {
        key.strip_prefix("node_modules/")
            .filter(|_| value["link"] == true)
    });
    for (key, entry) in entries {
        if entry.is_null() {
            packages.remove(key);
            continue;
        }
        let Some(old) = packages.get_mut(key) else {
            packages.insert(key.clone(), entry.clone());
            continue;
        };
        if old["link"] != entry["link"] {
            *old = entry.clone();
            continue;
        }
        let fields = old.as_object_mut().ok_or(invalid)?;
        // Fresh manifests are authoritative even when an optional field
        // disappeared since the last link. Keep extension keys and merge
        // dependency groups separately to preserve unrelated declarations.
        for field in [
            "dev",
            "optional",
            "peer",
            "devOptional",
            "extraneous",
            "name",
            "version",
            "license",
            "engines",
            "funding",
            "bin",
            "hasInstallScript",
            "deprecated",
            "cpu",
            "os",
            "libc",
            "workspaces",
            "bundleDependencies",
            "peerDependenciesMeta",
        ] {
            fields.remove(field);
        }
        // An external target is a fresh manifest snapshot. Retain
        // unknown fields but drop declarations removed by the author.
        let external = key.starts_with("../");
        if external {
            fields.remove("acceptDependencies");
        }
        for (_, group) in SAVE_TYPES {
            if external {
                fields.remove(group);
            } else if let Some(value) = fields.get_mut(group) {
                let deps = value.as_object_mut().ok_or(invalid)?;
                for name in names.clone() {
                    deps.remove(name);
                }
                if deps.is_empty() {
                    fields.remove(group);
                }
            }
        }
        for (field, value) in entry.as_object().ok_or(invalid)? {
            if SAVE_TYPES.iter().any(|(_, group)| *group == field.as_str())
                && let Some(old) = fields.get_mut(field)
            {
                old.as_object_mut()
                    .ok_or(invalid)?
                    .extend(value.as_object().ok_or(invalid)?.clone());
            } else {
                fields.insert(field.clone(), value.clone());
            }
        }
    }
    Ok(lock)
}

impl Changes {
    pub(super) fn register(
        &mut self,
        dest: PathBuf,
        source: PathBuf,
        parent: PathBuf,
        bins: Option<(serde_json::Value, bool)>,
        created: bool,
    ) {
        self.links.push(Registration {
            created,
            dest,
            source,
            parent,
            bins,
        });
    }

    pub(super) fn save(&mut self, mut pkg: PackageJson) -> Result<(), String> {
        if pkg.filename.is_symlink() {
            return Err("Refusing symlinked package.json".into());
        }
        let path = pkg.filename.canonicalize().map_err(error)?;
        let before = fs::read_to_string(&path).map_err(error)?;
        let written = pkg.render()?;
        pkg.save().map_err(error)?;
        if written.trim() != before.trim() {
            self.saved.push(Saved {
                path,
                before: Some(before),
                written,
            });
        }
        Ok(())
    }

    // A fresh lock should also describe packages present before the
    // registrations. Use Arborist's normal traversal policy. In particular,
    // do not grant access to arbitrary external links to complete a scan.
    pub(super) fn snapshot_installed(&mut self, project: &Path) {
        let public = project.join("package-lock.json").is_file()
            || project.join("npm-shrinkwrap.json").is_file();
        if public && project.join("node_modules/.package-lock.json").is_file() {
            return;
        }
        self.installed = modpkg_arborist::Arborist::new(project)
            .load_actual()
            .and_then(|tree| tree.hidden_lockfile())
            .ok();
    }

    // Journal both lockfiles alongside package.json. A failed hidden lock
    // must undo the matching public lock, owner saves and new registrations.
    fn write_lock(
        &mut self,
        path: PathBuf,
        lock: &Value,
        manifest: &[u8],
        compact: bool,
        version: Option<u64>,
        warn: bool,
    ) -> Result<(), String> {
        let invalid = || format!("EINVALIDLOCK: {}", path.display());
        let before = match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => Some(fs::read_to_string(&path).map_err(error)?),
            Ok(_) => return Err(invalid()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(error(err)),
        };
        let warning = warn.then_some(path.as_path());
        let mut lock = merge_lock(before.as_deref(), lock, version, warning)?;
        if before.is_none()
            && lock["lockfileVersion"] == 3
            && let Some(installed) = &self.installed
            && let Some(entries) = installed["packages"].as_object()
        {
            let packages = lock["packages"].as_object_mut().unwrap();
            for (location, value) in entries {
                if !location.is_empty() && !packages.contains_key(location) {
                    packages.insert(location.clone(), value.clone());
                }
            }
        }
        let previous = before.as_deref().unwrap_or_default();
        let written = if compact {
            Shrinkwrap::render_compact(&lock)
        } else {
            Shrinkwrap::render_formatted(&lock, manifest, previous.as_bytes())
        }
        .map_err(|e| e.to_string())?;
        if previous == written {
            return Ok(());
        }
        self.publish_file(path, before, written)
    }

    pub(super) fn create_manifest(&mut self, pkg: PackageJson) -> Result<(), String> {
        let written = pkg.render()?;
        self.publish_file(pkg.filename, None, written)
    }

    fn publish_file(
        &mut self,
        path: PathBuf,
        before: Option<String>,
        written: String,
    ) -> Result<(), String> {
        use io::Write;
        let mut builder = tempfile::Builder::new();
        builder.prefix(".link-save-");
        #[cfg(unix)]
        if before.is_none() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut temp = builder.tempfile_in(path.parent().unwrap()).map_err(error)?;
        temp.write_all(written.as_bytes()).map_err(error)?;
        if let Some(previous) = before.as_deref() {
            let meta = path.symlink_metadata().map_err(error)?;
            if !meta.is_file() || fs::read_to_string(&path).map_err(error)? != previous {
                return Err(format!("EINVALIDLOCK: {}", path.display()));
            }
            temp.as_file()
                .set_permissions(meta.permissions())
                .map_err(error)?;
            temp.persist(&path).map_err(|e| error(e.error))?;
        } else {
            temp.persist_noclobber(&path).map_err(|e| error(e.error))?;
        }
        self.saved.push(Saved {
            path,
            before,
            written,
        });
        Ok(())
    }

    pub(super) fn save_links(
        &mut self,
        project: &Path,
        cfg: &Config,
        mut owners: Vec<(&Path, Option<Value>)>,
        sources: &[super::LinkInput],
        save: bool,
        isolated: bool,
    ) -> Result<(), String> {
        let path = project.join("package.json");
        let (manifest, root) = match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => (
                fs::read(path).map_err(error)?,
                PackageJson::load(project)?.content,
            ),
            Err(err) if !save && err.kind() == io::ErrorKind::NotFound => (vec![], json!({})),
            Ok(_) => return Err("Refusing non-file package.json".into()),
            Err(err) => return Err(error(err)),
        };
        let only = cfg.get("package-lock-only") == Some("true");
        let enabled = only || cfg.get("package-lock") != Some("false");
        let public = save && enabled;
        let compact = cfg.get("format-package-lock") == Some("false");
        let mut lock = json!({"lockfileVersion":3,"requires":true,"packages":{}});
        let shrink = project.join("npm-shrinkwrap.json");
        let path = match shrink.symlink_metadata() {
            Ok(_) => shrink,
            Err(err) if err.kind() == io::ErrorKind::NotFound => project.join("package-lock.json"),
            Err(err) => return Err(error(err)),
        };
        // Without --save, npm derives the hidden header from the previous
        // public lock, even when the manifest declares a different version.
        let previous = if enabled && !save && path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            fs::read(&path)
                .ok()
                .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        } else {
            None
        };
        let header = if public {
            Some(&root)
        } else {
            previous.as_ref()
        };
        if let Some(header) = header {
            for field in ["name", "version"] {
                if header[field].as_str().is_some_and(|s| !s.is_empty()) {
                    lock[field] = header[field].clone();
                }
            }
        }

        if public
            && lock.get("name").is_none()
            && let Some(name) = project.file_name().and_then(|s| s.to_str())
        {
            lock["name"] = name.into();
        }
        let members = if public && root.get("workspaces").is_some() {
            modpkg_map_workspaces::map_workspaces(&root, project, &[])
                .map_err(|e| format!("{}: {}", e.code, e))?
        } else {
            Default::default()
        };
        let mut declared = Vec::new();
        let root = owners
            .iter_mut()
            .find(|(dir, _)| *dir == project)
            .and_then(|(_, edited)| edited.take())
            .unwrap_or(root);
        lock["packages"][""] = metadata("", root, Flags::default())?;
        for (dir, edited) in owners {
            let key = if dir == project {
                String::new()
            } else {
                let pkg = match edited {
                    Some(content) => content,
                    None => PackageJson::load(dir)?.content,
                };
                record_link(&mut lock, project, dir, pkg, Flags::default())?
            };
            declared.push(key);
        }
        let mut omitted = Vec::new();
        for input in sources {
            let source = &input.source;
            let pkg = super::source_package(source)?;
            let name = pkg.content["name"].as_str().ok_or("Missing package name")?;
            let mut flags = Flags {
                dev: true,
                optional: true,
                peer: true,
                ..Flags::default()
            };
            for key in &declared {
                use modpkg_arborist::add_rm_pkg_deps::{self as deps, SaveType::*};
                let owner = &mut lock["packages"][key];
                let kind = deps::infer(owner, name);
                if kind == Optional {
                    owner["dependencies"][name] = owner["optionalDependencies"][name].clone();
                }
                flags.dev &= kind == Dev;
                flags.optional &= kind == Optional;
                flags.peer &= matches!(kind, Peer | PeerOptional);
            }
            let omitted_slot = input.omitted.then(|| format!("node_modules/{name}"));
            let versionless = pkg.content["version"].as_str().is_none_or(str::is_empty);
            record_link(&mut lock, project, source, pkg.content, flags)?;
            if let Some(slot) = omitted_slot {
                // Shrinkwrap.commit drops an inert link without a version.
                // The source itself was resolved and stays in the table.
                if !only && !isolated && versionless {
                    lock["packages"][&slot] = Value::Null;
                }
                omitted.push(slot);
            }
        }
        if public {
            let version = super::super::ci::lockfile_version(cfg)?;
            // The public table also records unselected workspaces. Those
            // links are not placed, so exclude them from the hidden lock.
            let mut all = None;
            for (name, dir) in &members {
                let slot = format!("node_modules/{name}");
                if lock["packages"].get(&slot).is_some() {
                    continue;
                }
                let path = dir.canonicalize().map_err(error)?;
                if !path.starts_with(project.canonicalize().map_err(error)?)
                    || path.join("package.json").is_symlink()
                {
                    return Err("EINVALIDLOCATION: invalid workspace path".into());
                }
                let table = all.get_or_insert_with(|| lock.clone());
                let pkg = PackageJson::load(&path)?.content;
                record_link(table, project, &path, pkg, Flags::default())?;
            }
            let table = all.as_ref().unwrap_or(&lock);
            let warn = !matches!(cfg.get("loglevel"), Some("silent" | "error"));
            self.write_lock(path, table, &manifest, compact, version, warn)?;
        }
        if !only && project.join("node_modules").is_dir() {
            // #saveLinkedHiddenLockfile creates a separate, reset
            // Shrinkwrap instead of reusing the public metadata.
            if isolated {
                let fields = lock.as_object_mut().unwrap();
                fields.remove("name");
                fields.remove("version");
            }
            lock["packages"].as_object_mut().unwrap().remove("");
            // The external target remains on disk, even when its symlink
            // was omitted. Only remove the missing slot from the cache.
            for slot in omitted {
                lock["packages"][slot] = Value::Null;
            }
            let hidden = project.join("node_modules/.package-lock.json");
            // Reify passes formatPackageLock only to saveIdealTree.
            // The hidden write uses meta.save() with its default format.
            self.write_lock(hidden, &lock, &manifest, false, Some(3), false)?;
        }
        Ok(())
    }
}

pub(super) fn transaction<T>(
    apply: impl FnOnce(&mut Changes) -> Result<T, String>,
) -> Result<T, String> {
    let mut changes = Changes::default();
    apply(&mut changes).map_err(|mut message| {
        for saved in changes.saved.into_iter().rev() {
            let path = saved.path.clone();
            if let Err(err) = saved.undo() {
                message.push_str(&format!(". Could not restore {}: {err}", path.display()));
            }
        }
        for link in changes.links.into_iter().rev() {
            let path = link.dest.clone();
            if let Err(err) = link.undo() {
                message.push_str(&format!(". Could not unlink {}: {err}", path.display()));
            }
        }
        message
    })
}

/// Bin and man links use paths relative to their containing directories.
/// Keep the same layout when moving the owned entries to the real prefix.
fn destination(prefix: &Path, relative: &Path) -> Result<PathBuf, String> {
    let mut dest = prefix.to_owned();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err("EINVALIDLOCATION: invalid staged link".into());
        };
        directory(&dest)?;
        dest.push(name);
    }
    match dest.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(dest),
        Err(e) => Err(error(e)),
        Ok(_) => Err(format!("EEXIST: {}", dest.display())),
    }
}

// Keep staging alive until local links and saves succeed. A bin entry can
// itself be a symlink, so inspect the entry without following it.
struct Published {
    original: PathBuf,
    target: PathBuf,
    parent: PathBuf,
    meta: fs::Metadata,
}

impl Published {
    fn undo(self) -> io::Result<()> {
        let current = self.target.symlink_metadata()?;
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            current.dev() == self.meta.dev() && current.ino() == self.meta.ino()
        };
        #[cfg(windows)]
        let same = current.created()? == self.meta.created()?;
        if !same
            || current.file_type() != self.meta.file_type()
            || current.len() != self.meta.len()
            || current.modified()? != self.meta.modified()?
            || self.target.parent().unwrap().canonicalize()? != self.parent
        {
            return Err(io::Error::other("published entry changed"));
        }
        fs::rename(self.target, self.original)
    }
}

fn publish(
    prefix: &Path,
    staging: &Path,
    paths: &[PathBuf],
    finish: impl FnOnce(&mut Changes) -> Result<(), String>,
) -> Result<(), String> {
    let mut moved = Vec::new();
    let mut place = || {
        for source in paths {
            let relative = source
                .strip_prefix(staging)
                .map_err(|_| "EINVALIDLOCATION: outside staging prefix")?;
            let target = destination(prefix, relative)?;
            let parent = target.parent().unwrap().canonicalize().map_err(error)?;
            let meta = source.symlink_metadata().map_err(error)?;
            fs::rename(source, &target).map_err(error)?;
            moved.push(Published {
                original: source.clone(),
                target,
                parent,
                meta,
            });
        }
        Ok::<_, String>(())
    };
    // Remove local links first while their symlink targets still exist.
    let result = place().and_then(|()| transaction(finish));
    result.map_err(|mut err| {
        for entry in moved.into_iter().rev() {
            let path = entry.target.clone();
            if let Err(rollback) = entry.undo() {
                let path = path.display();
                err.push_str(&format!(". Could not roll back {path}: {rollback}"));
            }
        }
        err
    })
}

pub(super) fn install(
    config: &Config,
    project: &Path,
    prefix: &Path,
    requests: Vec<&str>,
    finish: impl FnOnce(&mut Changes) -> Result<(), String>,
) -> Result<(), String> {
    if requests.is_empty() {
        return transaction(finish);
    }
    let base = global_base(prefix);
    directory(&base)?;
    let staging = tempfile::tempdir_in(&base).map_err(error)?;
    let stage = global_base(staging.path());
    let mut entries = Vec::new();
    for spec in requests {
        let (name, _) =
            super::super::global::install_for(config, &stage, spec, false, Some(project))?;
        let package = stage.join("node_modules").join(&name);
        if config.get("bin-links") != Some("false") {
            use modpkg_bin_links::{bin_target, get_paths, owned_paths};

            // Keep the global install checks for declared but absent bins.
            let target = base.join("node_modules").join(name);
            let manifest = PackageJson::load(&package)?.content;
            if bin_target(&target, true).map_err(error)?.is_symlink() {
                return Err("EINVALIDLOCATION: global bin symlink".into());
            }
            for bin in get_paths(&target, &manifest, true, true).map_err(error)? {
                if bin.symlink_metadata().is_ok() {
                    return Err(format!("EEXIST: {}", bin.display()));
                }
            }
            entries.extend(owned_paths(&package, &manifest).map_err(error)?);
        }
        entries.push(package);
    }
    publish(prefix, staging.path(), &entries, finish)
}

#[test]
fn late_conflict_keeps_existing_entries_and_retires_only_new_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let stage = tmp.path().join("stage");
    let prefix = tmp.path().join("prefix");
    fs::create_dir_all(stage.join("lib/node_modules/a")).unwrap();
    fs::create_dir_all(stage.join("bin")).unwrap();
    fs::create_dir_all(prefix.join("bin")).unwrap();
    fs::write(prefix.join("bin/b"), "foreign").unwrap();
    fs::write(stage.join("bin/a"), "owned").unwrap();
    fs::write(stage.join("bin/b"), "staged").unwrap();
    let paths = ["bin/a", "lib/node_modules/a", "bin/b"].map(|p| stage.join(p));
    assert!(
        publish(&prefix, &stage, &paths, |_| panic!("unexpected commit"))
            .unwrap_err()
            .contains("EEXIST")
    );
    assert_eq!(fs::read_to_string(prefix.join("bin/b")).unwrap(), "foreign");
    assert!(paths.iter().all(|p| p.exists()));
    assert!(!prefix.join("bin/a").exists());
    assert!(!prefix.join("lib/node_modules/a").exists());
}

#[test]
fn late_error_restores_original_bytes_unless_manifest_changed_again() {
    let before = "{\r\n\t\"name\": \"root\"\r\n}\r\n";
    let foreign = r#"{"name":"replacement"}"#;
    for replaced in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("package.json");
        fs::write(&path, before).unwrap();
        let err = transaction(|changes| {
            let mut pkg = PackageJson::load(tmp.path())?;
            pkg.content["version"] = serde_json::json!("1.0.0");
            changes.save(pkg)?;
            assert_ne!(fs::read_to_string(&path).unwrap(), before);
            if replaced {
                fs::write(&path, foreign).unwrap();
            }
            Err::<(), _>("late conflict".into())
        })
        .unwrap_err();
        assert!(err.starts_with("late conflict"));
        assert_eq!(err.contains("manifest changed"), replaced);
        let expected = if replaced { foreign } else { before };
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn local_failure_retires_registry_package_after_its_link_and_save() {
    let tmp = tempfile::tempdir().unwrap();
    let stage = tmp.path().join("stage");
    let prefix = tmp.path().join("prefix");
    let local = tmp.path().join("node_modules");
    let package = stage.join("node_modules/a");
    let manifest = tmp.path().join("package.json");
    let before = r#"{"name":"app"}"#;
    fs::write(&manifest, before).unwrap();
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("package.json"), r#"{"name":"a"}"#).unwrap();
    let staged = stage.join("bin/a");
    fs::create_dir_all(stage.join("bin")).unwrap();
    fs::write(&staged, "owned").unwrap();
    let paths = [staged, package];
    let source = prefix.join("node_modules/a");
    let err = publish(&prefix, &stage, &paths, |changes| {
        let mode = super::Bins::Disabled;
        super::place_tracked(&source, &local, false, mode, false, changes)?;
        assert!(local.join("a/package.json").is_file());
        let mut pkg = PackageJson::load(tmp.path())?;
        pkg.content["dependencies"] = serde_json::json!({"a":"file:prefix/node_modules/a"});
        changes.save(pkg)?;
        Err("late conflict".into())
    })
    .unwrap_err();
    assert_eq!(err, "late conflict");
    assert!(!local.join("a").is_symlink());
    assert!(!source.exists());
    assert!(!prefix.join("bin/a").exists());
    assert!(paths.iter().all(|p| p.exists()));
    assert_eq!(fs::read_to_string(manifest).unwrap(), before);
}

#[test]
fn rollback_preserves_replaced_commands_and_continues_with_other_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let stage = tmp.path().join("stage");
    let prefix = tmp.path().join("prefix");
    fs::create_dir_all(stage.join("bin")).unwrap();
    let paths = ["a", "b"].map(|name| stage.join("bin").join(name));
    for path in &paths {
        fs::write(path, "owned").unwrap();
    }
    let changed = prefix.join("bin/b");
    let err = publish(&prefix, &stage, &paths, |_| {
        fs::write(&changed, "foreign").unwrap();
        Err("late conflict".into())
    })
    .unwrap_err();
    assert!(err.contains("published entry changed"));
    assert_eq!(fs::read_to_string(changed).unwrap(), "foreign");
    assert!(paths[0].is_file());
    assert!(!prefix.join("bin/a").exists());
}
