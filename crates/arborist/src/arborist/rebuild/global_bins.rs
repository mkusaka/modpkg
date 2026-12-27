//! Global-top bin preflight from Arborist lib/arborist/rebuild.js.
use super::{io_error, Task};
use crate::{Error, Tree};
use modpkg_bin_links::{bin_target, owned_paths, LinkRequest, Platform};
use std::{
    io,
    path::{Path, PathBuf},
};

pub(super) struct GlobalBins {
    prefix: PathBuf,
    force: bool,
}

impl GlobalBins {
    pub(super) fn new(prefix: &Path, root: &Path, force: bool) -> Result<Self, Error> {
        // The command prefix owns bin/, even when lib is a link to a
        // different directory. Windows places shims inside the root itself.
        let prefix = if !cfg!(windows) && prefix.is_symlink() {
            std::path::absolute(prefix).map_err(io_error)?
        } else {
            root.to_owned()
        };
        Ok(Self { prefix, force })
    }

    pub(super) fn top(&self, tree: &Tree, task: &Task) -> Option<PathBuf> {
        let node = tree.inventory.get(&task.location)?;
        (node.in_node_modules() == Some("")).then(|| self.prefix.join(&task.location))
    }

    /// Check every selected top package before *any* preinstall hook.
    /// Check again at dispatch since a hook could have changed the paths.
    pub(super) fn check(&self, path: &Path, task: &Task) -> Result<bool, Error> {
        if task.manifest["bin"].is_null() {
            return Ok(false);
        }
        let parent = path
            .parent()
            .ok_or_else(|| Error::new("EINVALIDLOCATION", &task.location))?;
        if parent.canonicalize().map_err(io_error)?.as_path() != task.path.parent().unwrap()
            || path.is_symlink() != task.link
            || bin_target(path, true).map_err(io_error)?.is_symlink()
        {
            return Err(Error::new("EINVALIDLOCATION", &task.location));
        }
        if self.force {
            return Ok(true);
        }
        let request = LinkRequest::new(path, &task.manifest, true, true, false).unwrap();
        let owned = owned_paths(path, &task.manifest).map_err(io_error)?;
        for plan in request.link_bins(Platform::native()).map_err(io_error)? {
            for file in plan.files {
                if owned.contains(&file) {
                    continue;
                }
                match file.symlink_metadata() {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(io_error(e)),
                    Ok(meta) => {
                        if cfg!(unix)
                            && meta.is_symlink()
                            && file.canonicalize().is_ok_and(|target| {
                                path.canonicalize()
                                    .is_ok_and(|root| target.starts_with(root))
                            })
                        {
                            continue;
                        }
                        return Err(Error::new(
                            "EEXIST",
                            format!("EEXIST: file already exists, {}", file.display()),
                        ));
                    }
                }
            }
        }
        Ok(false)
    }
}
