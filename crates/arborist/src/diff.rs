//! Filtered package actions and the no-change branch of lib/diff.js.
mod filtered;
pub use filtered::{DiffAction, DiffBranch, FilteredDiff};

use crate::{Arborist, Flags, ReifyOptions, Tree};
use indexmap::{IndexMap, IndexSet};
use modpkg_bin_links::{bin_target, bins};
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};

/// npm drops empty dependency maps from the lock, even if the archive
/// contains them. Other types and nonempty maps must still compare exactly.
pub(crate) fn same_declarations(a: &Value, b: &Value) -> bool {
    fn empty(v: &Value) -> bool {
        v.is_null() || v.as_object().is_some_and(|m| m.is_empty())
    }
    a == b || (empty(a) && empty(b))
}

pub(crate) fn same_source(a: &Value, b: &Value) -> bool {
    fn integrity(pkg: &Value) -> Option<&str> {
        pkg["integrity"]
            .as_str()
            .or_else(|| pkg["_integrity"].as_str())
    }
    match (integrity(a), integrity(b)) {
        (None, None) => a["resolved"] == b["resolved"],
        (Some(left), Some(right)) => same_integrity(left, right),
        _ => false,
    }
}

fn same_integrity(left: &str, right: &str) -> bool {
    left == right
        || modpkg_ssri::Integrity::parse(left)
            .ok()
            .zip(modpkg_ssri::Integrity::parse(right).ok())
            .is_some_and(|(x, y)| x.matches(&y).is_some())
}

// Diff compares Node.integrity and Node.resolved after construction.
// Keep the raw archive reuse checks in same_source independent.
fn same_diff_source(actual: &crate::Node, ideal: &crate::Node, dir: &Path) -> bool {
    let old = actual.package_integrity().filter(|s| !s.is_empty());
    let new = ideal.package_integrity().filter(|s| !s.is_empty());
    match (old, new) {
        (None, None) => {
            if actual.identity_resolution() == ideal.identity_resolution() {
                return true;
            }
            // loadVirtual normalizes each lock resolution from the
            // project path. Only parse differing values, and leave
            // manifest _resolved fallback and archive reuse unchanged.
            let resolve = |node: &crate::Node| {
                crate::consistent_resolve::consistent_resolve(
                    node.package.get("resolved"),
                    dir,
                    None,
                    false,
                )
                .or_else(|| node.resolved_from(Path::new(".")))
            };
            resolve(actual) == resolve(ideal)
        }
        (Some(left), Some(right)) => same_integrity(right, left),
        _ => false,
    }
}

fn patch_integrity(package: &Value) -> Option<&Value> {
    let hash = &package["patched"]["integrity"];
    crate::node::truthy(hash).then_some(hash)
}

impl Arborist {
    // npm's dependencies lifecycle is driven by Diff.children. A staged
    // replacement alone is not a change (e.g. unchanged directory links).
    // CI has already removed its actual tree when npm computes that diff.
    pub(crate) fn dependencies_changed(
        &self,
        tree: &Tree,
        incremental: bool,
    ) -> Result<bool, crate::Error> {
        let selected = |owner: &Tree, node: &crate::Node| {
            !self.outside_selection(&node.location)
                && filtered::visible_child(owner, node, |parent| {
                    self.outside_selection(&parent.location)
                })
        };
        let actual = incremental
            .then(|| self.load_actual_for_diff())
            .transpose()?;
        let mut replaced = HashSet::new();
        if let Some(old) = &actual {
            use filtered::bundled_after_transfer;
            let mut projections = std::collections::HashMap::new();
            let blocked = |node: &crate::Node| self.outside_selection(&node.location);
            for (loc, node) in old.inventory.iter() {
                if !selected(old, node) {
                    continue;
                }
                let matched = tree
                    .inventory
                    .get(loc)
                    .is_some_and(|next| selected(tree, next));
                if matched && !loc.contains("/node_modules/") {
                    continue;
                }
                // Absence from the ideal lock is normal for an archive
                // child transferred by Diff. Do not fire lifecycle scripts
                // unless the transfer itself would produce an action.
                let Some((owner, parent)) =
                    filtered::transferred_parent(old, tree, node, &self.path, &blocked)?
                else {
                    if matched {
                        continue;
                    }
                    return Ok(true);
                };
                if matched && node.in_node_modules() == Some(owner.location.as_str()) {
                    replaced.insert(loc);
                }
                if !bundled_after_transfer(old, tree, owner, parent, loc, &mut projections) {
                    return Ok(true);
                }
            }
        }
        for (loc, node) in tree.inventory.iter() {
            if !selected(tree, node) {
                continue;
            }
            // The actual subtree replaces the entire ideal slot, not just
            // its top manifest. No detached descendant can trigger hooks.
            if !replaced.is_empty()
                && (replaced.contains(loc)
                    || loc
                        .match_indices("/node_modules/")
                        .any(|(i, _)| replaced.contains(&loc[..i])))
            {
                continue;
            }
            let previous = actual.as_ref().and_then(|owner| {
                owner
                    .inventory
                    .get(loc)
                    .filter(|old| selected(owner, old))
                    .map(|old| (owner, old))
            });
            let Some((actual, old)) = previous else {
                // getAction ignores absent bundled children. A package
                // already installed in the slot still needs comparison,
                // even if the new lock marks it as inBundle.
                if tree.in_dependency_bundle(node) {
                    continue;
                }
                return Ok(true);
            };
            if filtered::changed(actual, tree, old, node, &self.path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn reuse_unchanged(
        &self,
        ideal: &Tree,
        options: ReifyOptions,
        flags: &IndexMap<&str, Flags>,
        inert: &IndexSet<String>,
    ) -> bool {
        self.is_current(ideal, options, flags, inert) == Some(true)
    }

    fn is_current(
        &self,
        ideal: &Tree,
        options: ReifyOptions,
        flags: &IndexMap<&str, Flags>,
        inert: &IndexSet<String>,
    ) -> Option<bool> {
        let root = self.path.canonicalize().ok()?;
        let modules = root.join("node_modules");
        if !modules.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let hidden = modules.join(".package-lock.json");
        let metadata = hidden.symlink_metadata();
        // An existing empty tree may lack a hidden lock. Preserve unrelated files
        // only when the actual inventory is also empty and no bin links remain.
        if ideal.inventory.iter().len() == 1
            && metadata
                .as_ref()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Some(
                self.load_actual().ok()?.inventory.iter().len() == 1
                    && modules
                        .join(".bin")
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            );
        }
        let metadata = metadata.ok()?;
        if !metadata.is_file() {
            return None;
        }
        let stamp = metadata.modified().ok()?;
        let mut cached: Value = serde_json::from_slice(&fs::read(&hidden).ok()?).ok()?;
        // The hidden table excludes the project root and all inert entries.
        // Reject additions and removals before allocating the proposed table.
        let expected_nodes = ideal.inventory.iter().len().checked_sub(inert.len())?;
        let expected_rows = expected_nodes.checked_sub(1)?;
        let rows = cached["packages"].as_object()?;
        // A detached extraneous record can survive in both locks without
        // becoming a physical node. In that case require the full comparison.
        if rows.len() < expected_rows
            || (rows.len() > expected_rows && !rows.values().any(|row| row["extraneous"] == true))
        {
            return None;
        }
        let proposed = ideal.hidden_lockfile_for(flags, inert).ok()?;
        let migrate = cached["lockfileVersion"] == 2;
        if migrate {
            // npm's older workspace caches omitted a target's package name.
            // Only restore it for an otherwise matching declared workspace.
            let mut member = false;
            for (location, node) in ideal.inventory.iter() {
                if !node.is_top() || location.is_empty() || !ideal.is_workspace(node) {
                    continue;
                }
                member = true;
                let entry = cached["packages"].get_mut(location)?.as_object_mut()?;
                if !entry.contains_key("name")
                    && proposed["packages"][location]["name"] == node.package_name()
                {
                    entry.insert("name".into(), node.package_name().into());
                }
            }
            if !member {
                return None;
            }
        } else if cached["lockfileVersion"] != 3 {
            return None;
        }
        // Resolved URLs, integrity and flags must agree independently of what
        // installed package.json files claim about their provenance.
        if cached["packages"] != proposed["packages"] {
            return None;
        }
        // Include files at omitted package paths, which need to be removed.
        let mut bin_dirs = HashSet::new();
        let actual = self
            .scan_actual(&root, !inert.is_empty(), Some(&mut bin_dirs))
            .ok()?;
        // Diff.calculate treats inert nodes as absent. Do not recompute
        // flags on a pruned ideal tree: shared dev/optional paths still
        // contribute to the metadata in the hidden lock.
        if actual.inventory.iter().len() != expected_nodes {
            return None;
        }
        let mut expected = HashSet::new();
        for (loc, node) in ideal.inventory.iter() {
            if loc.is_empty() || inert.contains(loc) {
                continue;
            }
            let installed = actual.inventory.get(loc)?;
            let path = root.join(loc);
            if let Some(target) = node.target.as_deref() {
                // Only accept the direct canonical workspace link. Check the
                // target manifest separately, including its lifecycle hooks.
                let member = ideal.inventory.get(target)?;
                if target.is_empty()
                    || !ideal.is_workspace(member)
                    || !actual.is_workspace(installed)
                    || !inert.is_empty()
                    || installed.target.as_deref() != Some(target)
                    || !installed.errors.is_empty()
                    || node.name != member.package_name()
                    || loc != format!("node_modules/{}", node.name)
                    || !path.is_symlink()
                    || path.parent()?.canonicalize().ok()? != path.parent()?
                    || path.canonicalize().ok()? != root.join(target)
                {
                    return None;
                }
                continue;
            }
            if node.is_top()
                && (!ideal.is_workspace(node)
                    || !bins(&node.package).is_empty()
                    || installed.has_install_script()
                    || installed.package["scripts"]["prepare"].is_string()
                    || !bins(&installed.package).is_empty()
                    || path.join("binding.gyp").try_exists().ok()?
                    || !same_declarations(
                        &installed.package["devDependencies"],
                        &node.package["devDependencies"],
                    ))
            {
                return None;
            }
            if installed.target.is_some()
                || !installed.errors.is_empty()
                || path.canonicalize().ok()? != path
                || path
                    .join("package.json")
                    .symlink_metadata()
                    .ok()?
                    .modified()
                    .ok()?
                    > stamp
                || installed.package_name() != node.package_name()
                || installed.version != node.version
            {
                return None;
            }
            for key in [
                "dependencies",
                "optionalDependencies",
                "peerDependencies",
                "peerDependenciesMeta",
            ] {
                if !same_declarations(&installed.package[key], &node.package[key]) {
                    return None;
                }
            }
            if options.strict_allow_scripts
                && !options.ignore_scripts
                && (["preinstall", "install", "postinstall"]
                    .iter()
                    .any(|event| installed.package["scripts"][event].is_string())
                    || path.join("binding.gyp").exists())
            {
                return None;
            }
            // bin-links controls creation. npm still checks for missing
            // executables and preserves valid existing links on a no-op.
            if node.is_top() {
                continue;
            }
            let dir = bin_target(&path, false).ok()?;
            let links = bins(&installed.package);
            if links != bins(&node.package) {
                return None;
            }
            #[cfg(windows)]
            if !links.is_empty() {
                // Require all three regular shim files with their original
                // contents. Reinstall on a missing, changed or redirected bin.
                if !dir.symlink_metadata().ok()?.is_dir() {
                    return None;
                }
                for (_, relative) in &links {
                    let source = path.join(relative);
                    if !source.symlink_metadata().ok()?.is_file()
                        || source.canonicalize().ok()? != source
                    {
                        return None;
                    }
                }
                let owned = modpkg_bin_links::owned_local_paths(&path, &installed.package).ok()?;
                let required =
                    modpkg_bin_links::get_paths(&path, &installed.package, false, false).ok()?;
                if owned != required {
                    return None;
                }
                expected.extend(owned);
                continue;
            }
            for (name, source) in links {
                let dest = dir.join(name);
                let source = path.join(source);
                if !valid_link(&source, &dest) {
                    return None;
                }
                expected.insert(dest);
            }
        }
        for bin in bin_dirs {
            if let Ok(meta) = bin.symlink_metadata() {
                if !meta.is_dir() {
                    return None;
                }
                for entry in fs::read_dir(bin).ok()? {
                    if !expected.contains(&entry.ok()?.path()) {
                        return None;
                    }
                }
            }
        }
        // Unlike ci, install derives the header from the current project.
        // A root rename or version bump alone does not require extraction.
        if migrate
            || ["name", "version", "requires"]
                .into_iter()
                .any(|key| cached[key] != proposed[key])
        {
            // Replace the cache atomically only after checking every installed
            // package. Never truncate a hard-linked cache file in place.
            use std::io::Write;
            let reference = fs::read(root.join("package.json")).ok()?;
            let data = crate::Shrinkwrap::render(&proposed, &reference).ok()?;
            let builder = &mut tempfile::Builder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = metadata.permissions().mode() & 0o666;
                builder.permissions(fs::Permissions::from_mode(mode));
            }
            let mut tmp = builder.tempfile_in(&modules).ok()?;
            tmp.write_all(data.as_bytes()).ok()?;
            tmp.persist(hidden).ok()?;
        }
        Some(true)
    }
}

#[cfg(unix)]
fn valid_link(source: &Path, dest: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    source
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        && source.canonicalize().is_ok_and(|p| p == source)
        && dest.is_symlink()
        && dest.canonicalize().is_ok_and(|p| p == source)
}

// Windows checks its complete set of shims above.
#[cfg(not(unix))]
fn valid_link(_: &Path, _: &Path) -> bool {
    false
}

fn identical(left: &Path, right: &Path, mut bytes: u64) -> std::io::Result<bool> {
    use std::io::Read;
    let mut a = fs::File::open(left)?;
    let mut b = fs::File::open(right)?;
    let mut x = [0; 16384];
    let mut y = [0; 16384];
    while bytes > 0 {
        let n = bytes.min(x.len() as u64) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
        bytes -= n as u64;
    }
    Ok(true)
}

// A repository can check in a subset of a dependency's published files.
// Without npm's installation cache, preserve that layout only if the
// installed package is an exact subset of the verified, staged archive.
// Never copy installed executable content or follow a link into a package.
fn collect_omissions(
    current: &Path,
    staged: &Path,
    omitted: &mut Vec<std::path::PathBuf>,
) -> std::io::Result<bool> {
    // The second pass only has to probe names that were not just verified.
    // Cap each directory's set and use the filesystem for unmatched spellings
    // (including case-insensitive aliases), as well as oversized directories.
    let mut verified = HashSet::new();
    for item in fs::read_dir(current)? {
        let item = item?;
        let name = item.file_name();
        if name == "node_modules" {
            continue;
        }
        let path = staged.join(&name);
        let existing = item.file_type()?;
        let expected = path.symlink_metadata()?;
        if existing.is_dir() && expected.is_dir() {
            if !collect_omissions(&item.path(), &path, omitted)? {
                return Ok(false);
            }
        } else if !existing.is_file()
            || !expected.is_file()
            || item.metadata()?.len() != expected.len()
            || !identical(&item.path(), &path, expected.len())?
        {
            return Ok(false);
        }
        if verified.len() < 512 {
            verified.insert(name);
        }
    }
    for item in fs::read_dir(staged)? {
        let item = item?;
        let name = item.file_name();
        if name == "node_modules" {
            continue;
        }
        if !verified.contains(&name)
            && current
                .join(name)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            omitted.push(item.path());
        }
    }
    Ok(true)
}

// Resolve the usual CommonJS entry points lexically. Never probe an
// arbitrary path from package.json outside the staged package.
fn omits_entry(staged: &Path, omitted: &[std::path::PathBuf], entry: &str) -> bool {
    let base = staged.join(entry);
    let missing = |candidate: &Path| omitted.iter().any(|p| candidate.starts_with(p));
    if missing(&base) {
        return true;
    }
    ["js", "json", "node"].iter().any(|ext| {
        let mut file = base.as_os_str().to_owned();
        file.push(format!(".{ext}"));
        missing(Path::new(&file)) || missing(&base.join(format!("index.{ext}")))
    })
}

fn omits_export(staged: &Path, omitted: &[std::path::PathBuf], exports: &Value) -> bool {
    match exports {
        Value::String(entry) => omitted.iter().any(|p| staged.join(entry).starts_with(p)),
        Value::Array(entries) => entries.iter().any(|e| omits_export(staged, omitted, e)),
        Value::Object(entries) => entries
            .iter()
            .any(|(key, e)| key != "types" && omits_export(staged, omitted, e)),
        _ => false,
    }
}

pub(crate) fn retain_payload(
    root: &Path,
    location: &str,
    staged: &Path,
    manifest: &Value,
) -> std::io::Result<()> {
    let mut current = root.to_owned();
    for part in location.split('/') {
        current.push(part);
        if !current.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Ok(());
        }
    }
    if !current
        .join("package.json")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file())
    {
        return Ok(());
    }
    // Missing bin links mean CHANGE in npm diff.js. Regenerate executable
    // packages rather than risk preserving a missing command or its source.
    if !bins(manifest).is_empty() || manifest["directories"]["bin"].is_string() {
        return Ok(());
    }
    let mut omitted = Vec::new();
    if collect_omissions(&current, staged, &mut omitted).unwrap_or(false) {
        let main = manifest["main"].as_str().unwrap_or("index");
        if omits_entry(staged, &omitted, main)
            || omits_export(staged, &omitted, &manifest["exports"])
        {
            return Ok(());
        }
        for path in omitted {
            if path.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}

/// A version-only registry entry can already be installed even if the
/// hidden lock is absent. Preserve that payload on incremental edits, while
/// keeping nested packages under the control of their own Diff entries.
pub(crate) fn stage_version_only(
    root: &Path,
    node: &crate::Node,
    dest: &Path,
) -> std::io::Result<bool> {
    if node.version.is_none()
        || node.target.is_some()
        || node.registry_names.as_slice() != [node.package_name()]
        || node.has_install_script()
        || [
            "integrity",
            "resolved",
            "patched",
            "inBundle",
            "bundleDependencies",
            "bundledDependencies",
        ]
        .iter()
        .any(|key| node.package.get(*key).is_some())
    {
        return Ok(false);
    }
    let mut source = root.to_path_buf();
    for part in node.location.split('/') {
        source.push(part);
        if !source.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Ok(false);
        }
    }
    let manifest = source.join("package.json");
    if !manifest.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Ok(false);
    }
    let Some(pkg) = fs::read(manifest)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return Ok(false);
    };
    if pkg["name"] != node.package_name()
        || pkg["version"] != node.package["version"]
        || !same_source(&pkg, &node.package)
        || [
            "bin",
            "scripts",
            "bundleDependencies",
            "bundledDependencies",
            "_resolved",
        ]
        .iter()
        .any(|key| pkg.get(*key).is_some())
        || pkg["directories"]["bin"].is_string()
        || source.join("binding.gyp").try_exists()?
        || [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
        ]
        .iter()
        .any(|key| !same_declarations(&pkg[key], &node.package[key]))
    {
        return Ok(false);
    }

    // Check the entire candidate before writing to the empty stage. Never
    // follow a local link or copy a socket, device, pipe or nested installation.
    let mut pending = vec![std::path::PathBuf::new()];
    let mut files = Vec::new();
    let mut directories = Vec::new();
    while let Some(rel) = pending.pop() {
        for entry in fs::read_dir(source.join(&rel))? {
            let entry = entry?;
            let name = entry.file_name();
            if name.eq_ignore_ascii_case(std::ffi::OsStr::new("node_modules")) {
                if !rel.as_os_str().is_empty() {
                    return Ok(false);
                }
                continue;
            }
            let path = rel.join(name);
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(path.clone());
                directories.push(path);
            } else if kind.is_file() {
                files.push(path);
            } else {
                return Ok(false);
            }
        }
    }
    for path in &directories {
        fs::create_dir(dest.join(path))?;
    }
    for path in files {
        let mut input = fs::File::open(source.join(&path))?;
        let mut output = fs::File::create_new(dest.join(path))?;
        std::io::copy(&mut input, &mut output)?;
        output.set_permissions(ordinary_permissions(input.metadata()?))?;
    }
    for path in directories.iter().rev() {
        fs::set_permissions(
            dest.join(path),
            ordinary_permissions(source.join(path).metadata()?),
        )?;
    }
    Ok(true)
}

fn ordinary_permissions(meta: fs::Metadata) -> fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::Permissions::from_mode(meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    meta.permissions()
}

// npm/cli 7acc3775 lib/diff.js getAction and test/arborist/reify.js
// "runs dependencies script if tree changes". A name alone is not an
// action. Missing platform-specific bin paths are.
#[cfg(test)]
#[test]
fn dependency_lifecycle_uses_the_same_slot_actions_as_diff() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let slot = "node_modules/slot";
    let package = tmp.path().join(slot);
    fs::create_dir_all(&package).unwrap();
    fs::write(tmp.path().join("package.json"), r#"{"name":"root"}"#).unwrap();
    let old = json!({"name":"before","version":"1.0.0"});
    fs::write(package.join("package.json"), old.to_string()).unwrap();
    let changed = |pkg: &Value| {
        let lock = crate::Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":{"name":"root"},(slot):pkg}
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        arb.dependencies_changed(&tree, true).unwrap()
    };
    let mut next = json!({"name":"after","version":"1.0.0"});
    assert!(!changed(&next));
    assert!(changed(&json!({"name":"after","version":"2.0.0"})));
    next["bin"] = json!({"exec":"cli.js"});
    assert!(changed(&next));
    let bin = tmp.path().join("node_modules/.bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("exec"), "").unwrap();
    #[cfg(windows)]
    for name in ["exec.cmd", "exec.ps1"] {
        assert!(changed(&next));
        fs::write(bin.join(name), "").unwrap();
    }
    assert!(!changed(&next));
    next["patchRemoved"] = true.into();
    assert!(changed(&next));
}

// npm/cli 7acc3775 reify.js gates dependencies events on diff.children.
// An unchanged bundler supplies children missing from the ideal lock.
#[cfg(test)]
#[test]
fn dependency_lifecycle_ignores_unchanged_archive_children() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let dep = "node_modules/host/node_modules/dep";
    let mut packages = json!({
        "":{"name":"r","dependencies":{"host":"1"}},
        (host):{
            "name":"host","version":"1.0.0",
            "dependencies":{"child":"1"},"bundleDependencies":["child"]
        },
        (child):{"name":"child","version":"1.0.0","dependencies":{"dep":"1"}},
        (dep):{"name":"dep","version":"1.0.0"}
    });
    for (loc, pkg) in packages.as_object().unwrap() {
        let path = tmp.path().join(loc);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    for loc in [child, dep] {
        packages.as_object_mut().unwrap().shift_remove(loc);
    }
    for present in [false, true] {
        if present {
            packages[child] = json!({"name":"child","version":"1.0.0"});
            packages[dep] = json!({"name":"dep","version":"1.0.0"});
        }
        for bundle in ["child", "other"] {
            packages[host]["bundleDependencies"] = json!([bundle]);
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = crate::Shrinkwrap::from_json(data).unwrap();
            let ideal = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let changed = arb.dependencies_changed(&ideal, true).unwrap();
            assert_eq!(changed, bundle != "child", "{present} {bundle}");
            assert!(arb.dependencies_changed(&ideal, false).unwrap());
        }
    }
}

// npm 11.21.3 Diff.getAction checks inDepBundle only for additions.
// A changed pre-existing child remains a lifecycle-triggering action.
#[cfg(test)]
#[test]
fn dependency_lifecycle_checks_existing_slots_in_new_bundles() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let mut packages = json!({
        "":{"name":"r","dependencies":{"host":"1"}},
        (host):{"name":"host","version":"1.0.0","dependencies":{"child":"1"}}
    });
    for (loc, pkg) in packages.as_object().unwrap() {
        let path = tmp.path().join(loc);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    packages[host]["bundleDependencies"] = json!(["child"]);
    let dir = tmp.path().join(child);
    for version in [None, Some("1.0.0"), Some("2.0.0")] {
        if let Some(v) = version {
            fs::create_dir_all(&dir).unwrap();
            let pkg = json!({"name":"child","version":v});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        for marked in [true, false] {
            packages[child] = json!({"name":"child","version":"1.0.0","inBundle":marked});
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = crate::Shrinkwrap::from_json(data).unwrap();
            let ideal = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let changed = arb.dependencies_changed(&ideal, true).unwrap();
            assert_eq!(changed, version == Some("2.0.0"));
        }
    }
}

// npm/cli 7acc3775 lib/diff.js allChildren flattens one fsChildren
// level. A deeper physical top cannot trigger the dependencies script.
#[cfg(test)]
#[test]
fn dependency_lifecycle_only_sees_direct_physical_children() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    for nested in [false, true] {
        let mut packages = json!({
            "":{"name":"root"},
            "outer/inner":{"name":"inner","dependencies":{"leaf":"1"}},
            "outer/inner/node_modules/leaf":{"version":"1.0.0"}
        });
        if nested {
            packages["outer"] = json!({"name":"outer"});
        }
        let lock = crate::Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":packages
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        assert_eq!(arb.dependencies_changed(&tree, false).unwrap(), !nested);
    }
}

#[cfg(test)]
mod version_only {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_retain_unpinned_plain_registry_payloads() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("node_modules/a");
        fs::create_dir_all(source.join("node_modules/b")).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        fs::write(source.join("lib/index.js"), "original").unwrap();
        let pkg = json!({"name":"a", "version":"1.0.0"});
        let mut node = crate::Node::new("node_modules/a", pkg.clone()).unwrap();
        node.registry_names.push("a".into());
        let dest = tempfile::tempdir().unwrap();
        let stage =
            |node: &crate::Node| stage_version_only(root.path(), node, dest.path()).unwrap();
        for bad in [
            json!({"version":"2.0.0"}),
            json!({"name":"alias"}),
            json!({"bin":"cli.js"}),
            json!({"scripts":{"postinstall":"exit 1"}}),
            json!({"dependencies":{"b":"1"}}),
        ] {
            let mut actual = pkg.clone();
            actual
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            fs::write(source.join("package.json"), actual.to_string()).unwrap();
            assert!(!stage(&node));
        }
        fs::write(source.join("package.json"), pkg.to_string()).unwrap();
        for key in ["integrity", "resolved", "patched", "inBundle"] {
            node.package[key] = json!("pin");
            assert!(!stage(&node));
            node.package.as_object_mut().unwrap().remove(key);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("package.json", source.join("link")).unwrap();
            assert!(!stage(&node));
            fs::remove_file(source.join("link")).unwrap();
        }
        assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
        assert!(stage(&node));
        assert!(!dest.path().join("node_modules").exists());
        fs::write(dest.path().join("lib/index.js"), "changed").unwrap();
        assert_eq!(
            fs::read_to_string(source.join("lib/index.js")).unwrap(),
            "original"
        );
    }
}
