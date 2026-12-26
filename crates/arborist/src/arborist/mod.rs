mod bundles;
mod load_peer_set;
mod rebuild;
mod workspace_modules;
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

/// Ancestor traversal policy used when placing a new dependency. Valid
/// existing lockfile entries remain authoritative under every strategy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InstallStrategy {
    #[default]
    Hoisted,
    Nested,
    Shallow,
}

impl std::str::FromStr for InstallStrategy {
    type Err = crate::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "hoisted" => Ok(Self::Hoisted),
            "nested" => Ok(Self::Nested),
            "shallow" => Ok(Self::Shallow),
            "linked" => Err(crate::Error::new(
                "ENOTSUP",
                "Linked install strategy is unsupported",
            )),
            _ => Err(crate::Error::new(
                "EUSAGE",
                format!("Unknown install strategy: {s}"),
            )),
        }
    }
}

#[derive(Debug)]
pub struct Arborist {
    install_strategy: InstallStrategy,
    pub path: PathBuf,
    pub(crate) removals: std::collections::HashSet<String>,
    legacy_peer_deps: bool,
    overlays: Overlays,
}

impl Arborist {
    pub fn with_install_strategy(mut self, strategy: InstallStrategy) -> Self {
        self.install_strategy = strategy;
        self
    }

    /// Ignore peer edges when building a tree, without modifying the manifest.
    pub fn with_legacy_peer_deps(mut self, enabled: bool) -> Self {
        self.legacy_peer_deps = enabled;
        self
    }

    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_owned(),
            install_strategy: InstallStrategy::default(),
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
