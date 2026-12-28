//! Track node_modules owned by workspaces and nested dependencies under
//! explicitly linked project folders. Only workspaces participate in ci cleanup.
#[cfg(test)]
mod rollback;
use crate::{EdgeType, Error, Node, RollbackDetails, RollbackFailure};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) fn workspace_paths(root: &Node) -> BTreeSet<String> {
    root.edges_out
        .values()
        .filter(|edge| edge.kind == EdgeType::Workspace)
        .filter_map(|edge| edge.raw_spec.strip_prefix("file:").map(str::to_string))
        // Root node_modules participates in the transaction separately.
        .filter(|location| !location.is_empty())
        .collect()
}

/// Include only validated project directories directly requested by the root.
/// A lockfile link, retained link or transitive request alone grants no access.
pub(super) fn module_paths(root: &Node, locals: &crate::Inventory) -> BTreeSet<String> {
    let mut paths = workspace_paths(root);
    for edge in root.edges_out.values() {
        if let Some(target) = super::local::directory_request("", &edge.spec) {
            if locals
                .get(&format!("node_modules/{}", edge.name))
                .and_then(|link| link.target.as_ref())
                == Some(&target)
                && locals
                    .get(&target)
                    .is_some_and(|node| node.target.is_none())
            {
                paths.insert(target);
            }
        }
    }
    paths
}

/// Do not inspect a linked directory's node_modules unless this installation
/// actually needs to write a package there.
pub(super) fn active_paths<'a>(
    root: &Node,
    locals: &crate::Inventory,
    declared: &BTreeSet<String>,
    locations: impl Iterator<Item = &'a str>,
) -> BTreeSet<String> {
    let mut paths = module_paths(root, locals);
    if paths.len() != declared.len() {
        let nested: std::collections::HashSet<_> = locations
            .filter_map(|loc| loc.split_once("/node_modules/").map(|(base, _)| base))
            .collect();
        paths.retain(|path| declared.contains(path) || nested.contains(path.as_str()));
    }
    paths
}

/// An existing file: target is not an npm workspace. Keep unrelated children
/// of its module directory, including siblings in an affected package scope.
pub(super) fn preserve_linked(root: &Path, stage: &Path, location: &str) -> Result<(), Error> {
    let modules = root.join(location).join("node_modules");
    if !directory(&modules)? {
        return Ok(());
    }
    let dest = stage.join(location).join("node_modules");
    if !directory(&dest)? {
        return Ok(());
    }
    let base = modules.canonicalize().map_err(io_error)?;
    let mut dirs = vec![(modules, dest, true)];
    while let Some((from, to, top)) = dirs.pop() {
        for entry in fs::read_dir(from).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name();
            let path = to.join(&name);
            match path.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    copy_unselected(&entry.path(), &path, &base)?
                }
                Err(e) => return Err(io_error(e)),
                Ok(_) if top && (name.to_string_lossy().starts_with('@') || name == ".bin") => {
                    if directory(&entry.path())? && directory(&path)? {
                        dirs.push((entry.path(), path, false));
                    }
                }
                Ok(_) => {}
            }
        }
    }
    Ok(())
}

/// Preserve unmanaged npm link entries during an incremental linked install.
/// Decide ownership from the link text, including for dangling links. Never
/// inspect the target or adopt an external package into the install graph.
pub(super) fn preserve_external_links(
    root: &Path,
    stage: &Path,
    declared: &BTreeSet<String>,
) -> Result<(), Error> {
    check(root, declared)?;
    let root = root.canonicalize().map_err(io_error)?;
    for location in std::iter::once("").chain(declared.iter().map(String::as_str)) {
        let modules = root.join(location).join("node_modules");
        if !directory(&modules)? {
            continue;
        }
        let dest = stage.join(location).join("node_modules");
        directory(&dest)?;
        let mut pending = vec![(modules, dest, true)];
        while let Some((from, to, top)) = pending.pop() {
            for entry in fs::read_dir(&from).map_err(io_error)? {
                let entry = entry.map_err(io_error)?;
                let name = entry.file_name();
                if name.as_encoded_bytes().starts_with(b".") {
                    continue;
                }
                let kind = entry.file_type().map_err(io_error)?;
                let path = to.join(&name);
                if top && name.as_encoded_bytes().starts_with(b"@") {
                    if kind.is_dir() {
                        directory(&path)?;
                        pending.push((entry.path(), path, false));
                    }
                    continue;
                }
                if !kind.is_symlink() && !kind.is_dir() {
                    continue;
                }
                match path.symlink_metadata() {
                    Ok(_) => continue,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io_error(e)),
                }
                if kind.is_dir() {
                    // Switching strategies removes stale packages, never
                    // unrelated directories containing user data.
                    let source = entry.path();
                    match source.join("package.json").symlink_metadata() {
                        Ok(_) => (),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            fs::create_dir_all(&to).map_err(io_error)?;
                            copy_unselected(&source, &path, &source)?;
                        }
                        Err(e) => return Err(io_error(e)),
                    }
                    continue;
                }
                let target = fs::read_link(entry.path()).map_err(io_error)?;
                let mut resolved = PathBuf::new();
                for part in from.join(&target).components() {
                    if part == std::path::Component::ParentDir {
                        resolved.pop();
                    } else {
                        resolved.push(part);
                    }
                }
                if resolved.starts_with(&root) {
                    continue;
                }
                fs::create_dir_all(&to).map_err(io_error)?;
                #[cfg(unix)]
                std::os::unix::fs::symlink(target, path).map_err(io_error)?;
                #[cfg(windows)]
                {
                    use std::os::windows::fs::{symlink_dir, FileTypeExt};
                    if kind.is_symlink_dir() {
                        symlink_dir(target, path).map_err(io_error)?;
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn split<'a>(
    location: &'a str,
    workspaces: &BTreeSet<String>,
) -> Option<(&'a str, &'a str)> {
    let (base, _) = location.split_once("/node_modules/")?;
    workspaces
        .contains(base)
        .then_some((base, &location[base.len() + 1..]))
}

fn io_error(error: io::Error) -> Error {
    Error::new("EIO", error.to_string())
}
fn invalid(path: &Path) -> Error {
    Error::new("EINVALIDLOCATION", path.display().to_string())
}

pub(super) fn directory(path: &Path) -> Result<bool, Error> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(invalid(path)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

// The target directory must itself be a real directory, not a link or an alias.
pub(super) fn check(root: &Path, workspaces: &BTreeSet<String>) -> Result<(), Error> {
    if workspaces.is_empty() {
        return Ok(());
    }
    let base = root.canonicalize().map_err(io_error)?;
    for location in workspaces {
        if location.is_empty()
            || location.split('/').any(|p| {
                p.starts_with('.')
                    || p.is_empty()
                    || p.eq_ignore_ascii_case("node_modules")
                    || p.contains(['\\', ':'])
            })
        {
            return Err(invalid(Path::new(location)));
        }
        let target = base.join(location);
        if target.canonicalize().map_err(io_error)? != target {
            return Err(invalid(&target));
        }
        directory(&target.join("node_modules"))?;
    }
    Ok(())
}

fn vacant(path: &Path) -> Result<(), Error> {
    match path.symlink_metadata() {
        Ok(_) => Err(Error::new("EEXIST", path.display().to_string())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_error(err)),
    }
}

fn recovery_error(err: io::Error) -> Error {
    if err.kind() == io::ErrorKind::PermissionDenied {
        Error::new("EACCES", err.to_string())
    } else {
        io_error(err)
    }
}

struct RestoreFailure {
    failure: RollbackFailure,
    move_error: bool,
}

struct Swap {
    source: PathBuf,
    current: PathBuf,
    backup: PathBuf,
    moved_old: bool,
    moved_new: bool,
}

impl Swap {
    fn prepare(stage: &Path, base: &Path, location: &str) -> Result<Self, Error> {
        let dir = base.join(location);
        let backup = dir.join(format!(".modpkg-backup-{}", std::process::id()));
        vacant(&backup)?;
        Ok(Self {
            source: stage.join(location).join("node_modules"),
            current: dir.join("node_modules"),
            backup,
            moved_old: false,
            moved_new: false,
        })
    }
    fn validate(&self) -> Result<(), Error> {
        let parent = self.current.parent().unwrap();
        if parent.canonicalize().map_err(io_error)? != parent {
            return Err(invalid(parent));
        }
        Ok(())
    }
    fn validate_stage_parent(&self) -> Result<(), Error> {
        let parent = self.source.parent().unwrap();
        if parent.canonicalize().map_err(io_error)? != parent {
            return Err(invalid(parent));
        }
        Ok(())
    }

    fn retire_previous(&mut self, ops: &mut impl Publication) -> Result<(), Error> {
        if directory(&self.current)? {
            vacant(&self.backup)?;
            if let Err(error) = ops.rename(&self.current, &self.backup) {
                if !matches!(
                    error.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                ) {
                    return Err(io_error(error));
                }
                // npm's renamePath clears the collision and retries once.
                // We never own an occupied destination until rename succeeds.
                self.validate()?;
                if !directory(&self.current)? {
                    return Err(io_error(error));
                }
                ops.clear_retired(&self.backup)?;
                ops.rename(&self.current, &self.backup).map_err(io_error)?;
            }
            self.moved_old = true;
        }
        Ok(())
    }

    fn apply(
        &mut self,
        ops: &mut impl Publication,
        retirement: &mut crate::timing::Batch,
    ) -> Result<(), Error> {
        self.validate()?;
        let install = directory(&self.source)?;
        if install {
            self.validate_stage_parent()?;
        }
        retirement.measure(|| self.retire_previous(ops))?;
        if install {
            vacant(&self.current)?;
            ops.rename(&self.source, &self.current).map_err(io_error)?;
            self.moved_new = true;
        }
        Ok(())
    }
    fn validate_backup(&self) -> Result<(), Error> {
        self.validate()?;
        if !directory(&self.backup)? {
            return Err(Error::new("ENOENT", self.backup.display().to_string()));
        }
        Ok(())
    }

    fn retire_current(&self, ops: &mut impl Publication) -> Result<(), Error> {
        self.validate()?;
        if directory(&self.current)? {
            // Hooks can replace the staging parent or repopulate the old
            // staging location. Never move files into a changed destination.
            self.validate_stage_parent()?;
            vacant(&self.source)?;
            ops.rename(&self.current, &self.source)
                .map_err(recovery_error)?;
        }
        Ok(())
    }

    fn rollback(&self, ops: &mut impl Publication) -> Result<(), Box<RestoreFailure>> {
        let restore = |error: Error| RestoreFailure {
            failure: RollbackFailure {
                path: self.current.clone(),
                backup: Some(self.backup.clone()),
                cause: error,
            },
            move_error: false,
        };
        // Keep the installed tree accessible if its predecessor vanished
        // or was replaced by a link during a lifecycle hook.
        if self.moved_old {
            self.validate_backup().map_err(restore)?;
        }
        if self.moved_new {
            self.retire_current(ops).map_err(|error| RestoreFailure {
                failure: RollbackFailure {
                    path: self.current.clone(),
                    backup: None,
                    cause: error,
                },
                move_error: false,
            })?;
        }
        if self.moved_old {
            vacant(&self.current).map_err(restore)?;
            ops.rename(&self.backup, &self.current).map_err(|e| {
                let error = recovery_error(e);
                RestoreFailure {
                    move_error: true,
                    ..restore(error)
                }
            })?;
        }
        Ok(())
    }
}

/// Keep every previous directory until the last new one is in place and the
/// rebuild succeeds. A failed rollback deliberately leaves backups on disk.
pub(super) fn publish(
    root: &Path,
    stage: &Path,
    workspaces: &BTreeSet<String>,
    finish: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    publish_with(root, stage, workspaces, finish, &mut Filesystem)
}

// A process may populate a previously vacant path after validation. Use
// atomic exclusion for both forward moves and rollback where supported.
// Fail closed if the backing filesystem rejects the no-replace flag.
#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "redox",
    target_vendor = "apple"
))]
fn rename_directory(source: &Path, target: &Path) -> io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    renameat_with(CWD, source, CWD, target, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(windows)]
fn rename_directory(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        units.push(0);
        Ok(units)
    }

    let from = wide(source)?;
    let to = wide(target)?;
    // SAFETY: Both buffers are NUL-terminated and live through this call.
    // Zero flags forbid replacement and cross-volume copy/delete.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_os = "redox",
    target_vendor = "apple"
)))]
fn rename_directory(source: &Path, target: &Path) -> io::Result<()> {
    fs::rename(source, target)
}

pub(super) trait Publication {
    fn mkdir(&mut self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    fn rename(&mut self, source: &Path, target: &Path) -> io::Result<()> {
        rename_directory(source, target)
    }

    // The equivalent of rm(force) when the collision was transient.
    // Preserve all existing entries, even empty directories and links.
    fn clear_retired(&mut self, path: &Path) -> Result<(), Error> {
        vacant(path)
    }

    fn remove(&mut self, path: &Path) -> io::Result<()> {
        fs::remove_dir_all(path)
    }

    fn warn(&mut self, path: &Path, err: io::Error) {
        eprintln!(
            "mod warn cleanup Failed to remove some directories: {}: {err}",
            path.display()
        );
    }
}

pub(super) struct Filesystem;
impl Publication for Filesystem {}

// Create and own the staging root before preparing the sparse package
// directories. A failed mkdir must never retire any installed package.
// Cleanup failure is a warning and cannot replace the original error.
pub(super) struct Stage<P: Publication>(pub(super) PathBuf, P);

impl<P: Publication> Drop for Stage<P> {
    fn drop(&mut self) {
        if let Err(error) = self.1.remove(&self.0) {
            if error.kind() != io::ErrorKind::NotFound {
                self.1.warn(&self.0, error);
            }
        }
    }
}

pub(super) fn sparse_tree<P: Publication>(
    root: &Path,
    mut ops: P,
    checkpoint: impl FnOnce() -> Result<(), Error>,
) -> Result<Stage<P>, Error> {
    let path = root.join(format!(".modpkg-stage-{}", std::process::id()));
    ops.mkdir(&path).map_err(io_error)?;
    let mut stage = Stage(path, ops);
    checkpoint()?;
    let modules = stage.0.join("node_modules");
    stage.1.mkdir(&modules).map_err(io_error)?;
    Ok(stage)
}

fn publish_with(
    root: &Path,
    stage: &Path,
    workspaces: &BTreeSet<String>,
    finish: impl FnOnce() -> Result<(), Error>,
    ops: &mut impl Publication,
) -> Result<(), Error> {
    let base = root.canonicalize().map_err(io_error)?;
    check(&base, workspaces)?;
    if !directory(stage)? {
        return Err(invalid(stage));
    }
    let stage = stage.canonicalize().map_err(io_error)?;
    if stage == base || !stage.starts_with(&base) {
        return Err(invalid(&stage));
    }
    let mut swaps = workspaces
        .iter()
        .map(|location| Swap::prepare(&stage, &base, location))
        .collect::<Result<Vec<_>, _>>()?;
    swaps.push(Swap::prepare(&stage, &base, "")?);
    // Each old tree is retired just before publishing its replacement.
    // Exclude the interleaved installs and build hook from this duration.
    let mut retirement = crate::timing::Batch::new("reify:retireShallow");
    let applied = swaps
        .iter_mut()
        .try_for_each(|item| item.apply(ops, &mut retirement));
    let building = applied.is_ok();
    if let Err(cause) = applied.and_then(|()| finish()) {
        let mut failures = Vec::new();
        for item in swaps.iter().rev().filter(|s| s.moved_old || s.moved_new) {
            if let Err(e) = item.rollback(ops) {
                failures.push(*e);
            }
        }
        if !failures.is_empty() {
            // npm reports the underlying move error for ordinary build
            // failures. Always attempt every restore first. Strict rejections
            // and path validation failures retain the full recovery report.
            let ordinary = building && cause.code != "ESTRICTALLOWSCRIPTS";
            if ordinary && failures.iter().all(|f| f.move_error) {
                return Err(failures.remove(0).failure.cause);
            }
            let errors: Vec<_> = failures.into_iter().map(|f| f.failure).collect();
            let messages: Vec<_> = errors.iter().map(ToString::to_string).collect();
            let mut report = Error::new(
                "EREIFYROLLBACK",
                format!(
                    concat!(
                        "Failed to restore the previous installation:\n  {}\n",
                        "Fix these errors, then run the install again to repair node_modules.\n",
                        "Cause ({}): {}"
                    ),
                    messages.join("\n  "),
                    cause.code,
                    cause.message
                ),
            );
            report.rollback = Some(Box::new(RollbackDetails { cause, errors }));
            return Err(report);
        }
        return Err(cause);
    }
    // Notify the observer only after the transaction has succeeded. On
    // error the retirement timer drops after rollback and no trash runs.
    drop(retirement);
    let _trash = crate::timing::start("reify:trash");
    for item in swaps.iter().filter(|s| s.moved_old) {
        item.validate_backup()?;
        // Once the build has committed, a cleanup failure must not make
        // the caller discard its new lockfile. Keep path validation fatal.
        if let Err(error) = ops.remove(&item.backup) {
            ops.warn(&item.backup, error);
        }
    }
    Ok(())
}

/// npm ci empties the existing directories before root preinstall. Check
/// every directory before removing anything, and never traverse symlinks.
pub(super) fn clean(root: &Path, workspaces: &BTreeSet<String>) -> Result<(), Error> {
    check(root, workspaces)?;
    let mut directories = Vec::new();
    for path in
        std::iter::once(root.to_owned()).chain(workspaces.iter().map(|name| root.join(name)))
    {
        let modules = path.join("node_modules");
        if directory(&modules)? {
            directories.push(modules);
        }
    }
    for modules in directories {
        for entry in fs::read_dir(&modules).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let kind = entry.file_type().map_err(io_error)?;
            if kind.is_dir() {
                fs::remove_dir_all(entry.path()).map_err(io_error)?;
            } else {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::FileTypeExt;
                    if kind.is_symlink_dir() {
                        fs::remove_dir(entry.path()).map_err(io_error)?;
                        continue;
                    }
                }
                fs::remove_file(entry.path()).map_err(io_error)?;
            }
        }
    }
    Ok(())
}

/// npm ci removes the contents of existing workspace module directories,
/// leaving the directories themselves intact even when nothing is installed.
pub(super) fn retain_workspace_dirs(
    root: &Path,
    stage: &Path,
    workspaces: &BTreeSet<String>,
) -> Result<(), Error> {
    check(root, workspaces)?;
    for location in workspaces {
        let modules = root.join(location).join("node_modules");
        if !directory(&modules)? {
            continue;
        }
        let destination = stage.join(location).join("node_modules");
        if !directory(&destination)? {
            fs::create_dir_all(&destination).map_err(io_error)?;
        }
        let permissions = cache_permissions(modules.symlink_metadata().map_err(io_error)?);
        fs::set_permissions(destination, permissions).map_err(io_error)?;
    }
    Ok(())
}

fn cache_permissions(metadata: fs::Metadata) -> fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::Permissions::from_mode(metadata.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    metadata.permissions()
}

/// npm installs in place. Carry unmanaged dotfiles and cache directories
/// through incremental swaps, but never reuse a bin shim or hidden lock.
/// After ci cleanup only fresh regular files from preinstall are eligible.
pub(super) fn preserve_unmanaged(
    root: &Path,
    stage: &Path,
    workspaces: &BTreeSet<String>,
    incremental: bool,
) -> Result<(), Error> {
    check(root, workspaces)?;
    for location in std::iter::once("").chain(workspaces.iter().map(String::as_str)) {
        let modules = root.join(location).join("node_modules");
        if !directory(&modules)? {
            continue;
        }
        let destination = stage.join(location).join("node_modules");
        // npm leaves the directory after unlinking the final executable.
        // Rebuild every shim from the new tree, even when the directory stays.
        if incremental
            && modules
                .join(".bin")
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir())
        {
            fs::create_dir_all(destination.join(".bin")).map_err(io_error)?;
        }
        let mut pending = vec![(modules, destination, None)];
        while let Some((from, to, permissions)) = pending.pop() {
            let top = permissions.is_none();
            for entry in fs::read_dir(from).map_err(io_error)? {
                let entry = entry.map_err(io_error)?;
                let name = entry.file_name();
                if top
                    && (name.eq_ignore_ascii_case(std::ffi::OsStr::new(".package-lock.json"))
                        || name.eq_ignore_ascii_case(std::ffi::OsStr::new(".bin"))
                        || name.eq_ignore_ascii_case(std::ffi::OsStr::new(".store"))
                        || incremental && !name.as_encoded_bytes().starts_with(b"."))
                {
                    continue;
                }
                let kind = entry.file_type().map_err(io_error)?;
                if !(kind.is_file() || incremental && kind.is_dir()) {
                    continue;
                }
                let path = to.join(name);
                if path.symlink_metadata().is_ok() {
                    continue;
                }
                if top {
                    fs::create_dir_all(&to).map_err(io_error)?;
                }
                if kind.is_dir() {
                    #[cfg(unix)]
                    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700)
                        .create(&path)
                        .map_err(io_error)?;
                    #[cfg(not(unix))]
                    fs::create_dir(&path).map_err(io_error)?;
                    let permissions = cache_permissions(entry.metadata().map_err(io_error)?);
                    pending.push((entry.path(), path, Some(permissions)));
                } else {
                    let mut source = fs::File::open(entry.path()).map_err(io_error)?;
                    let mut options = fs::OpenOptions::new();
                    options.write(true).create_new(true);
                    #[cfg(unix)]
                    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                    let mut target = options.open(path).map_err(io_error)?;
                    io::copy(&mut source, &mut target).map_err(io_error)?;
                    target
                        .set_permissions(cache_permissions(source.metadata().map_err(io_error)?))
                        .map_err(io_error)?;
                }
            }
            if let Some(permissions) = permissions {
                fs::set_permissions(to, permissions).map_err(io_error)?;
            }
        }
    }
    Ok(())
}

/// npm install -w leaves packages outside the selected dependency closure
/// as installed. Use the actual inventory, never the unselected lock entries.
/// The workspace's own node_modules remains outside the swap entirely.
pub(super) fn preserve_unselected(
    arb: &crate::Arborist,
    stage: &Path,
    hidden: &mut serde_json::Value,
) -> Result<(), Error> {
    let modules = arb.path.join("node_modules");
    if !directory(&modules)? {
        return Ok(());
    }
    let actual = arb.load_actual()?;
    let flags = actual.calc_dep_flags(Default::default());
    let declared = actual.root().map(workspace_paths).unwrap_or_default();
    let workspace_links_only = arb.linked
        && arb
            .frozen_locations
            .as_ref()
            .is_some_and(|selected| selected.contains(""));
    let mut kept = BTreeSet::new();
    for (loc, node) in actual.inventory.iter() {
        if loc.strip_prefix("node_modules/") != Some(node.name.as_str()) {
            continue;
        }
        if workspace_links_only {
            // include-workspace-root adds non-workspace edges to the diff.
            // Retain only an existing, declared workspace link whose target
            // is both unselected and unchanged in the isolated ideal layout.
            if !node.target.as_deref().is_some_and(|target| {
                declared.contains(target)
                    && arb.outside_selection(target)
                    && hidden["packages"][loc]["resolved"].as_str() == Some(target)
            }) {
                continue;
            }
        } else if !arb.outside_selection(loc) {
            // A selected workspace may use the same store package via a
            // different link. Its out-of-scope root link survives only if
            // it already points at the current ideal store destination.
            let shared = arb.linked
                && node.target.as_deref().is_some_and(|target| {
                    target.starts_with("node_modules/.store/")
                        && hidden["packages"][loc]["resolved"].as_str() == Some(target)
                });
            if !shared {
                continue;
            }
        }
        super::reify::validate_parents(loc, |_| true)?;
        let source = arb.path.join(loc);
        if !directory(source.parent().unwrap())? {
            return Err(invalid(&source));
        }
        if let Some(target) = &node.target {
            if !source.is_symlink() || target.is_empty() {
                return Err(invalid(&source));
            }
            if target.starts_with("node_modules/.store/") {
                if stage.join(loc).symlink_metadata().is_ok() {
                    continue;
                }
                if !matches!(actual.inventory.get(target),Some(package) if package.is_in_store() && package.target.is_none())
                {
                    return Err(invalid(&source));
                }
                // Restore a store link relative to its final parent, including
                // the scope directory for scoped package names.
                super::reify::linked::link(stage, loc, target)?;
            } else {
                arb.local_package(target)?;
                super::local::link_directory(loc, target, stage, false)?;
            }
            // A renamed, unselected workspace may still be installed at
            // its former path. Preserve a separate alias to its new path
            // without publishing the not-yet-installed workspace record.
            if !declared.contains(target)
                || !flags.get(target.as_str()).is_some_and(|f| f.extraneous)
            {
                kept.insert(target.clone());
            }
        } else {
            if !directory(&source)? {
                continue;
            }
            let dest = stage.join(loc);
            fs::create_dir_all(dest.parent().unwrap()).map_err(io_error)?;
            copy_unselected(&source, &dest, &source.canonicalize().map_err(io_error)?)?;
        }
        kept.insert(loc.to_owned());
        let bins = modules.join(".bin");
        if directory(&bins)? {
            for (name, _) in modpkg_bin_links::bins(&node.package) {
                let names = if cfg!(windows) {
                    vec![format!("{name}.cmd"), format!("{name}.ps1"), name]
                } else {
                    vec![name]
                };
                for name in names {
                    let from = bins.join(&name);
                    let to = stage.join("node_modules/.bin").join(&name);
                    if from.symlink_metadata().is_err() || to.symlink_metadata().is_ok() {
                        continue;
                    }
                    fs::create_dir_all(to.parent().unwrap()).map_err(io_error)?;
                    copy_unselected(&from, &to, &source.canonicalize().map_err(io_error)?)?;
                }
            }
        }
    }
    if workspace_links_only {
        // The isolated metadata was already generated for every workspace.
        return Ok(());
    }
    for (loc, node) in actual.inventory.iter() {
        // Unselected workspace links retain both the member and its
        // private node_modules subtree, even after global ideal dedupe.
        let top = loc
            .split_once("/node_modules/")
            .filter(|(base, _)| base.starts_with("node_modules/") || declared.contains(*base))
            .map_or(loc, |(base, _)| base);
        if !kept.contains(top) || !node.errors.is_empty() || hidden["packages"].get(loc).is_some() {
            continue;
        }
        hidden["packages"][loc] = crate::Shrinkwrap::meta_from_node(node, flags[loc])?;
    }
    if let Some(packages) = hidden["packages"].as_object_mut() {
        packages.sort_keys();
    }
    Ok(())
}

pub(super) fn copy_unselected(source: &Path, dest: &Path, base: &Path) -> Result<(), Error> {
    let meta = source.symlink_metadata().map_err(io_error)?;
    if meta.is_symlink() {
        let target = fs::read_link(source).map_err(io_error)?;
        if target.is_absolute() || !source.canonicalize().map_err(io_error)?.starts_with(base) {
            return Err(invalid(source));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, dest).map_err(io_error)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::{symlink_dir, symlink_file, FileTypeExt};
            if meta.file_type().is_symlink_dir() {
                symlink_dir(target, dest)
            } else {
                symlink_file(target, dest)
            }
            .map_err(io_error)?;
        }
        return Ok(());
    }
    if meta.is_dir() {
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700)
            .create(dest)
            .map_err(io_error)?;
        #[cfg(not(unix))]
        fs::create_dir(dest).map_err(io_error)?;
        for entry in fs::read_dir(source).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            copy_unselected(&entry.path(), &dest.join(entry.file_name()), base)?;
        }
    } else if meta.is_file() {
        let mut input = fs::File::open(source).map_err(io_error)?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut output = options.open(dest).map_err(io_error)?;
        io::copy(&mut input, &mut output).map_err(io_error)?;
    } else {
        return Err(invalid(source));
    }
    fs::set_permissions(dest, cache_permissions(meta)).map_err(io_error)
}
