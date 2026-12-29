//! Rust port of npm/bin-links. See LICENSE.
mod fix_bin;
mod get_paths;
mod link_bins;
mod link_gently;
mod normalize;

pub use fix_bin::{fix_bin, fix_bin_with_mode};
pub use get_paths::{Platform, bin_target, get_node_modules, get_paths, get_prefix, man_target};
pub use link_bins::{LinkPlan, LinkRequest};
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
        let Some(request) = LinkRequest::new(path, pkg, top, global, force) else {
            return Ok(linked);
        };
        for plan in request.link_bins(Platform::native())? {
            let dest = plan.to;
            let src = plan.source;
            let shims = plan.files;
            if shims.iter().any(|p| self.seen.contains(p)) {
                continue;
            }
            self.seen.extend(shims.iter().cloned());
            #[cfg(unix)]
            if !link_gently::source_exists(&src, std::fs::symlink_metadata(&src))? {
                continue;
            }
            #[cfg(not(unix))]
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
            let target = dest.parent().expect("bin target");
            if !top && target.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unexpected .bin symlink",
                ));
            }
            std::fs::create_dir_all(target)?;
            if link_gently::link_gently(path, &plan.from, &dest, request.force)? {
                fix_bin(&actual)?;
                linked.extend(shims);
            }
        }
        Ok(linked)
    }
}
