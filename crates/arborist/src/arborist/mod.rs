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

#[derive(Debug)]
pub struct Arborist {
    pub path: PathBuf,
}

impl Arborist {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_owned(),
        }
    }
}

#[derive(Debug)]
pub struct Tree {
    pub(crate) original: Option<std::sync::Arc<crate::Shrinkwrap>>,
    pub inventory: Inventory,
}

impl Tree {
    pub fn root(&self) -> Option<&Node> {
        self.inventory.get("")
    }
}
pub use reify::ReifyOptions;
