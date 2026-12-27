//! Rust port of npm/bin-links. See LICENSE.
mod fix_bin;
mod get_paths;
mod link_gently;
mod normalize;

pub use fix_bin::{fix_bin, fix_bin_with_mode};
pub use get_paths::{bin_target, get_node_modules, get_paths, get_prefix};
pub use link_gently::{owned_local_paths, owned_paths};
pub use normalize::bins;
use serde_json::Value;
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct BinLinks {
    seen: HashSet<PathBuf>,
}

impl BinLinks {
    pub fn reset_seen(&mut self) {
        self.seen.clear();
    }

    pub fn link(
        &mut self,
        path: &Path,
        pkg: &Value,
        top: bool,
        global: bool,
        force: bool,
    ) -> io::Result<Vec<PathBuf>> {
        let mut linked = Vec::new();
        if top && !global {
            return Ok(linked);
        }
        let target = bin_target(path, top)?;
        for (key, relative) in normalize::bins(pkg) {
            let dest = target.join(key);
            let src = path.join(relative);
            let shims = get_paths::shims(&dest);
            if shims.iter().any(|p| self.seen.contains(p)) {
                continue;
            }
            self.seen.extend(shims.iter().cloned());
            if !src.try_exists()? {
                continue;
            }
            let actual = src.canonicalize()?;
            if !actual.starts_with(path.canonicalize()?) || !actual.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid package executable",
                ));
            }
            if !top && target.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unexpected .bin symlink",
                ));
            }
            std::fs::create_dir_all(&target)?;
            if link_gently::link_gently(path, &src, &dest, force || !top)? {
                fix_bin(&actual)?;
                linked.extend(shims);
            }
        }
        Ok(linked)
    }
}
