//! Directory specs are live links. Never copy the source, install its
//! dependencies, run its hooks or trust cached scripts as executable input.
use crate::{
    cache::{CommandOptions, cache_key, write_formatted, write_lock},
    local::Directory,
    with_lock,
};
use modpkg_arborist::add_rm_pkg_deps::{SaveType, compare_names};
use modpkg_arborist::{Flags, Node, Shrinkwrap};
use modpkg_npm_package_arg::{npa, relative};
use serde_json::json;
use std::{fs, io, path::Path, sync::atomic::Ordering};

fn directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    if path.symlink_metadata()?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::other("Expected an ordinary npm exec directory"))
    }
}

// Check the installed target, not just the request in package.json.
fn installed_link(modules: &Path, name: &str, source: &Path) -> bool {
    if !modules.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    if let Some((scope, _)) = name.split_once('/') {
        let scope = modules.join(scope);
        if !scope.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    let link = modules.join(name);
    link.is_symlink() && link.canonicalize().is_ok_and(|target| target == source)
}

fn ensure_link(path: &Path, source: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_symlink() && path.canonicalize()? == source => Ok(()),
        Ok(_) => Err(io::Error::other("Unexpected npm exec directory link")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                let parent = path.parent().ok_or_else(invalid)?.canonicalize()?;
                std::os::unix::fs::symlink(relative(&parent, source), path)?;
            }
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(source, path)?;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn invalid() -> io::Error {
    io::Error::other("Invalid npm exec directory package")
}

fn same_requests(old: &serde_json::Value, packages: &[String]) -> io::Result<bool> {
    let mut previous: Vec<String> = serde_json::from_value(old["_npx"]["packages"].clone())?;
    let mut current = packages.to_vec();
    previous.sort();
    current.sort();
    Ok(previous == current)
}

// Keep --call's wrappers private. For executable Unix sources, the
// persistent .bin entry is npm's relative link. Never chmod a live source.
#[cfg(unix)]
fn cache_links(locals: &[Directory], dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let mut seen = std::collections::HashSet::new();
    for local in locals.iter().filter(|p| !p.omitted) {
        let name = local.pkg["name"].as_str().ok_or_else(invalid)?;
        for (bin, file) in modpkg_bin_links::bins(&local.pkg) {
            if !local.root.join(&file).is_file() || !seen.insert(bin.clone()) {
                continue;
            }
            let source = local
                .command(&bin)
                .map_err(io::Error::other)?
                .ok_or_else(invalid)?;
            if source.metadata()?.permissions().mode() & 0o111 == 0 {
                continue;
            }
            let shim = dir.join(bin);
            fs::remove_file(&shim)?;
            symlink(Path::new("..").join(name).join(file), shim)?;
        }
    }
    Ok(())
}

fn same_shims(expected: &Path, bins: &Path) -> io::Result<bool> {
    if fs::read_dir(expected)?.count() != fs::read_dir(bins)?.count() {
        return Ok(false);
    }
    for entry in fs::read_dir(expected)? {
        let entry = entry?;
        let file = bins.join(entry.file_name());
        let Ok(metadata) = file.symlink_metadata() else {
            return Ok(false);
        };
        #[cfg(unix)]
        if entry.file_type()?.is_symlink() {
            if !metadata.is_symlink() || fs::read_link(&file)? != fs::read_link(entry.path())? {
                return Ok(false);
            }
            continue;
        }
        if !metadata.is_file() || metadata.len() != entry.metadata()?.len() {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o777 != 0o700 {
                return Ok(false);
            }
        }
        if fs::read(file)? != fs::read(entry.path())? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Only caller-selected sources supply executables. Shell invocations use
/// their private wrappers, never this persistent, mutable .bin directory.
pub(super) fn prepare(
    cache: &Path,
    locals: &[Directory],
    wrappers: Option<&Path>,
    options: CommandOptions,
) -> io::Result<()> {
    let mut packages = Vec::new();
    let mut dependencies = json!({});
    let mut links = Vec::new();
    for local in locals {
        let name = local.pkg["name"].as_str().ok_or_else(invalid)?;
        if !npa(name, &local.root).is_ok_and(|s| s.name.as_deref() == Some(name)) {
            return Err(invalid());
        }
        let raw = local.root.to_str().ok_or_else(invalid)?;
        let spec = format!("file:{raw}");
        if !dependencies[name].is_null() && dependencies[name] != spec {
            return Err(invalid());
        }
        dependencies[name] = json!(spec);
        packages.push(raw.to_owned());
        links.push((name, local.root.canonicalize()?));
    }
    let install = cache.join(cache_key(&packages));
    directory(cache)?;
    directory(&install)?;
    with_lock(&install.join("concurrency.lock"), |lost| {
        let modules = install.join("node_modules");
        if options.refuse_missing_directories {
            let mut missing = Vec::new();
            for ((name, source), raw) in links.iter().zip(&packages) {
                if !installed_link(&modules, name, source) {
                    missing.push(format!("file:{raw}"));
                }
            }
            if !missing.is_empty() {
                let ids = json!(missing);
                return Err(io::Error::other(format!(
                    "npx canceled due to missing packages and no YES option: {ids}"
                )));
            }
        }
        let manifest = install.join("package.json");
        let base = install.canonicalize()?;
        let mut entries = json!({});
        let kind = options.save_type.unwrap_or(SaveType::Prod);
        let section = kind.section();
        let flags = Flags {
            dev: kind == SaveType::Dev,
            optional: kind == SaveType::Optional,
            peer: matches!(kind, SaveType::Peer | SaveType::PeerOptional),
            ..Flags::default()
        };
        for ((name, source), local) in links.iter().zip(locals) {
            let relative_path = relative(&base, source);
            let value = relative_path.to_str().ok_or_else(invalid)?;
            let value = if cfg!(windows) {
                value.trim_start_matches(r"\\?\").replace('\\', "/")
            } else {
                value.to_owned()
            };
            dependencies[*name] = json!(format!("file:{value}"));
            let node = Node::new(&value, local.pkg.clone()).map_err(io::Error::other)?;
            entries[&value] = Shrinkwrap::meta_from_node(&node, flags).map_err(io::Error::other)?;
            if !local.omitted || local.pkg["version"].as_str().is_some_and(|v| !v.is_empty()) {
                entries[format!("node_modules/{name}")] = json!({"resolved":value,"link":true});
            }
        }
        let mut pkg = json!({});
        pkg[section] = dependencies.clone();
        let mut owner = json!({});
        if options.bundle && !flags.peer {
            let mut bundled: Vec<_> = dependencies.as_object().unwrap().keys().collect();
            bundled.sort_by(|a, b| compare_names(a, b));
            pkg["bundleDependencies"] = json!(bundled);
            owner["bundleDependencies"] = pkg["bundleDependencies"].clone();
        }
        pkg["_npx"] = json!({"packages":packages});
        // npm mirrors optional links into dependencies only in the lock.
        if flags.optional {
            owner["dependencies"] = dependencies.clone();
        }
        owner[section] = dependencies.clone();
        let current = match manifest.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                let old: serde_json::Value = serde_json::from_slice(&fs::read(&manifest)?)?;
                if !same_requests(&old, &packages)? {
                    return Err(invalid());
                }
                old == pkg
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            _ => return Err(invalid()),
        };
        let active = locals.iter().any(|p| !p.omitted);
        if active {
            directory(&modules)?;
        }
        let mut omitted = Vec::new();
        for ((name, source), local) in links.into_iter().zip(locals) {
            if local.omitted {
                omitted.push(format!("node_modules/{name}"));
                continue;
            }
            if let Some((scope, _)) = name.split_once('/') {
                directory(&modules.join(scope))?;
            }
            let link = modules.join(name);
            ensure_link(&link, &source)?;
            if link.canonicalize()? != source || lost.load(Ordering::Acquire) {
                return Err(io::Error::other("ECOMPROMISED"));
            }
        }
        // --no-bin-links still records live links. Do not create wrappers
        // or replace any launcher left by an earlier invocation.
        let has_bins = |p: &Directory| !p.omitted && !modpkg_bin_links::bins(&p.pkg).is_empty();
        if !options.no_bin_links && locals.iter().any(has_bins) {
            let bins = modules.join(".bin");
            directory(&bins)?;
            let generated;
            let expected = if let Some(path) = wrappers.filter(|_| !cfg!(unix)) {
                path
            } else {
                generated = tempfile::tempdir()?;
                for local in locals.iter().filter(|p| !p.omitted) {
                    local.expose(generated.path()).map_err(io::Error::other)?;
                }
                #[cfg(unix)]
                cache_links(locals, generated.path())?;
                generated.path()
            };
            if !same_shims(expected, &bins)? {
                let stage = tempfile::tempdir_in(&install)?;
                let next = stage.path().join("next");
                let old = stage.path().join("previous");
                fs::create_dir(&next)?;
                for entry in fs::read_dir(expected)? {
                    let entry = entry?;
                    let target = next.join(entry.file_name());
                    #[cfg(unix)]
                    if entry.file_type()?.is_symlink() {
                        std::os::unix::fs::symlink(fs::read_link(entry.path())?, target)?;
                        continue;
                    }
                    fs::copy(entry.path(), target)?;
                }
                if lost.load(Ordering::Acquire) {
                    return Err(io::Error::other("ECOMPROMISED"));
                }
                // Do not recursively replace arbitrary directories in a cache
                // that may also have been populated by another package manager.
                for entry in fs::read_dir(&bins)? {
                    if entry?.file_type()?.is_dir() {
                        return Err(invalid());
                    }
                }
                fs::rename(&bins, &old)?;
                if let Err(error) = fs::rename(&next, &bins) {
                    fs::rename(&old, &bins)?;
                    return Err(error);
                }
            }
        }
        if !current {
            let mut temp = tempfile::NamedTempFile::new_in(&install)?;
            serde_json::to_writer_pretty(&mut temp, &pkg)?;
            std::io::Write::write_all(&mut temp, b"\n")?;
            temp.persist(&manifest)?;
        }
        let hash = install
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid)?;
        let mut lock = json!({
            "name": hash,
            "lockfileVersion": 3,
            "requires": true,
            "packages": entries,
        });
        if options.skip_lock {
            lock.as_object_mut().unwrap().shift_remove("name");
        }
        if active {
            if omitted.is_empty() {
                write_lock(&modules, ".package-lock.json", &lock)?;
            } else {
                // A skipped link's source remains on disk. Only its missing
                // node_modules slot is absent from the installation cache.
                let mut hidden = lock.clone();
                let table = hidden["packages"].as_object_mut().unwrap();
                for slot in omitted {
                    table.shift_remove(&slot);
                }
                write_lock(&modules, ".package-lock.json", &hidden)?;
            }
        }
        if options.skip_lock {
            return Ok(());
        }
        let version = options.lockfile_version.unwrap_or(3);
        lock["lockfileVersion"] = version.into();
        if version == 1 {
            lock.as_object_mut().unwrap().shift_remove("packages");
        } else {
            lock["packages"][""] = owner;
        }
        if version < 3 {
            for (name, spec) in dependencies.as_object().unwrap() {
                lock["dependencies"][name] = json!({"version":spec});
            }
        }
        write_formatted(&install, "package-lock.json", &lock, options.compact)?;
        Ok(())
    })
}
