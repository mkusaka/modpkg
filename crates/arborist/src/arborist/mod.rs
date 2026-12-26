mod load_virtual;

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
    pub inventory: Inventory,
}

impl Tree {
    pub fn root(&self) -> Option<&Node> {
        self.inventory.get("")
    }
}
