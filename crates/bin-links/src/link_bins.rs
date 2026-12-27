//! Link dispatch and per-executable plans from npm/bin-links lib/index.js
//! and lib/link-bins.js. Planning performs no filesystem writes.
use crate::{Platform, link_gently::relative, normalize::bins_for};
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct LinkRequest<'a> {
    pub path: &'a Path,
    pub pkg: &'a Value,
    pub top: bool,
    pub force: bool,
}

impl<'a> LinkRequest<'a> {
    /// Local roots are never linked. Nested bins may replace conflicting links.
    pub fn new(
        path: &'a Path,
        pkg: &'a Value,
        top: bool,
        global: bool,
        force: bool,
    ) -> Option<Self> {
        if top && !global {
            return None;
        }
        Some(Self {
            path,
            pkg,
            top,
            force: force || !top,
        })
    }

    /// Accept host Path values for either platform, including scoped packages.
    pub fn link_bins(&self, platform: Platform) -> io::Result<impl Iterator<Item = LinkPlan>> {
        let bins = bins_for(self.pkg, platform);
        let target = if bins.is_empty() {
            PathBuf::new()
        } else {
            platform.bin_target(self.path, self.top)?
        };
        Ok(bins.into_iter().map(move |(key, executable)| {
            let source = self.path.join(executable);
            let from = relative(&target, &source);
            let to = target.join(key);
            let files = platform.shims(&to);
            LinkPlan {
                source,
                from,
                to,
                files,
            }
        }))
    }
}

#[derive(Debug)]
pub struct LinkPlan {
    /// Package executable before resolving symlinks.
    pub source: PathBuf,
    /// Link target relative to the bin directory.
    pub from: PathBuf,
    /// Primary binary destination.
    pub to: PathBuf,
    /// All destinations, including companion Windows scripts.
    pub files: Vec<PathBuf>,
}
