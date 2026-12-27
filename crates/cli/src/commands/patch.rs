//! Native dependency patch commands from npm/cli lib/commands/patch.js.
#[path = "patch_diff.rs"]
mod patch_diff;
mod update;
mod write;
use modpkg_arborist::{
    Arborist, Shrinkwrap,
    patched_dependencies::{match_selector, parse_selector},
};
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa, resolve};
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

fn list() -> Result<(), String> {
    let root = super::prefix::local_prefix()?;
    if !root.join("package.json").try_exists().map_err(msg)? {
        return Ok(());
    }
    let pkg = PackageJson::load(&root)?;
    let Some(map) = pkg.content["patchedDependencies"].as_object() else {
        return Ok(());
    };
    let tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| e.to_string())?;
    let mut counts = HashMap::new();
    let mut ambiguous = HashSet::new();
    for (loc, node) in tree.inventory.iter() {
        if loc.is_empty() || node.target.is_some() {
            continue;
        }
        let Some(v) = node.version.as_deref() else {
            continue;
        };
        match match_selector(map.keys().map(String::as_str), &node.name, v) {
            Ok(Some(k)) => *counts.entry(k).or_insert(0usize) += 1,
            Err(keys) => ambiguous.extend(keys),
            _ => {}
        }
    }
    for (key, value) in map {
        let path = value.as_str().ok_or("Invalid patch path")?;
        if key.chars().chain(path.chars()).any(char::is_control) {
            return Err("Invalid patch entry".into());
        }
        let n = counts.get(key.as_str()).copied().unwrap_or(0);
        let message = if ambiguous.contains(key.as_str()) {
            "error: ambiguous selectors".into()
        } else {
            format!("{n} node{}", if n == 1 { "" } else { "s" })
        };
        println!("{path}\t{key}\t({message})");
    }
    Ok(())
}

fn msg(e: impl ToString) -> String {
    e.to_string()
}

fn target(input: &str, cfg: &Config) -> Result<(String, String), String> {
    let spec = npa(input, Path::new(".")).map_err(msg)?;
    if !matches!(spec.kind, Kind::Range | Kind::Tag | Kind::Version) {
        return Err(format!("EPATCHNONREGISTRY: {input}"));
    }
    let name = spec.name.ok_or("EUSAGE: missing package name")?;
    let tree = Arborist::new(".").load_actual().map_err(msg)?;
    let default = matches!(spec.raw_spec.as_str(), "" | "*" | "latest");
    let mut versions = BTreeSet::new();
    for (loc, node) in tree.inventory.iter() {
        if loc.is_empty() || node.name != name {
            continue;
        }
        let Some(version) = &node.version else {
            continue;
        };
        if !default && !modpkg_node_semver::satisfies(version, &spec.raw_spec) {
            continue;
        }
        if node.target.is_some()
            || node.is_top()
            || node.edges_in.iter().any(|(from, key)| {
                let edge = &tree.inventory.get(from).unwrap().edges_out[key];
                !resolve(Some(key), &edge.spec, Path::new("."))
                    .is_ok_and(|s| s.registry == Some(true))
            })
        {
            return Err(format!("EPATCHNONREGISTRY: {input}"));
        }
        versions.insert(version.clone());
    }
    let version = match versions.len() {
        0 if default => return Err(format!("EPATCHNOTINSTALLED: {name}")),
        0 if spec.kind == Kind::Version => {
            modpkg_node_semver::valid(&spec.raw_spec).ok_or("Invalid version")?
        }
        0 => modpkg_pacote::registry::manifest(cfg, &name, &spec.raw_spec)?["version"]
            .as_str()
            .ok_or("Missing version")?
            .to_string(),
        1 => versions.pop_first().unwrap(),
        _ => {
            return Err(format!(
                "EPATCHAMBIGUOUS: {name} has multiple installed versions {versions:?}"
            ));
        }
    };
    Ok((name, version))
}

fn baseline(name: &str, version: &str, cfg: &Config, dest: &Path) -> Result<(), String> {
    let arb = Arborist::new(".");
    let lock = if Path::new("package-lock.json").try_exists().map_err(msg)? {
        Some(arb.load_virtual_for_install().map_err(msg)?)
    } else {
        None
    };
    let cached = lock.as_ref().and_then(|tree| {
        tree.inventory.iter().find_map(|(loc, n)| {
            (!loc.is_empty()
                && n.name == name
                && n.version.as_deref() == Some(version)
                && n.package["resolved"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://"))
                && n.package["integrity"].is_string())
            .then_some(&n.package)
        })
    });
    let fetched;
    let package = if let Some(package) = cached {
        package
    } else {
        fetched = modpkg_pacote::registry::manifest(cfg, name, version)?;
        &fetched
    };
    let (_, bytes) = super::ci::registry_download(
        cfg,
        name,
        package["resolved"].as_str().ok_or("Missing tarball URL")?,
        package["integrity"].as_str().ok_or("Missing integrity")?,
    )
    .map_err(msg)?;
    modpkg_pacote::extract(&bytes, dest).map_err(msg)?;
    let original = PackageJson::load(dest)?.content;
    if original["name"] != name || original["version"] != version {
        return Err(format!("EMANIFESTMISMATCH: {name}@{version}"));
    }
    Ok(())
}

// Only an explicit CLI flag may replace an edit directory. Reject project roots,
// protected locations, and symlinked ancestors before writing anything.
fn check_edit_path(path: &Path) -> Result<(), String> {
    let root = std::env::current_dir().map_err(msg)?;
    let unsafe_path = || format!("EPATCHUNSAFE: refusing to replace {}", path.display());
    let relative = path.strip_prefix(&root).map_err(|_| unsafe_path())?;
    let mut current = root;
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(unsafe_path());
        };
        let name = name.to_str().ok_or_else(unsafe_path)?;
        if name.starts_with('.')
            || name.ends_with([' ', '.'])
            || name.contains(':')
            || name.eq_ignore_ascii_case("node_modules")
        {
            return Err(unsafe_path());
        }
        current.push(name);
        if current.is_symlink() {
            return Err(unsafe_path());
        }
    }
    if relative.as_os_str().is_empty()
        || path.join(".git").symlink_metadata().is_ok()
        || path.join("node_modules").symlink_metadata().is_ok()
    {
        return Err(unsafe_path());
    }
    Ok(())
}

fn replace_edit(path: &Path, name: &str, version: &str, cfg: &Config) -> Result<(), String> {
    // Finish verifying and extracting the replacement before moving the original.
    let stage = tempfile::tempdir_in(path.parent().ok_or("EPATCHUNSAFE")?).map_err(msg)?;
    let fresh = stage.path().join("fresh");
    let old = stage.path().join("previous");
    fs::create_dir(&fresh).map_err(msg)?;
    baseline(name, version, cfg, &fresh)?;
    check_edit_path(path)?;
    fs::rename(path, &old).map_err(msg)?;
    if let Err(e) = fs::rename(&fresh, path) {
        if let Err(rollback) = fs::rename(&old, path) {
            let retained = stage.keep();
            return Err(format!(
                "EPATCHROLLBACK: {rollback} after {e}, previous directory retained in {}",
                retained.display()
            ));
        }
        return Err(msg(e));
    }
    Ok(())
}

fn add(input: &str, dir: Option<String>, replace: bool, cfg: &Config) -> Result<(), String> {
    let (name, version) = target(input, cfg)?;
    let edit = if let Some(dir) = dir {
        let path = std::path::absolute(dir).map_err(msg)?;
        if replace {
            check_edit_path(&path)?;
        } else if path.is_symlink() {
            return Err("EPATCHUNSAFE: symbolic edit directory".into());
        }
        fs::create_dir_all(&path).map_err(msg)?;
        if fs::read_dir(&path).map_err(msg)?.next().is_some() {
            if !replace {
                return Err("EEXIST: edit directory must be empty".into());
            }
            replace_edit(&path, &name, &version, cfg)?;
        } else {
            baseline(&name, &version, cfg, &path)?;
        }
        path
    } else {
        let tmp = tempfile::Builder::new()
            .prefix("mod-patch-")
            .tempdir()
            .map_err(msg)?;
        let directory = tmp.path().join("package");
        fs::create_dir(&directory).map_err(msg)?;
        baseline(&name, &version, cfg, &directory)?;
        fs::write(
            tmp.path().join(".mod-patch-edit"),
            format!("{name}@{version}"),
        )
        .map_err(msg)?;
        tmp.keep().join("package")
    };
    println!(
        "You can now edit the following directory: {}",
        edit.display()
    );
    println!("When done, run: mod patch commit {}", edit.display());
    Ok(())
}

fn patch_path(path: &str) -> Result<PathBuf, String> {
    if !path.ends_with(".patch") || path.contains(['\\', ':']) || path.chars().any(char::is_control)
    {
        return Err(format!("EPATCHUNSAFE: {path}"));
    }
    let mut file = PathBuf::new();
    for part in Path::new(path).components() {
        if part == Component::CurDir {
            continue;
        }
        let Component::Normal(name) = part else {
            return Err(format!("EPATCHUNSAFE: {path}"));
        };
        let name = name.to_str().unwrap();
        if name.eq_ignore_ascii_case(".git")
            || name.eq_ignore_ascii_case("node_modules")
            || name.ends_with([' ', '.'])
        {
            return Err(format!("EPATCHUNSAFE: {path}"));
        }
        file.push(name);
        if file.is_symlink() {
            return Err(format!("EPATCHUNSAFE: {path}"));
        }
    }
    Ok(file)
}

// Rebuild the ideal tree with the proposed manifest before publishing either file.
fn publish(pkg: &PackageJson, cfg: &Config) -> Result<(), String> {
    publish_mode(pkg, cfg, false)
}
fn publish_mode(pkg: &PackageJson, cfg: &Config, lock_only: bool) -> Result<(), String> {
    let arb = Arborist::new(".")
        .with_allow_unused_patches(lock_only)
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"));
    let lock = if Path::new("package-lock.json").try_exists().map_err(msg)? {
        Some(arb.load_virtual_for_install().map_err(msg)?)
    } else {
        None
    };
    let tree = arb
        .build_ideal_tree_at(pkg.content.clone(), lock.as_ref(), &[], |edge| {
            modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec)
                .map_err(|e| modpkg_arborist::Error::new("EFETCH", e))
        })
        .map_err(msg)?;
    let data = tree.lockfile().map_err(msg)?;
    warn_lock_upgrade(cfg, tree.patch_upgrade_warning(&data));
    let reference = if lock.is_some() {
        "package-lock.json"
    } else {
        "package.json"
    };
    let serialized = Shrinkwrap::render(&data, &fs::read(reference).map_err(msg)?).map_err(msg)?;
    let package = super::install::stage("package.json", &pkg.render()?)?;
    let lock = super::install::stage("package-lock.json", &serialized)?;
    if !lock_only {
        super::ci::reify_quiet(cfg, Some(tree), false, true, "patch")?;
    }
    package.persist("package.json").map_err(msg)?;
    lock.persist("package-lock.json").map_err(msg)?;
    Ok(())
}
pub(super) fn warn_lock_upgrade(cfg: &Config, message: Option<String>) {
    if !matches!(cfg.get("loglevel"), Some("silent" | "error"))
        && let Some(warning) = message
    {
        eprintln!("mod warn shrinkwrap {warning}");
    }
}

pub fn patch(args: &[String]) -> Result<(), String> {
    if args == ["ls"] {
        return list();
    }
    let mut flags = vec![];
    let mut words = vec![];
    let mut dir = None;
    let mut patches = "patches".to_string();
    let mut keep = false;
    let mut replace = false;
    let mut to = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (k, v) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let mut value = || {
            v.map(str::to_owned)
                .or_else(|| it.next().cloned())
                .ok_or("EUSAGE: missing flag value")
        };
        match k {
            "--to" => to = Some(value()?),
            "--edit-dir" => dir = Some(value()?),
            "--patches-dir" => patches = value()?,
            "--keep-edit-dir" => keep = true,
            "--ignore-existing" => {
                replace = match v {
                    None | Some("true") => true,
                    Some("false") => false,
                    _ => return Err("EUSAGE: invalid --ignore-existing value".into()),
                }
            }
            "--cache"
            | "--registry"
            | "--replace-registry-host"
            | "--allow-remote"
            | "--allow-scripts" => flags.push(format!("{k}={}", value()?)),
            "--offline"
            | "--ignore-scripts"
            | "--prefer-offline"
            | "--strict-allow-scripts"
            | "--legacy-peer-deps" => flags.push(arg.clone()),
            _ if k.starts_with('-') => return Err(format!("EUSAGE: unsupported flag {k}")),
            _ => words.push(arg.as_str()),
        }
    }
    let cfg = super::ci::config(&flags)?;
    if cfg.get("dry-run") == Some("true") {
        return Err("ENOTSUP: patch --dry-run".into());
    }
    if matches!(words.first(), Some(&"commit" | &"rm"))
        && cfg.get("strict-allow-scripts") == Some("true")
        && cfg.get("ignore-scripts") != Some("true")
    {
        crate::utils::resolve_allow_scripts::check_project(&cfg)?;
    }
    match words.as_slice() {
        ["add", name] => add(name, dir, replace, &cfg),
        ["commit", edit] => commit(Path::new(edit), &patches, keep, &cfg),
        ["rm", spec] => remove(spec, &cfg),
        ["update", spec] => update::run(spec, to.as_deref(), dir, &patches, &cfg),
        ["update", ..] => Err("EUSAGE: mod patch update <selector> [--to version]".into()),
        [name] if !matches!(*name, "commit" | "rm" | "add") => add(name, dir, replace, &cfg),
        _ => Err("EUSAGE: mod patch add <package> | commit <edit-dir> | rm <package> | ls".into()),
    }
}
fn commit(edit: &Path, patches: &str, keep: bool, cfg: &Config) -> Result<(), String> {
    if edit.is_symlink()
        || !edit
            .join("package.json")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    {
        return Err("EPATCHNOEDITDIR: expected an edit directory with package.json".into());
    }

    let edit = edit.canonicalize().map_err(msg)?;
    let root = fs::canonicalize(".").map_err(msg)?;
    if root.starts_with(&edit) || edit.starts_with(root.join("node_modules")) {
        return Err("EPATCHUNSAFE: use a separate edit directory".into());
    }
    let edited = PackageJson::load(&edit)?.content;
    let name = edited["name"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("Edit directory package.json is missing name or version")?;
    let version = edited["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("Edit directory package.json is missing name or version")?;
    let key = format!("{name}@{version}");
    let spec = npa(&key, &root).map_err(msg)?;
    if spec.name.as_deref() != Some(name)
        || spec.kind != Kind::Version
        || spec.raw_spec != version
        || name.contains(['\\', ':'])
    {
        return Err("EPATCHNONREGISTRY: expected a registry name and version".into());
    }
    let marker = update::marker(&edit, name)?;
    let file = patch_path(&format!("{patches}/{key}.patch"))?;
    let path = file.to_str().ok_or("Invalid path")?.replace('\\', "/");
    if root.join(&file).starts_with(&edit) {
        return Err("EPATCHUNSAFE: patch file inside edit directory".into());
    }
    let tmp = tempfile::tempdir().map_err(msg)?;
    baseline(name, version, cfg, tmp.path())?;
    let patch_diff::Changes {
        diff,
        manifest_changed,
    } = patch_diff::diff(tmp.path(), &edit).map_err(msg)?;
    if diff.is_empty() {
        if manifest_changed {
            eprintln!(
                "mod warn patch only package.json changed in {}, which is not patchable; nothing to commit",
                edit.display()
            );
        } else {
            eprintln!(
                "mod warn patch no changes detected in {}; nothing to commit",
                edit.display()
            );
        }
        return Ok(());
    }
    if manifest_changed {
        eprintln!(
            "mod warn patch changes to package.json are not included in patches and were ignored"
        );
    }
    let mut pkg = PackageJson::load(&root)?;
    let map = &mut pkg.content["patchedDependencies"];
    if map.is_null() {
        *map = serde_json::json!({})
    }
    if !map.is_object() {
        return Err("Expected a patchedDependencies object".into());
    }
    // npm patch commit owns the generated default filename even when
    // a previous patch is not yet registered. Keep custom destinations
    // opt-in and never replace a file registered to another selector.
    let entries = map.as_object().unwrap();
    let shared = entries.iter().any(|(selector, value)| {
        selector != &key
            && value
                .as_str()
                .is_some_and(|p| patch_path(p).as_ref() == Ok(&file))
    });
    let replace =
        !shared && (map[&key] == path || (patches == "patches" && !entries.contains_key(&key)));
    let original = write::previous(&path, replace, fs::read(&file))?;
    map[&key] = Value::String(path.clone());
    let orphan = update::remove_old(map.as_object_mut().unwrap(), marker.as_deref(), &key)?;
    fs::create_dir_all(file.parent().unwrap()).map_err(msg)?;
    let staged = super::install::stage(&path, &diff)?;
    write::publish(
        &file,
        staged,
        original,
        || publish_mode(&pkg, cfg, marker.is_some()),
        |p| fs::remove_file(p),
    )?;
    update::cleanup(orphan);
    if marker.is_some() {
        let _ = fs::remove_file(edit.join(update::MARKER));
    }
    // Keep user-chosen edit directories. Clean up only a generated temporary directory.
    if !keep
        && let Some(parent) = edit.parent()
        && edit.file_name() == Some(std::ffi::OsStr::new("package"))
        && parent.parent() == std::env::temp_dir().canonicalize().ok().as_deref()
        && parent
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("mod-patch-"))
        && fs::read_to_string(parent.join(".mod-patch-edit")).is_ok_and(|record| record == key)
    {
        fs::remove_dir_all(&edit).map_err(msg)?;
        fs::remove_file(parent.join(".mod-patch-edit")).map_err(msg)?;
        let _ = fs::remove_dir(parent);
    }
    println!("Patched {key} -> {path}");
    Ok(())
}

fn remove(input: &str, cfg: &Config) -> Result<(), String> {
    let target = npa(input, Path::new(".")).map_err(msg)?;
    let name = target.name.ok_or("Missing target name")?;
    let mut pkg = PackageJson::load(Path::new("."))?;
    let missing = || format!("EPATCHNOTFOUND: {input}");
    let map = pkg
        .content
        .get_mut("patchedDependencies")
        .and_then(Value::as_object_mut)
        .ok_or_else(missing)?;
    let mut removed = vec![];
    let mut files = BTreeSet::new();
    for (key, path) in map.iter() {
        let (n, s) = parse_selector(key);
        if n == name
            && (target.raw_spec == "*"
                || target.raw_spec.is_empty()
                || s == Some(target.raw_spec.as_str()))
        {
            removed.push(key.to_owned());
            let file = patch_path(path.as_str().ok_or("EPATCHUNSAFE: invalid path")?)?;
            if file.try_exists().map_err(msg)? && !file.is_file() {
                return Err("EPATCHUNSAFE: expected a patch file".into());
            }
            files.insert(file);
        }
    }
    if removed.is_empty() {
        return Err(missing());
    }
    for key in &removed {
        map.shift_remove(key);
    }
    for value in map.values().filter_map(Value::as_str) {
        files.remove(Path::new(value));
    }
    if map.is_empty() {
        pkg.content
            .as_object_mut()
            .unwrap()
            .shift_remove("patchedDependencies");
    }
    publish(&pkg, cfg)?;
    for file in files {
        if let Err(e) = fs::remove_file(&file)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e.to_string());
        }
    }
    println!(
        "Removed patch{}: {}",
        if removed.len() == 1 { "" } else { "es" },
        removed.join(", ")
    );
    Ok(())
}
