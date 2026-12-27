//! Track the separate node_modules directories owned by declared workspaces.
//! Nothing under an arbitrary file: dependency participates in this transaction.
use crate::{EdgeType, Error, Node};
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

fn directory(path: &Path) -> Result<bool, Error> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(invalid(path)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

// The target directory must itself be a workspace, not a link or an alias.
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
        if backup.symlink_metadata().is_ok() {
            return Err(Error::new("EEXIST", backup.display().to_string()));
        }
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
    fn apply(&mut self) -> Result<(), Error> {
        self.validate()?;
        if directory(&self.current)? {
            fs::rename(&self.current, &self.backup).map_err(io_error)?;
            self.moved_old = true;
        }
        if directory(&self.source)? {
            fs::rename(&self.source, &self.current).map_err(io_error)?;
            self.moved_new = true;
        }
        Ok(())
    }
    fn rollback(&self) -> Result<(), Error> {
        self.validate()?;
        if self.moved_new && directory(&self.current)? {
            fs::rename(&self.current, &self.source).map_err(io_error)?;
        }
        if self.moved_old {
            fs::rename(&self.backup, &self.current).map_err(io_error)?;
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
    let base = root.canonicalize().map_err(io_error)?;
    check(&base, workspaces)?;
    let mut swaps = workspaces
        .iter()
        .map(|location| Swap::prepare(stage, &base, location))
        .collect::<Result<Vec<_>, _>>()?;
    swaps.push(Swap::prepare(stage, &base, "")?);
    if let Err(cause) = swaps
        .iter_mut()
        .try_for_each(Swap::apply)
        .and_then(|()| finish())
    {
        let mut failures = Vec::new();
        for item in swaps.iter().rev().filter(|s| s.moved_old || s.moved_new) {
            if let Err(e) = item.rollback() {
                failures.push(format!("{}: {e}", item.backup.display()));
            }
        }
        if !failures.is_empty() {
            return Err(Error::new(
                "EREIFYROLLBACK",
                format!("{cause}; unable to restore {}", failures.join(", ")),
            ));
        }
        return Err(cause);
    }
    for item in swaps.iter().filter(|s| s.moved_old) {
        item.validate()?;
        fs::remove_dir_all(&item.backup).map_err(io_error)?;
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
