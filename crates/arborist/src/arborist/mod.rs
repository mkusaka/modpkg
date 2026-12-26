mod bundles;
mod load_peer_set;
mod rebuild;
pub use rebuild::RebuildReport;
mod build_ideal_tree;
mod dedupe;
mod load_actual;
mod load_virtual;
pub(crate) mod local;
mod prune;
mod reify;

use crate::{Inventory, Node};
use std::path::{Path, PathBuf};

type Overlays = std::collections::BTreeMap<String, (serde_json::Value, serde_json::Value)>;

#[derive(Debug)]
pub struct Arborist {
    pub path: PathBuf,
    pub(crate) removals: std::collections::HashSet<String>,
    legacy_peer_deps: bool,
    overlays: Overlays,
}

impl Arborist {
    /// Ignore peer edges when building a tree, without modifying the manifest.
    pub fn with_legacy_peer_deps(mut self, enabled: bool) -> Self {
        self.legacy_peer_deps = enabled;
        self
    }

    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_owned(),
            removals: Default::default(),
            legacy_peer_deps: false,
            overlays: Overlays::new(),
        }
    }
}

#[derive(Debug)]
pub struct Tree {
    pub(crate) legacy_peer_deps: bool,
    overlays: Overlays,
    pub(crate) original: Option<std::sync::Arc<crate::Shrinkwrap>>,
    pub inventory: Inventory,
}

impl Tree {
    pub fn root(&self) -> Option<&Node> {
        self.inventory.get("")
    }
}
pub use reify::ReifyOptions;
